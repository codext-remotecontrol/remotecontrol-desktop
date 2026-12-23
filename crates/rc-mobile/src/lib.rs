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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::Mutex;
use rc_engine::*;
use serde::Deserialize;
use tokio::runtime::Runtime;
use tokio::sync::watch;

use keys::Layout;

/// How long a paste waits for the clipboard to leave before the shortcut follows.
const PASTE_WAIT: Duration = Duration::from_millis(1500);
/// The clipboard message and the shortcut travel in order, but the host writes its clipboard on another thread.
const PASTE_SETTLE: Duration = Duration::from_millis(80);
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
        let clipboard = Arc::new(PhoneClipboard::new(callbacks.clone()));
        let mut platform = Platform::system();
        platform.clipboard = clipboard.clone();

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
        let (sent_tx, sent) = watch::channel(0u64);
        attach(&session, callbacks, sent_tx);
        Session {
            session,
            clipboard,
            sent,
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

fn forward(cb: &dyn SessionCallbacks, clip_sent: &watch::Sender<u64>, e: SessionEvent) {
    match &e {
        SessionEvent::CursorPos { x, y, visible } => return cb.cursor(*x, *y, *visible),
        SessionEvent::CursorRef { id } => return cb.cursor_ref(*id),
        SessionEvent::CursorShape {
            id,
            hot_x,
            hot_y,
            png,
            ..
        } => {
            let png = png.rsplit(',').next().unwrap_or_default();
            if let Ok(png) = B64.decode(png) {
                cb.cursor_shape(*id, *hot_x, *hot_y, &png);
            }
            return;
        }
        SessionEvent::Clipboard {
            direction: ClipboardDirection::Sent,
            ..
        } => clip_sent.send_modify(|n| *n += 1),
        _ => {}
    }
    if let Ok(json) = serde_json::to_string(&e) {
        cb.event(&json);
    }
}

/// The session runs before anyone listens, so its state so far goes first, ahead of every later event.
fn attach(session: &ViewerSession, cb: Arc<dyn SessionCallbacks>, clip_sent: watch::Sender<u64>) {
    let clip_sent = Arc::new(clip_sent);
    let order = Arc::new(Mutex::new(()));
    let snapshot_first = order.lock();
    let events: EventSink = {
        let (cb, order, clip_sent) = (cb.clone(), order.clone(), clip_sent.clone());
        Arc::new(move |e| {
            let _after_snapshot = order.lock();
            forward(&*cb, &clip_sent, e);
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
        forward(&*cb, &clip_sent, SessionEvent::Host(host));
    }
    if let Some(v) = snap.video {
        forward(&*cb, &clip_sent, SessionEvent::VideoConfig(v));
    }
    forward(
        &*cb,
        &clip_sent,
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

/// A phone's clipboard as the engine sees it: what the app handed over, never the system clipboard itself (iOS and
/// Android tell the user about every read).
struct PhoneClipboard {
    callbacks: Arc<dyn SessionCallbacks>,
    content: Mutex<Option<ClipContent>>,
    token: AtomicU64,
}

#[derive(Clone, PartialEq)]
enum ClipContent {
    Text(String),
    Png(Vec<u8>),
}

impl PhoneClipboard {
    fn new(callbacks: Arc<dyn SessionCallbacks>) -> Self {
        Self {
            callbacks,
            content: Mutex::new(None),
            token: AtomicU64::new(0),
        }
    }

    /// False when the computer already has exactly this content.
    fn offer(&self, c: ClipContent) -> bool {
        let mut cur = self.content.lock();
        if cur.as_ref() == Some(&c) {
            return false;
        }
        *cur = Some(c);
        self.token.fetch_add(1, Ordering::Relaxed);
        true
    }
}

impl ClipboardAccess for PhoneClipboard {
    fn get_text(&self) -> Option<String> {
        match &*self.content.lock() {
            Some(ClipContent::Text(t)) => Some(t.clone()),
            _ => None,
        }
    }

    fn set_text(&self, text: &str) -> Result<(), String> {
        self.offer(ClipContent::Text(text.into()));
        self.callbacks.clipboard_text(text);
        Ok(())
    }

    fn get_image_png(&self) -> Option<Vec<u8>> {
        match &*self.content.lock() {
            Some(ClipContent::Png(p)) => Some(p.clone()),
            _ => None,
        }
    }

    fn set_image_png(&self, png: &[u8]) -> Result<(), String> {
        self.offer(ClipContent::Png(png.into()));
        self.callbacks.clipboard_image(png);
        Ok(())
    }

    fn change_token(&self) -> Option<u64> {
        Some(self.token.load(Ordering::Relaxed))
    }
}

/// A connection to a computer. It ends when this is dropped.
pub struct Session {
    session: ViewerSession,
    clipboard: Arc<PhoneClipboard>,
    /// Counts clipboard contents that left for the computer.
    sent: watch::Receiver<u64>,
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
/// Windows only takes Ctrl+Alt+Del as a request of its own.
fn chord(mods: u32, code: &str) -> Vec<InputEvent> {
    if mods == keys::CTRL | keys::ALT && code == "Delete" {
        return vec![InputEvent::SecureAttention];
    }
    let mut v: Vec<_> = keys::modifiers(mods).map(|m| key(m, true)).collect();
    v.push(key(code, true));
    v.push(key(code, false));
    v.extend(keys::modifiers(mods).rev().map(|m| key(m, false)));
    v
}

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

    /// A key by its `KeyboardEvent.code` with modifiers (see [`keys`]), pressed and released.
    pub fn tap_key(&self, mods: u32, code: &str) {
        self.session.input(chord(mods, code));
    }

    /// Characters from the on-screen keyboard while modifiers are active: "c" with [`keys::META`] is Cmd+C.
    pub fn shortcut(&self, mods: u32, text: &str) {
        for c in text.chars() {
            match keys::key_for(c, self.layout) {
                Some((code, shift)) => {
                    let mods = if shift { mods | keys::SHIFT } else { mods };
                    self.tap_key(mods, &code);
                }
                None => self.text(c.encode_utf8(&mut [0; 4])),
            }
        }
    }

    /// Puts text on the computer's clipboard and, with `paste`, pastes it there.
    pub fn send_clipboard_text(&self, text: String, paste: bool) {
        let allowed = self
            .session
            .snapshot()
            .host
            .is_none_or(|h| h.permissions.clipboard);
        if !allowed {
            if paste {
                self.text(&text);
            }
            return;
        }
        self.send_clipboard(ClipContent::Text(text), paste);
    }

    pub fn send_clipboard_image(&self, png: Vec<u8>, paste: bool) {
        self.send_clipboard(ClipContent::Png(png), paste);
    }

    fn send_clipboard(&self, content: ClipContent, paste: bool) {
        let mut sent = self.sent.clone();
        sent.borrow_and_update();
        let fresh = self.clipboard.offer(content);
        if !paste {
            return;
        }
        let mac = self
            .session
            .snapshot()
            .host
            .is_some_and(|h| h.os == Os::Macos);
        let session = self.session.clone();
        self.rt.spawn(async move {
            if fresh {
                let _ = tokio::time::timeout(PASTE_WAIT, sent.changed()).await;
                tokio::time::sleep(PASTE_SETTLE).await;
            }
            session.input(chord(if mac { keys::META } else { keys::CTRL }, "KeyV"));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_splits_at_line_breaks() {
        let e = typing("ab\r\nc");
        assert_eq!(e.len(), 4);
        assert_eq!(e[0], InputEvent::Text { text: "ab".into() });
        assert_eq!(e[1], key("Enter", true));
        assert_eq!(e[3], InputEvent::Text { text: "c".into() });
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
    fn ctrl_alt_del_is_its_own_request() {
        assert_eq!(
            chord(keys::CTRL | keys::ALT, "Delete"),
            [InputEvent::SecureAttention]
        );
        assert_eq!(chord(keys::ALT, "Delete").len(), 4);
    }

    #[test]
    fn connect_options_have_defaults() {
        let o: ConnectOptions = serde_json::from_str(r#"{"deviceId":"123456789"}"#).unwrap();
        assert!(o.direct && o.clipboard_sync && o.reconnect);
        assert_eq!(o.keyboard_layout, Layout::Us);
    }
}
