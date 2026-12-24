//! The viewer side of `rc-engine` for phones. Video stays H.264 (the apps decode it with VideoToolbox and
//! MediaCodec), sound is decoded to PCM here, and input goes in without passing JavaScript.
//!
//! [`ffi`] is the C API for iOS (`include/rc_mobile.h`), `jni` the one for Android. Both are thin wrappers around
//! [`Core`] and [`Session`].

pub mod ffi;
#[cfg(target_os = "android")]
mod jni_api;
pub mod keys;
mod logging;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::Mutex;
use rc_engine::*;
use serde::Deserialize;
use tokio::runtime::Runtime;

use keys::Layout;

const CLIPBOARD_WAIT: Duration = Duration::from_secs(3);
/// Hosts up to 2.0.3 don't hold back the shortcut until their clipboard is written.
const PASTE_SETTLE: Duration = Duration::from_millis(80);
const PASTE_SETTLE_IMAGE: Duration = Duration::from_millis(400);
/// 120 ms at 48 kHz, the longest Opus packet.
const MAX_OPUS_FRAME: usize = 5760;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub data_dir: PathBuf,
    pub device_name: String,
    pub app_version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectOptions {
    pub device_id: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub relay_url: Option<String>,
    /// Overrides [`Config::device_name`].
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "balanced")]
    pub quality: Quality,
    #[serde(default)]
    pub max_fps: u32,
    #[serde(default = "yes")]
    pub direct: bool,
    #[serde(default = "yes")]
    pub clipboard_sync: bool,
    #[serde(default = "yes")]
    pub reconnect: bool,
    #[serde(default)]
    pub downloads_dir: Option<PathBuf>,
    #[serde(default)]
    pub keyboard_layout: Layout,
}

fn yes() -> bool {
    true
}

fn balanced() -> Quality {
    Quality::Balanced
}

/// What a session tells the app. Called on engine threads.
pub trait SessionCallbacks: Send + Sync + 'static {
    /// `SessionEvent` as JSON (docs/APP_API.md), except cursor events.
    fn event(&self, json: &str);
    fn cursor(&self, x: f32, y: f32, visible: bool);
    fn cursor_shape(&self, id: u64, hot_x: u16, hot_y: u16, png: &[u8]);
    fn cursor_ref(&self, id: u64);
    fn video(&self, annex_b: &[u8], key: bool, seq: u32, ts_us: u64);
    /// Interleaved stereo at 48 kHz.
    fn audio(&self, pcm: &[f32]);
    fn clipboard_text(&self, text: &str);
    fn clipboard_image(&self, png: &[u8]);
}

/// Process-wide state: the runtime, this phone's identity key and the pinned host keys.
pub struct Core {
    rt: Runtime,
    identity: Identity,
    known_hosts: KnownHosts,
    device_name: String,
    app_version: String,
}

impl Core {
    pub fn new(cfg: Config) -> std::io::Result<Self> {
        logging::init();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .thread_name("rc-engine")
            .enable_all()
            .on_thread_start(prioritize)
            .build()?;
        Ok(Self {
            rt,
            identity: Identity::load_or_create(&cfg.data_dir)?,
            known_hosts: KnownHosts::load(&cfg.data_dir),
            device_name: cfg.device_name,
            app_version: cfg.app_version,
        })
    }

    /// Fingerprint a host shows when this phone asks to connect.
    pub fn fingerprint(&self) -> String {
        self.identity.fingerprint()
    }

    pub fn host_fingerprint(&self, id: &str) -> Option<String> {
        self.known_hosts.fingerprint(id)
    }

    pub fn forget_host(&self, id: &str) {
        self.known_hosts.forget(id);
    }

    pub fn presence(
        &self,
        relay: Option<String>,
        ids: Vec<String>,
        done: impl FnOnce(String) + Send + 'static,
    ) {
        self.rt.spawn(async move {
            let r = rc_engine::relay::presence(&relay_or_default(relay), &ids).await;
            done(match r {
                Ok(p) => {
                    let map: HashMap<_, _> = p
                        .into_iter()
                        .map(|(id, p)| {
                            (
                                id,
                                serde_json::json!({"online": p.online, "lastSeen": p.last_seen}),
                            )
                        })
                        .collect();
                    serde_json::json!({ "devices": map }).to_string()
                }
                Err(e) => error_json(&e),
            });
        });
    }

    pub fn check_relay(&self, url: String, done: impl FnOnce(String) + Send + 'static) {
        self.rt.spawn(async move {
            let r = rc_engine::relay::check(&url).await;
            done(serde_json::to_string(&r).unwrap_or_default());
        });
    }

    pub fn wake(&self, macs: Vec<String>, done: impl FnOnce(String) + Send + 'static) {
        self.rt.spawn(async move {
            let macs: Vec<_> = macs.iter().filter_map(|m| wake::parse_mac(m)).collect();
            done(match wake::send(&macs).await {
                Ok(n) => serde_json::json!({ "sent": n }).to_string(),
                Err(e) => error_json(&e),
            });
        });
    }

    pub fn connect(&self, o: ConnectOptions, callbacks: Arc<dyn SessionCallbacks>) -> Session {
        let mut platform = Platform::system();
        platform.clipboard = Arc::new(PhoneClipboard(callbacks.clone()));

        let mut v = ViewerOptions::new(&relay_or_default(o.relay_url), &o.device_id);
        v.password = o.password.filter(|p| !p.is_empty());
        v.name = o
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| self.device_name.clone());
        v.identity = Some(self.identity.clone());
        v.app_version = self.app_version.clone();
        v.known_hosts = self.known_hosts.clone();
        v.direct = o.direct;
        v.clipboard_sync = o.clipboard_sync;
        v.quality = o.quality;
        v.max_fps = o.max_fps;
        v.reconnect = o.reconnect;
        v.downloads_dir = o.downloads_dir;

        let _in_runtime = self.rt.enter();
        let session = ViewerSession::connect(v, platform);
        attach(&session, callbacks);
        Session {
            session,
            layout: o.keyboard_layout,
            rt: self.rt.handle().clone(),
        }
    }
}

fn prioritize() {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    rc_media::prioritize_current_thread();
}

fn relay_or_default(url: Option<String>) -> String {
    url.filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| rc_proto::DEFAULT_RELAY.into())
}

fn error_json(e: &dyn std::fmt::Display) -> String {
    serde_json::json!({ "error": e.to_string() }).to_string()
}

/// The computer's pointer. Linux hides it with an empty image, for example while someone types, where the others say
/// that it is not visible. Phones need to know: a pointer moved with the finger has to stay in sight.
#[derive(Default)]
struct HostPointer {
    empty: HashSet<u64>,
    hidden: bool,
    position: Option<(f32, f32, bool)>,
}

impl HostPointer {
    fn moved(&mut self, cb: &dyn SessionCallbacks, x: f32, y: f32, visible: bool) {
        self.position = Some((x, y, visible));
        cb.cursor(x, y, visible && !self.hidden);
    }

    fn shaped(&mut self, cb: &dyn SessionCallbacks, id: u64, hot: (u16, u16), png: &[u8]) {
        if is_empty(png) {
            self.empty.insert(id);
        } else {
            self.empty.remove(&id);
            cb.cursor_shape(id, hot.0, hot.1, png);
        }
        self.hide(cb, id);
    }

    fn selected(&mut self, cb: &dyn SessionCallbacks, id: u64) {
        if !self.empty.contains(&id) {
            cb.cursor_ref(id);
        }
        self.hide(cb, id);
    }

    fn hide(&mut self, cb: &dyn SessionCallbacks, id: u64) {
        let hidden = self.empty.contains(&id);
        if std::mem::replace(&mut self.hidden, hidden) == hidden {
            return;
        }
        if let Some((x, y, visible)) = self.position {
            cb.cursor(x, y, visible && !hidden);
        }
    }
}

/// Every pixel is transparent. The engine writes these images itself, always as RGBA.
fn is_empty(png: &[u8]) -> bool {
    let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(png)).read_info() else {
        return false;
    };
    while let Ok(Some(row)) = reader.next_row() {
        if row.data().as_chunks::<4>().0.iter().any(|px| px[3] != 0) {
            return false;
        }
    }
    true
}

fn forward(cb: &dyn SessionCallbacks, pointer: &mut HostPointer, e: SessionEvent) {
    match &e {
        SessionEvent::CursorPos { x, y, visible } => return pointer.moved(cb, *x, *y, *visible),
        SessionEvent::CursorRef { id } => return pointer.selected(cb, *id),
        SessionEvent::CursorShape {
            id,
            hot_x,
            hot_y,
            png,
            ..
        } => {
            let png = png.rsplit(',').next().unwrap_or_default();
            if let Ok(png) = B64.decode(png) {
                pointer.shaped(cb, *id, (*hot_x, *hot_y), &png);
            }
            return;
        }
        _ => {}
    }
    if let Ok(json) = serde_json::to_string(&e) {
        cb.event(&json);
    }
}

/// The session runs before anyone listens, so its state so far goes first, ahead of every later event.
fn attach(session: &ViewerSession, cb: Arc<dyn SessionCallbacks>) {
    let pointer = Arc::new(Mutex::new(HostPointer::default()));
    let mut snapshot_first = pointer.lock();
    let events: EventSink = {
        let (cb, pointer) = (cb.clone(), pointer.clone());
        Arc::new(move |e| {
            let mut after_snapshot = pointer.lock();
            forward(&*cb, &mut after_snapshot, e);
        })
    };
    let video: VideoSink = {
        let cb = cb.clone();
        let sound = Mutex::new(Sound::default());
        Arc::new(move |buf: Vec<u8>| {
            let Some(h) = video::parse_header(&buf) else {
                return;
            };
            let payload = &buf[h.payload_offset..];
            if h.audio {
                sound.lock().decode(payload, |pcm| cb.audio(pcm));
            } else if !h.i420 {
                cb.video(payload, h.key, h.seq, h.ts_us);
            }
        })
    };
    let snap = session.attach(events, video);
    if let Some(host) = snap.host {
        forward(&*cb, &mut snapshot_first, SessionEvent::Host(host));
    }
    if let Some(v) = snap.video {
        forward(&*cb, &mut snapshot_first, SessionEvent::VideoConfig(v));
    }
    forward(
        &*cb,
        &mut snapshot_first,
        SessionEvent::Status {
            status: snap.status,
            sas: snap.sas,
            reason: snap.reason,
            code: snap.code,
        },
    );
    drop(snapshot_first);
}

#[derive(Default)]
struct Sound {
    decoder: Option<opus::Decoder>,
    pcm: Vec<f32>,
}

impl Sound {
    fn decode(&mut self, packet: &[u8], out: impl FnOnce(&[f32])) {
        if self.decoder.is_none() {
            self.decoder = opus::Decoder::new(48_000, opus::Channels::Stereo).ok();
            self.pcm = vec![0.0; MAX_OPUS_FRAME * 2];
        }
        let Some(dec) = self.decoder.as_mut() else {
            return;
        };
        match dec.decode_float(packet, &mut self.pcm, false) {
            Ok(frames) => out(&self.pcm[..frames * 2]),
            Err(e) => tracing::debug!("opus: {e}"),
        }
    }
}

/// Only takes what the computer copies. The phone's own clipboard goes out through [`Session::send_clipboard`]: iOS and
/// Android tell the user about every read.
struct PhoneClipboard(Arc<dyn SessionCallbacks>);

impl ClipboardAccess for PhoneClipboard {
    fn get_text(&self) -> Option<String> {
        None
    }

    fn set_text(&self, text: &str) -> Result<(), String> {
        self.0.clipboard_text(text);
        Ok(())
    }

    fn get_image_png(&self) -> Option<Vec<u8>> {
        None
    }

    fn set_image_png(&self, png: &[u8]) -> Result<(), String> {
        self.0.clipboard_image(png);
        Ok(())
    }

    fn change_token(&self) -> Option<u64> {
        Some(0)
    }
}

/// A connection to a computer. It ends when this is dropped.
pub struct Session {
    session: ViewerSession,
    layout: Layout,
    rt: tokio::runtime::Handle,
}

fn key(code: impl Into<String>, down: bool) -> InputEvent {
    InputEvent::Key {
        code: code.into(),
        down,
    }
}

/// Presses the modifiers, taps the key and lets go in reverse order.
fn chord(mods: u32, code: &str) -> Vec<InputEvent> {
    let mut v: Vec<_> = keys::modifiers(mods).map(|m| key(m, true)).collect();
    v.push(key(code, true));
    v.push(key(code, false));
    v.extend(keys::modifiers(mods).rev().map(|m| key(m, false)));
    v
}

/// A computer ignores typed text longer than this.
const TEXT_MAX: usize = 4096;

/// Typed text; line breaks and tabs are keys, so forms and terminals react to them.
fn typing(text: &str) -> Vec<InputEvent> {
    let mut out = Vec::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<InputEvent>| {
        if !run.is_empty() {
            out.push(InputEvent::Text {
                text: std::mem::take(run),
            });
        }
    };
    for c in text.replace("\r\n", "\n").chars() {
        let special = match c {
            '\n' | '\r' => "Enter",
            '\t' => "Tab",
            _ => {
                if run.len() + c.len_utf8() > TEXT_MAX {
                    flush(&mut run, &mut out);
                }
                run.push(c);
                continue;
            }
        };
        flush(&mut run, &mut out);
        out.extend(chord(0, special));
    }
    flush(&mut run, &mut out);
    out
}

impl Session {
    pub fn input(&self, events: Vec<InputEvent>) {
        self.session.input(events);
    }

    pub fn command(&self, cmd: SessionCommand) {
        self.session.command(cmd);
    }

    pub fn retry_with_password(&self, password: String) {
        self.session.retry_with_password(password);
    }

    pub fn accept_host_key(&self) {
        self.session.accept_host_key_change();
    }

    pub fn offered_fingerprint(&self) -> Option<String> {
        self.session.offered_fingerprint()
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        self.session.snapshot()
    }

    pub fn text(&self, text: &str) {
        self.session.input(typing(text));
    }

    fn os(&self) -> Option<Os> {
        self.session.snapshot().host.map(|h| h.os)
    }

    /// A key by its `KeyboardEvent.code` with modifiers (see [`keys`]), pressed and released.
    pub fn tap_key(&self, mods: u32, code: &str) {
        // Windows takes this one only as a request of its own.
        let events =
            if mods == keys::CTRL | keys::ALT && code == "Delete" && self.os() == Some(Os::Windows)
            {
                vec![InputEvent::SecureAttention]
            } else {
                chord(mods, code)
            };
        self.session.input(events);
    }

    /// Characters from the on-screen keyboard while modifiers are active: "c" with [`keys::META`] is Cmd+C.
    pub fn shortcut(&self, mods: u32, text: &str) {
        let mac = self.os() == Some(Os::Macos);
        for c in text.chars() {
            match keys::key_for(c, self.layout, mac) {
                Some((code, shift)) => {
                    let mods = if shift { mods | keys::SHIFT } else { mods };
                    self.tap_key(mods, &code);
                }
                None => self.text(c.encode_utf8(&mut [0; 4])),
            }
        }
    }

    /// Puts this on the computer's clipboard and, with `paste`, pastes it there. False when nothing was sent. Waits for
    /// the connection, so not for the main thread.
    pub fn send_clipboard(&self, content: ClipboardData, paste: bool) -> bool {
        let now = self.session.snapshot();
        if now.status != SessionStatus::Connected {
            return false;
        }
        let host = now.host;
        let settle = match content {
            ClipboardData::Text(_) => PASTE_SETTLE,
            ClipboardData::Image(_) => PASTE_SETTLE_IMAGE,
        };
        if let (Some(h), ClipboardData::Text(text), true) = (&host, &content, paste)
            && !h.permissions.clipboard
        {
            self.text(text);
            return h.permissions.control;
        }
        let sent = self.session.send_clipboard(content);
        let sent = self
            .rt
            .block_on(async { tokio::time::timeout(CLIPBOARD_WAIT, sent).await });
        if !matches!(sent, Ok(Ok(true))) {
            return false;
        }
        if paste {
            std::thread::sleep(settle);
            let mac = host.is_some_and(|h| h.os == Os::Macos);
            self.tap_key(if mac { keys::META } else { keys::CTRL }, "KeyV");
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Pointer(Mutex<Vec<String>>);

    impl Pointer {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock())
        }
    }

    impl SessionCallbacks for Pointer {
        fn event(&self, _: &str) {}
        fn cursor(&self, x: f32, _: f32, visible: bool) {
            self.0.lock().push(format!("at {x} {visible}"));
        }
        fn cursor_shape(&self, id: u64, _: u16, _: u16, _: &[u8]) {
            self.0.lock().push(format!("shape {id}"));
        }
        fn cursor_ref(&self, id: u64) {
            self.0.lock().push(format!("ref {id}"));
        }
        fn video(&self, _: &[u8], _: bool, _: u32, _: u64) {}
        fn audio(&self, _: &[f32]) {}
        fn clipboard_text(&self, _: &str) {}
        fn clipboard_image(&self, _: &[u8]) {}
    }

    fn image(alpha: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        let mut writer = enc.write_header().unwrap();
        let mut pixels = [0; 16];
        pixels[15] = alpha;
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn an_empty_pointer_is_a_hidden_one() {
        let (cb, mut p) = (Pointer::default(), HostPointer::default());
        p.shaped(&cb, 1, (0, 0), &image(255));
        p.moved(&cb, 0.5, 0.5, true);
        assert_eq!(cb.take(), ["shape 1", "at 0.5 true"]);
        p.shaped(&cb, 2, (0, 0), &image(0));
        p.moved(&cb, 0.25, 0.5, true);
        assert_eq!(cb.take(), ["at 0.5 false", "at 0.25 false"]);
        p.selected(&cb, 1);
        assert_eq!(cb.take(), ["ref 1", "at 0.25 true"]);
        p.selected(&cb, 2);
        p.moved(&cb, 0.25, 0.5, false);
        p.selected(&cb, 1);
        assert_eq!(
            cb.take(),
            ["at 0.25 false", "at 0.25 false", "ref 1", "at 0.25 false"]
        );
    }

    #[test]
    fn typing_splits_at_line_breaks() {
        let e = typing("ab\r\nc");
        assert_eq!(e.len(), 4);
        assert_eq!(e[0], InputEvent::Text { text: "ab".into() });
        assert_eq!(e[1], key("Enter", true));
        assert_eq!(e[3], InputEvent::Text { text: "c".into() });
    }

    #[test]
    fn long_lines_arrive_in_pieces() {
        let line = "a€".repeat(3000);
        let pieces: Vec<_> = typing(&line)
            .into_iter()
            .map(|e| match e {
                InputEvent::Text { text } => text,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(pieces.iter().all(|p| p.len() <= TEXT_MAX));
        assert_eq!(pieces.concat(), line);
    }

    #[test]
    fn chords_release_in_reverse() {
        let e = chord(keys::META | keys::SHIFT, "KeyZ");
        assert_eq!(
            e,
            [
                key("ShiftLeft", true),
                key("MetaLeft", true),
                key("KeyZ", true),
                key("KeyZ", false),
                key("MetaLeft", false),
                key("ShiftLeft", false),
            ]
        );
    }

    #[test]
    fn connect_options_have_defaults() {
        let o: ConnectOptions = serde_json::from_str(r#"{"deviceId":"123456789"}"#).unwrap();
        assert!(o.direct && o.clipboard_sync && o.reconnect);
        assert_eq!(o.keyboard_layout, Layout::Us);
    }
}
