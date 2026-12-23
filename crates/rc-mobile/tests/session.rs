//! A phone session through the C API against a synthetic host on a real relay.

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rc_engine::*;
use rc_mobile::ffi::*;

#[derive(Default)]
struct Seen {
    events: Vec<serde_json::Value>,
    first_key: Option<bool>,
    frames: u32,
    samples: usize,
    clipboard: Vec<String>,
    cursors: u32,
    released: bool,
}

type Shared = Mutex<Seen>;

fn seen<'a>(ctx: *mut c_void) -> &'a Shared {
    unsafe { &*(ctx as *const Shared) }
}

extern "C" fn event(ctx: *mut c_void, json: *const c_char) {
    let v = serde_json::from_slice(unsafe { CStr::from_ptr(json) }.to_bytes()).unwrap();
    seen(ctx).lock().events.push(v);
}
extern "C" fn cursor(ctx: *mut c_void, _: f32, _: f32, _: bool) {
    seen(ctx).lock().cursors += 1;
}
extern "C" fn cursor_shape(_: *mut c_void, _: u64, _: u16, _: u16, png: *const u8, len: usize) {
    let png = unsafe { std::slice::from_raw_parts(png, len) };
    assert_eq!(&png[1..4], b"PNG");
}
extern "C" fn cursor_ref(_: *mut c_void, _: u64) {}
extern "C" fn video(ctx: *mut c_void, _: *const u8, len: usize, key: bool, _: u32, _: u64) {
    assert!(len > 0);
    let mut s = seen(ctx).lock();
    s.first_key.get_or_insert(key);
    s.frames += 1;
}
extern "C" fn audio(ctx: *mut c_void, _: *const f32, n: usize) {
    seen(ctx).lock().samples += n;
}
extern "C" fn clipboard_text(ctx: *mut c_void, t: *const c_char) {
    let t = unsafe { CStr::from_ptr(t) }.to_str().unwrap().to_string();
    seen(ctx).lock().clipboard.push(t);
}
extern "C" fn clipboard_image(_: *mut c_void, _: *const u8, _: usize) {}
extern "C" fn released(ctx: *mut c_void) {
    seen(ctx).lock().released = true;
}

fn wait(what: &str, cond: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn c(s: impl Into<Vec<u8>>) -> CString {
    CString::new(s).unwrap()
}

#[test]
fn a_whole_session() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let relay = rt
        .block_on(rc_relay::start(rc_relay::Config::ephemeral()))
        .unwrap();
    let (platform, handles) = Platform::synthetic_with(SyntheticOptions::default());
    let host = {
        let _g = rt.enter();
        HostService::start(
            Identity::ephemeral(),
            platform,
            HostConfig {
                relay_url: relay.url(),
                device_name: "Studio".into(),
                permanent_password: Some("secret!".into()),
                downloads_dir: Some(downloads.path().into()),
                ..Default::default()
            },
            Arc::new(|_| {}),
        )
    };
    wait("host online", || {
        host.relay_status().status == RelayState::Online
    });

    let config = serde_json::json!({
        "dataDir": data.path(), "deviceName": "Test Phone", "appVersion": "1.0.0"
    });
    assert!(unsafe { rc_init(c(config.to_string()).as_ptr()) });

    let shared = Box::new(Shared::default());
    let ctx = &*shared as *const Shared as *mut c_void;
    let callbacks = RcCallbacks {
        ctx,
        event,
        cursor,
        cursor_shape,
        cursor_ref,
        video,
        audio,
        clipboard_text,
        clipboard_image,
        released,
    };
    let options = serde_json::json!({
        "deviceId": host.device_id(), "relayUrl": relay.url(), "password": "secret!",
        "direct": false, "keyboardLayout": "qwertz", "clipboardSync": true
    });
    let s = unsafe { rc_session_connect(c(options.to_string()).as_ptr(), callbacks) };
    assert!(!s.is_null());
    let has = |f: &dyn Fn(&serde_json::Value) -> bool| shared.lock().events.iter().any(f);
    wait("connected", || {
        has(&|e| e["type"] == "status" && e["status"] == "connected")
    });
    wait("host info", || {
        has(&|e| e["type"] == "host" && e["name"] == "Studio")
    });
    wait("video", || shared.lock().frames > 5);
    assert_eq!(shared.lock().first_key, Some(true));
    assert!(!has(&|e| e["type"].as_str().unwrap().starts_with("cursor")));
    assert_eq!(host.state().sessions[0].viewer_name, "Test Phone");

    let sound = c(r#"{"t":"audio","enabled":true}"#);
    assert!(unsafe { rc_session_command(s, sound.as_ptr()) });
    assert!(!unsafe { rc_session_command(s, c("{}").as_ptr()) });
    wait("sound", || shared.lock().samples > 9600);

    unsafe {
        rc_session_move(s, 0.5, 0.25);
        rc_session_button(s, 1, true);
        rc_session_button(s, 1, false);
        rc_session_text(s, c("hi\n").as_ptr());
        rc_session_shortcut(s, 8, c("z").as_ptr());
    }
    wait("input", || {
        let i = format!("{:?}", handles.input_events());
        i.contains("KeyY") && i.contains("Enter") && i.contains("Right") && i.contains("\"hi\"")
    });

    // The clipboard thread of both sides records what is there first.
    std::thread::sleep(Duration::from_millis(700));
    assert!(unsafe { rc_session_clipboard_text(s, c("from the phone").as_ptr(), true) });
    wait("paste", || {
        format!("{:?}", handles.input_events()).contains("KeyV")
    });
    assert_eq!(
        handles.clipboard.get_text().as_deref(),
        Some("from the phone")
    );
    handles.clipboard.set_text("from the computer").unwrap();
    wait("clipboard from the computer", || {
        shared
            .lock()
            .clipboard
            .contains(&"from the computer".into())
    });

    let snap = unsafe { rc_session_snapshot(s) };
    let json: serde_json::Value =
        serde_json::from_slice(unsafe { CStr::from_ptr(snap) }.to_bytes()).unwrap();
    assert_eq!(json["status"], "connected");
    unsafe { rc_string_free(snap) };
    let pinned = unsafe { rc_host_fingerprint(c(host.device_id()).as_ptr()) };
    assert!(!pinned.is_null());
    unsafe { rc_string_free(pinned) };

    let no_sync = c(r#"{"t":"clipboard-sync","enabled":false}"#);
    assert!(unsafe { rc_session_command(s, no_sync.as_ptr()) });
    let too_large = c("x".repeat(5 * 1024 * 1024));
    assert!(!unsafe { rc_session_clipboard_text(s, too_large.as_ptr(), true) });
    assert!(unsafe { rc_session_clipboard_text(s, c("asked for").as_ptr(), false) });
    wait("clipboard without sync", || {
        handles.clipboard.get_text().as_deref() == Some("asked for")
    });

    unsafe { rc_session_free(s) };
    wait("released", || shared.lock().released);
}
