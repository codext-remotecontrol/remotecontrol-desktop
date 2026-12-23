//! JNI for Android: static natives of `de.codext.remotecontrol.engine.Native`, callbacks on a
//! `de.codext.remotecontrol.engine.NativeCallbacks`. Same semantics as `include/rc_mobile.h`.

use std::ffi::c_void;
use std::sync::Arc;

use jni::objects::{GlobalRef, JByteArray, JClass, JMethodID, JObject, JString, JValue};
use jni::signature::{Primitive, ReturnType};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring, jvalue};
use jni::{JNIEnv, JavaVM};
use rc_engine::{ClipboardData, InputEvent, SessionCommand};

use crate::ffi::{button, core, init};
use crate::{Core, Session, SessionCallbacks, error_json};

fn get(env: &mut JNIEnv, s: &JString) -> String {
    if s.is_null() {
        return String::new();
    }
    env.get_string(s).map(Into::into).unwrap_or_default()
}

fn give(env: &mut JNIEnv, s: Option<String>) -> jstring {
    s.and_then(|s| env.new_string(s).ok())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

/// Method ids stay valid while the class is loaded; `target` keeps an instance alive.
struct JavaCallbacks {
    vm: JavaVM,
    target: GlobalRef,
    event: JMethodID,
    cursor: JMethodID,
    cursor_shape: JMethodID,
    cursor_ref: JMethodID,
    video: JMethodID,
    audio: JMethodID,
    clipboard_text: JMethodID,
    clipboard_image: JMethodID,
}

impl JavaCallbacks {
    fn new(env: &mut JNIEnv, target: &JObject) -> jni::errors::Result<Self> {
        let class = env.get_object_class(target)?;
        let mut id = |name: &str, sig: &str| env.get_method_id(&class, name, sig);
        Ok(Self {
            event: id("onEvent", "(Ljava/lang/String;)V")?,
            cursor: id("onCursor", "(FFZ)V")?,
            cursor_shape: id("onCursorShape", "(JII[B)V")?,
            cursor_ref: id("onCursorRef", "(J)V")?,
            video: id("onVideo", "(Ljava/nio/ByteBuffer;ZIJ)V")?,
            audio: id("onAudio", "(Ljava/nio/ByteBuffer;)V")?,
            clipboard_text: id("onClipboardText", "(Ljava/lang/String;)V")?,
            clipboard_image: id("onClipboardImage", "([B)V")?,
            vm: env.get_java_vm()?,
            target: env.new_global_ref(target)?,
        })
    }

    /// Engine threads stay attached; a local frame frees what each call creates.
    fn call<F>(&self, method: JMethodID, args: F)
    where
        F: for<'a> FnOnce(&mut JNIEnv<'a>) -> jni::errors::Result<Vec<jvalue>>,
    {
        let Ok(mut env) = self.vm.attach_current_thread_as_daemon() else {
            return;
        };
        let r = env.with_local_frame(8, |env| {
            let args = args(env)?;
            unsafe {
                env.call_method_unchecked(
                    &self.target,
                    method,
                    ReturnType::Primitive(Primitive::Void),
                    &args,
                )
            }
            .map(|_| ())
        });
        if r.is_err() && env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
    }
}

impl SessionCallbacks for JavaCallbacks {
    fn event(&self, json: &str) {
        self.call(self.event, |env| {
            Ok(vec![JValue::Object(&env.new_string(json)?.into()).as_jni()])
        });
    }

    fn cursor(&self, x: f32, y: f32, visible: bool) {
        self.call(self.cursor, |_| {
            Ok(vec![
                JValue::Float(x).as_jni(),
                JValue::Float(y).as_jni(),
                JValue::Bool(visible.into()).as_jni(),
            ])
        });
    }

    fn cursor_shape(&self, id: u64, hot_x: u16, hot_y: u16, png: &[u8]) {
        self.call(self.cursor_shape, |env| {
            Ok(vec![
                JValue::Long(id as i64).as_jni(),
                JValue::Int(hot_x.into()).as_jni(),
                JValue::Int(hot_y.into()).as_jni(),
                JValue::Object(&env.byte_array_from_slice(png)?.into()).as_jni(),
            ])
        });
    }

    fn cursor_ref(&self, id: u64) {
        self.call(self.cursor_ref, |_| {
            Ok(vec![JValue::Long(id as i64).as_jni()])
        });
    }

    fn video(&self, data: &[u8], key: bool, seq: u32, ts_us: u64) {
        self.call(self.video, |env| {
            // Java only reads the buffer, and only during the call.
            let b = unsafe { env.new_direct_byte_buffer(data.as_ptr().cast_mut(), data.len()) }?;
            Ok(vec![
                JValue::Object(&b.into()).as_jni(),
                JValue::Bool(key.into()).as_jni(),
                JValue::Int(seq as i32).as_jni(),
                JValue::Long(ts_us as i64).as_jni(),
            ])
        });
    }

    fn audio(&self, pcm: &[f32]) {
        self.call(self.audio, |env| {
            let b = unsafe {
                env.new_direct_byte_buffer(
                    pcm.as_ptr().cast_mut().cast(),
                    std::mem::size_of_val(pcm),
                )
            }?;
            Ok(vec![JValue::Object(&b.into()).as_jni()])
        });
    }

    fn clipboard_text(&self, text: &str) {
        self.call(self.clipboard_text, |env| {
            Ok(vec![JValue::Object(&env.new_string(text)?.into()).as_jni()])
        });
    }

    fn clipboard_image(&self, png: &[u8]) {
        self.call(self.clipboard_image, |env| {
            Ok(vec![
                JValue::Object(&env.byte_array_from_slice(png)?.into()).as_jni(),
            ])
        });
    }
}

/// Answers on a `NativeResult` (`void done(String json)`).
fn answer(env: &mut JNIEnv, done: &JObject) -> Option<impl FnOnce(String) + Send + 'static> {
    let vm = env.get_java_vm().ok()?;
    let done = env.new_global_ref(done).ok()?;
    Some(move |json: String| {
        let Ok(mut env) = vm.attach_current_thread_as_daemon() else {
            return;
        };
        let r = env.with_local_frame(4, |env| {
            let json = env.new_string(json)?;
            env.call_method(
                &done,
                "done",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&json.into())],
            )
            .map(|_| ())
        });
        if r.is_err() {
            let _ = env.exception_clear();
        }
    })
}

fn session<'a>(s: jlong) -> Option<&'a Session> {
    unsafe { (s as *const Session).as_ref() }
}

macro_rules! native {
    ($name:ident($env:ident $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn $name<'l>(
            #[allow(unused_mut, unused_variables)] mut $env: JNIEnv<'l>,
            _: JClass<'l>
            $(, $arg: $ty)*
        ) $(-> $ret)? $body
    };
}

native!(Java_de_codext_remotecontrol_engine_Native_init(env, config: JString<'l>) -> jboolean {
    let config = get(&mut env, &config);
    init(&config).into()
});

native!(Java_de_codext_remotecontrol_engine_Native_fingerprint(env) -> jstring {
    give(&mut env, core().map(Core::fingerprint))
});

native!(Java_de_codext_remotecontrol_engine_Native_hostFingerprint(env, id: JString<'l>) -> jstring {
    let id = get(&mut env, &id);
    give(&mut env, core().and_then(|c| c.host_fingerprint(&id)))
});

native!(Java_de_codext_remotecontrol_engine_Native_forgetHost(env, id: JString<'l>) {
    let id = get(&mut env, &id);
    if let Some(c) = core() {
        c.forget_host(&id);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_presence(env, relay: JString<'l>, ids: JString<'l>, done: JObject<'l>) {
    let relay = Some(get(&mut env, &relay)).filter(|r| !r.is_empty());
    let ids = serde_json::from_str(&get(&mut env, &ids)).unwrap_or_default();
    let Some(done) = answer(&mut env, &done) else { return };
    match core() {
        Some(c) => c.presence(relay, ids, done),
        None => done(error_json(&"the engine did not start")),
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_checkRelay(env, url: JString<'l>, done: JObject<'l>) {
    let url = get(&mut env, &url);
    let Some(done) = answer(&mut env, &done) else { return };
    match core() {
        Some(c) => c.check_relay(url, done),
        None => done(error_json(&"the engine did not start")),
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_wake(env, macs: JString<'l>, done: JObject<'l>) {
    let macs = serde_json::from_str(&get(&mut env, &macs)).unwrap_or_default();
    let Some(done) = answer(&mut env, &done) else { return };
    match core() {
        Some(c) => c.wake(macs, done),
        None => done(error_json(&"the engine did not start")),
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_connect(env, options: JString<'l>, callbacks: JObject<'l>) -> jlong {
    let options = get(&mut env, &options);
    let (Some(c), Ok(o)) = (core(), serde_json::from_str(&options)) else {
        return 0;
    };
    match JavaCallbacks::new(&mut env, &callbacks) {
        Ok(cb) => Box::into_raw(Box::new(c.connect(o, Arc::new(cb)))) as jlong,
        Err(e) => {
            tracing::error!("callbacks: {e}");
            0
        }
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_free(env, s: jlong) {
    if s != 0 {
        drop(unsafe { Box::from_raw(s as *mut Session) });
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_move(env, s: jlong, x: jfloat, y: jfloat) {
    if let Some(s) = session(s) {
        s.input(vec![InputEvent::Move { x, y }]);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_button(env, s: jlong, n: jint, down: jboolean) {
    if let Some(s) = session(s) {
        s.input(vec![InputEvent::Button { button: button(n), down: down != 0 }]);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_wheel(env, s: jlong, dx: jfloat, dy: jfloat) {
    if let Some(s) = session(s) {
        s.input(vec![InputEvent::Wheel { dx, dy }]);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_key(env, s: jlong, code: JString<'l>, down: jboolean) {
    let code = get(&mut env, &code);
    if let Some(s) = session(s) {
        s.input(vec![InputEvent::Key { code, down: down != 0 }]);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_tapKey(env, s: jlong, mods: jint, code: JString<'l>) {
    let code = get(&mut env, &code);
    if let Some(s) = session(s) {
        s.tap_key(mods as u32, &code);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_text(env, s: jlong, text: JString<'l>) {
    let text = get(&mut env, &text);
    if let Some(s) = session(s) {
        s.text(&text);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_shortcut(env, s: jlong, mods: jint, text: JString<'l>) {
    let text = get(&mut env, &text);
    if let Some(s) = session(s) {
        s.shortcut(mods as u32, &text);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_releaseAll(env, s: jlong) {
    if let Some(s) = session(s) {
        s.input(vec![InputEvent::ReleaseAll]);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_clipboardText(env, s: jlong, text: JString<'l>, paste: jboolean) -> jboolean {
    let text = ClipboardData::Text(get(&mut env, &text));
    session(s).is_some_and(|s| s.send_clipboard(text, paste != 0)).into()
});

native!(Java_de_codext_remotecontrol_engine_Native_clipboardImage(env, s: jlong, png: JByteArray<'l>, paste: jboolean) -> jboolean {
    let png = ClipboardData::Image(env.convert_byte_array(&png).unwrap_or_default());
    session(s).is_some_and(|s| s.send_clipboard(png, paste != 0)).into()
});

native!(Java_de_codext_remotecontrol_engine_Native_command(env, s: jlong, json: JString<'l>) -> jboolean {
    let json = get(&mut env, &json);
    match (session(s), serde_json::from_str::<SessionCommand>(&json)) {
        (Some(s), Ok(cmd)) => {
            s.command(cmd);
            1
        }
        _ => 0,
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_retry(env, s: jlong, password: JString<'l>) {
    let password = get(&mut env, &password);
    if let Some(s) = session(s) {
        s.retry_with_password(password);
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_acceptHostKey(env, s: jlong) {
    if let Some(s) = session(s) {
        s.accept_host_key();
    }
});

native!(Java_de_codext_remotecontrol_engine_Native_offeredFingerprint(env, s: jlong) -> jstring {
    let f = session(s).and_then(Session::offered_fingerprint);
    give(&mut env, f)
});

native!(Java_de_codext_remotecontrol_engine_Native_snapshot(env, s: jlong) -> jstring {
    let j = session(s).and_then(|s| serde_json::to_string(&s.snapshot()).ok());
    give(&mut env, j)
});

#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(_vm: JavaVM, _: *mut c_void) -> jint {
    jni::sys::JNI_VERSION_1_6
}
