//! The C API in `include/rc_mobile.h`.
//!
//! # Safety
//! Every pointer has to be valid as the header describes; strings are NUL terminated.
#![allow(clippy::missing_safety_doc)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Arc, OnceLock};

use rc_engine::{ClipboardData, InputEvent, MouseButton, SessionCommand};

use crate::{Core, Session, SessionCallbacks};

static CORE: OnceLock<Core> = OnceLock::new();

pub(crate) fn core() -> Option<&'static Core> {
    CORE.get()
}

pub(crate) fn init(config_json: &str) -> bool {
    if CORE.get().is_some() {
        return true;
    }
    let core = serde_json::from_str(config_json)
        .map_err(|e| e.to_string())
        .and_then(|c| Core::new(c).map_err(|e| e.to_string()));
    match core {
        Ok(c) => {
            let _ = CORE.set(c);
            true
        }
        Err(e) => {
            tracing::error!("engine start failed: {e}");
            false
        }
    }
}

pub(crate) fn button(n: i32) -> MouseButton {
    match n {
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        _ => MouseButton::Left,
    }
}

unsafe fn str_of<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or_default()
}

fn opt(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

fn c_string(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

fn give(s: Option<String>) -> *mut c_char {
    s.map_or(std::ptr::null_mut(), |s| c_string(&s).into_raw())
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RcCallbacks {
    pub ctx: *mut c_void,
    pub event: extern "C" fn(*mut c_void, *const c_char),
    pub cursor: extern "C" fn(*mut c_void, f32, f32, bool),
    pub cursor_shape: extern "C" fn(*mut c_void, u64, u16, u16, *const u8, usize),
    pub cursor_ref: extern "C" fn(*mut c_void, u64),
    pub video: extern "C" fn(*mut c_void, *const u8, usize, bool, u32, u64),
    pub audio: extern "C" fn(*mut c_void, *const f32, usize),
    pub clipboard_text: extern "C" fn(*mut c_void, *const c_char),
    pub clipboard_image: extern "C" fn(*mut c_void, *const u8, usize),
    pub released: extern "C" fn(*mut c_void),
}

unsafe impl Send for RcCallbacks {}
unsafe impl Sync for RcCallbacks {}

struct CCallbacks(RcCallbacks);

impl Drop for CCallbacks {
    fn drop(&mut self) {
        (self.0.released)(self.0.ctx);
    }
}

impl SessionCallbacks for CCallbacks {
    fn event(&self, json: &str) {
        (self.0.event)(self.0.ctx, c_string(json).as_ptr());
    }

    fn cursor(&self, x: f32, y: f32, visible: bool) {
        (self.0.cursor)(self.0.ctx, x, y, visible);
    }

    fn cursor_shape(&self, id: u64, hot_x: u16, hot_y: u16, png: &[u8]) {
        (self.0.cursor_shape)(self.0.ctx, id, hot_x, hot_y, png.as_ptr(), png.len());
    }

    fn cursor_ref(&self, id: u64) {
        (self.0.cursor_ref)(self.0.ctx, id);
    }

    fn video(&self, data: &[u8], key: bool, seq: u32, ts_us: u64) {
        (self.0.video)(self.0.ctx, data.as_ptr(), data.len(), key, seq, ts_us);
    }

    fn audio(&self, pcm: &[f32]) {
        (self.0.audio)(self.0.ctx, pcm.as_ptr(), pcm.len());
    }

    fn clipboard_text(&self, text: &str) {
        (self.0.clipboard_text)(self.0.ctx, c_string(text).as_ptr());
    }

    fn clipboard_image(&self, png: &[u8]) {
        (self.0.clipboard_image)(self.0.ctx, png.as_ptr(), png.len());
    }
}

/// The caller's context pointer, handed back on another thread.
struct Ctx(*mut c_void);
unsafe impl Send for Ctx {}

type RcResult = extern "C" fn(*mut c_void, *const c_char);

fn answer(ctx: *mut c_void, done: RcResult) -> impl FnOnce(String) + Send + 'static {
    let ctx = Ctx(ctx);
    move |json| {
        let ctx = ctx;
        done(ctx.0, c_string(&json).as_ptr());
    }
}

const NOT_READY: &CStr = c"{\"error\":\"not initialized\"}";

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_init(config_json: *const c_char) -> bool {
    init(unsafe { str_of(config_json) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rc_fingerprint() -> *mut c_char {
    give(core().map(Core::fingerprint))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_host_fingerprint(id: *const c_char) -> *mut c_char {
    give(core().and_then(|c| c.host_fingerprint(unsafe { str_of(id) })))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_forget_host(id: *const c_char) {
    if let Some(c) = core() {
        c.forget_host(unsafe { str_of(id) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_presence(
    relay: *const c_char,
    ids_json: *const c_char,
    ctx: *mut c_void,
    done: RcResult,
) {
    let Some(c) = core() else {
        return done(ctx, NOT_READY.as_ptr());
    };
    let ids = serde_json::from_str(unsafe { str_of(ids_json) }).unwrap_or_default();
    c.presence(opt(unsafe { str_of(relay) }), ids, answer(ctx, done));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_check_relay(url: *const c_char, ctx: *mut c_void, done: RcResult) {
    let Some(c) = core() else {
        return done(ctx, NOT_READY.as_ptr());
    };
    c.check_relay(unsafe { str_of(url) }.into(), answer(ctx, done));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_wake(macs_json: *const c_char, ctx: *mut c_void, done: RcResult) {
    let Some(c) = core() else {
        return done(ctx, NOT_READY.as_ptr());
    };
    let macs = serde_json::from_str(unsafe { str_of(macs_json) }).unwrap_or_default();
    c.wake(macs, answer(ctx, done));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_connect(
    options_json: *const c_char,
    callbacks: RcCallbacks,
) -> *mut Session {
    let (Some(c), Ok(o)) = (
        core(),
        serde_json::from_str(unsafe { str_of(options_json) }),
    ) else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Box::new(c.connect(o, Arc::new(CCallbacks(callbacks)))))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_free(s: *mut Session) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s) });
    }
}

unsafe fn with<R: Default>(s: *const Session, f: impl FnOnce(&Session) -> R) -> R {
    unsafe { s.as_ref() }.map(f).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_move(s: *const Session, x: f32, y: f32) {
    unsafe { with(s, |s| s.input(vec![InputEvent::Move { x, y }])) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_button(s: *const Session, n: i32, down: bool) {
    unsafe {
        with(s, |s| {
            s.input(vec![InputEvent::Button {
                button: button(n),
                down,
            }])
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_wheel(s: *const Session, dx: f32, dy: f32) {
    unsafe { with(s, |s| s.input(vec![InputEvent::Wheel { dx, dy }])) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_key(s: *const Session, code: *const c_char, down: bool) {
    unsafe {
        let code = str_of(code).to_string();
        with(s, |s| s.input(vec![InputEvent::Key { code, down }]))
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_tap_key(s: *const Session, mods: u32, code: *const c_char) {
    unsafe { with(s, |s| s.tap_key(mods, str_of(code))) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_text(s: *const Session, text: *const c_char) {
    unsafe { with(s, |s| s.text(str_of(text))) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_shortcut(s: *const Session, mods: u32, text: *const c_char) {
    unsafe { with(s, |s| s.shortcut(mods, str_of(text))) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_release_all(s: *const Session) {
    unsafe { with(s, |s| s.input(vec![InputEvent::ReleaseAll])) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_clipboard_text(
    s: *const Session,
    text: *const c_char,
    paste: bool,
) -> bool {
    let text = ClipboardData::Text(unsafe { str_of(text) }.into());
    unsafe { with(s, |s| s.send_clipboard(text, paste)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_clipboard_image(
    s: *const Session,
    png: *const u8,
    len: usize,
    paste: bool,
) -> bool {
    if png.is_null() || len == 0 {
        return false;
    }
    let png = ClipboardData::Image(unsafe { std::slice::from_raw_parts(png, len) }.to_vec());
    unsafe { with(s, |s| s.send_clipboard(png, paste)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_command(s: *const Session, json: *const c_char) -> bool {
    let Ok(cmd) = serde_json::from_str::<SessionCommand>(unsafe { str_of(json) }) else {
        return false;
    };
    unsafe {
        with(s, |s| {
            s.command(cmd);
            true
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_retry(s: *const Session, password: *const c_char) {
    unsafe { with(s, |s| s.retry_with_password(str_of(password).into())) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_accept_host_key(s: *const Session) {
    unsafe { with(s, Session::accept_host_key) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_offered_fingerprint(s: *const Session) -> *mut c_char {
    give(unsafe { with(s, Session::offered_fingerprint) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rc_session_snapshot(s: *const Session) -> *mut c_char {
    give(unsafe { with(s, |s| serde_json::to_string(&s.snapshot()).ok()) })
}
