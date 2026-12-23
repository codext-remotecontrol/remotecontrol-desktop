//! Viewer session: connects to a host through the relay (switching to a direct path when possible), shows its
//! screen through the app's video channel and forwards input and commands.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::Mutex;
use rc_proto::cipher::Role;
use rc_proto::handshake::{HandshakeError, PeerInfo};
use rc_proto::msg::{ClipboardData, FileDest, Msg, Permissions, feature};
use rc_proto::relay::ServerMsg;
use rc_proto::{ViewerHandshake, relay::close};
use tokio::sync::{mpsc, oneshot, watch};

use crate::api::*;
use crate::channel::{self, ChannelEvent, ChannelEvents, ChannelHandle, CloseCause, Outbox};
use crate::clipsync::{self, ClipSync};
use crate::files::{self, Files};
use crate::host_session::HANDOVER;
use crate::identity::{Identity, KnownHosts, display_name};
use crate::link::Link;
use crate::platform::Platform;
use crate::recorder::{self, Recorder};
use crate::relay::{self, RelayError, RelayIn};
use crate::video;

const PAIR_TIMEOUT: Duration = Duration::from_secs(30);
const HANDSHAKE_STEP: Duration = Duration::from_secs(15);
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(150);
const RECONNECT_WINDOW: Duration = Duration::from_secs(60);
const MAX_RECONNECTS: u32 = 6;
/// A restart counts as under way when the connection drops this soon after the host confirmed it.
const RESTART_DROP_WINDOW: Duration = Duration::from_secs(120);
/// How long the host may stay online after confirming a restart before we assume it did not restart.
const RESTART_OFFLINE_WAIT: Duration = Duration::from_secs(90);
/// The next host may be online before we notice that the last one left.
const HANDOVER_OFFLINE_WAIT: Duration = Duration::from_secs(3);
/// Such a change mostly takes seconds, so ask more often at first. Not for long: the relay limits how often.
const SWITCHING_POLL: Duration = Duration::from_secs(1);
const SWITCHING_POLL_FOR: Duration = Duration::from_secs(10);

pub type EventSink = Arc<dyn Fn(SessionEvent) + Send + Sync>;
pub type VideoSink = Arc<dyn Fn(Vec<u8>) + Send + Sync>;

#[derive(Clone)]
pub struct ViewerOptions {
    pub relay_url: String,
    /// The host's 9-digit id.
    pub device_id: String,
    pub password: Option<String>,
    /// This device as the host sees it.
    pub name: String,
    pub own_device_id: Option<String>,
    /// This device's identity: its key signs every handshake so the host can recognise the device again.
    /// `None` = a key made up for this session (the host then never sees it as a known device).
    pub identity: Option<Identity>,
    pub app_version: String,
    pub known_hosts: KnownHosts,
    /// Try LAN / Tailscale links (setting `directConnections`).
    pub direct: bool,
    /// Also dial loopback candidates (tests).
    pub allow_loopback: bool,
    pub decode_mode: DecodeMode,
    pub clipboard_sync: bool,
    pub quality: Quality,
    /// 0 = the quality's default.
    pub max_fps: u32,
    /// Default folder for fetched files; `None` = Downloads.
    pub downloads_dir: Option<PathBuf>,
    /// Reconnect automatically after network failures (sessions with a password only).
    pub reconnect: bool,
    /// After `restart`: how long to wait for the computer to come back.
    pub restart_wait: Duration,
    /// When someone logs in or out there: how long to wait for the other host.
    pub handover_wait: Duration,
    /// How often to ask the relay whether the computer is back.
    pub presence_every: Duration,
}

impl ViewerOptions {
    pub fn new(relay_url: &str, device_id: &str) -> Self {
        Self {
            relay_url: relay_url.into(),
            device_id: device_id.into(),
            password: None,
            name: "Viewer".into(),
            own_device_id: None,
            identity: None,
            app_version: env!("CARGO_PKG_VERSION").into(),
            known_hosts: KnownHosts::in_memory(),
            direct: true,
            allow_loopback: false,
            decode_mode: DecodeMode::Webcodecs,
            clipboard_sync: true,
            quality: Quality::Balanced,
            max_fps: 0,
            downloads_dir: None,
            reconnect: true,
            restart_wait: Duration::from_secs(10 * 60),
            handover_wait: Duration::from_secs(3 * 60),
            presence_every: Duration::from_secs(4),
        }
    }
}

enum ViewerCmd {
    Input(Vec<InputEvent>),
    Command(SessionCommand),
    RetryWithPassword(String),
    AcceptHostKey,
    /// The answer: whether it left for the host.
    Clipboard(ClipboardData, oneshot::Sender<bool>),
    Attached,
    KillDirect,
}

#[derive(Clone)]
struct ViewState {
    status: SessionStatus,
    sas: Option<String>,
    host: Option<HostDetails>,
    video: Option<VideoConfig>,
    code: Option<CloseCode>,
    reason: Option<String>,
    stats: Option<SessionEvent>,
    /// The viewer asked for sound (kept across reconnects).
    audio_on: bool,
    /// What the viewer changed in the session, kept across reconnects.
    quality: Option<(Quality, u32)>,
    clipboard_sync: Option<bool>,
    decode_mode: Option<DecodeMode>,
    audio_config: Option<SessionEvent>,
    /// Lock the host when we end the session.
    lock_on_end: bool,
    recording: Option<SessionEvent>,
}

struct Shared {
    state: ViewState,
    events: Option<EventSink>,
    video: Option<VideoSink>,
    /// Host key presented when the pinned one did not match (for `accept_host_key_change`).
    offered_key: Option<[u8; 32]>,
    /// When the host confirmed a restart we asked for.
    restart_confirmed: Option<Instant>,
}

struct ViewerInner {
    session_id: String,
    device_id: String,
    shared: Mutex<Shared>,
    recorder: Mutex<Option<Recorder>>,
    cmd: mpsc::UnboundedSender<ViewerCmd>,
    done: watch::Receiver<bool>,
}

impl ViewerInner {
    fn emit(&self, ev: SessionEvent) {
        let sink = {
            let mut s = self.shared.lock();
            match &ev {
                SessionEvent::Status {
                    status,
                    sas,
                    reason,
                    code,
                } => {
                    s.state.status = *status;
                    s.state.sas = sas.clone();
                    s.state.reason = reason.clone();
                    s.state.code = *code;
                }
                SessionEvent::Host(h) => s.state.host = Some(h.clone()),
                SessionEvent::VideoConfig(v) => {
                    s.state.video = Some(*v);
                    if let Some(h) = s.state.host.as_mut() {
                        h.active_display = v.display;
                    }
                }
                SessionEvent::Permissions { permissions } => {
                    if let Some(h) = s.state.host.as_mut() {
                        h.permissions = *permissions;
                    }
                }
                SessionEvent::Stats { .. } => s.state.stats = Some(ev.clone()),
                SessionEvent::Recording { .. } => s.state.recording = Some(ev.clone()),
                _ => {}
            }
            s.events.clone()
        };
        if let Some(sink) = sink {
            sink(ev);
        }
    }

    fn status(&self, status: SessionStatus) {
        self.emit(SessionEvent::Status {
            status,
            sas: None,
            reason: None,
            code: None,
        });
    }

    fn video_sink(&self) -> Option<VideoSink> {
        self.shared.lock().video.clone()
    }

    /// Hands a frame to the recording, if one runs. Returns true when a key frame should be requested.
    fn record_frame(&self, seq: u32, key: bool, ts_us: u64, data: &[u8]) -> bool {
        self.recorder
            .lock()
            .as_mut()
            .is_some_and(|r| r.frame(seq, key, ts_us, data))
    }

    /// Starts or stops recording. Returns true when a recording started (it waits for a key frame).
    fn set_recording(self: &Arc<Self>, enabled: bool, dir: Option<String>) -> bool {
        let mut slot = self.recorder.lock();
        if !enabled {
            if let Some(r) = slot.as_mut() {
                r.stop();
            }
            return false;
        }
        if slot.as_ref().is_some_and(Recorder::is_active) {
            return false;
        }
        let host = self
            .shared
            .lock()
            .state
            .host
            .as_ref()
            .map(|h| h.name.clone());
        let host = host.unwrap_or_else(|| rc_proto::id::format_id(&self.device_id));
        let dir = dir
            .filter(|d| !d.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(recorder::default_dir);
        let weak = Arc::downgrade(self);
        let events = Arc::new(move |e: SessionEvent| {
            if let Some(me) = weak.upgrade() {
                me.emit(e);
            }
        });
        *slot = Recorder::start(dir, &host, events);
        slot.is_some()
    }

    fn stop_recording(&self) {
        if let Some(r) = self.recorder.lock().as_mut() {
            r.stop();
        }
    }
}

/// A connection to another computer. Cheap to clone; all methods are non-blocking. The session ends when the
/// app calls [`ViewerSession::disconnect`] or drops every clone.
#[derive(Clone)]
pub struct ViewerSession {
    inner: Arc<ViewerInner>,
    _guard: Arc<DropGuard>,
}

/// Ends the session when the last [`ViewerSession`] clone is dropped.
struct DropGuard(mpsc::UnboundedSender<ViewerCmd>);

impl Drop for DropGuard {
    fn drop(&mut self) {
        let _ = self.0.send(ViewerCmd::Command(SessionCommand::Disconnect));
    }
}

impl ViewerSession {
    /// Starts connecting (`connect`). Must be called inside a tokio runtime.
    pub fn connect(opts: ViewerOptions, platform: Platform) -> Self {
        let session_id = hex::encode(rand::random::<[u8; 8]>());
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (done_tx, done_rx) = watch::channel(false);
        let device_id =
            rc_proto::id::normalize_id(&opts.device_id).unwrap_or_else(|| opts.device_id.clone());
        let inner = Arc::new(ViewerInner {
            session_id,
            device_id,
            shared: Mutex::new(Shared {
                state: ViewState {
                    status: SessionStatus::Connecting,
                    sas: None,
                    host: None,
                    video: None,
                    code: None,
                    reason: None,
                    stats: None,
                    audio_on: false,
                    quality: None,
                    clipboard_sync: None,
                    decode_mode: None,
                    audio_config: None,
                    lock_on_end: false,
                    recording: None,
                },
                events: None,
                video: None,
                offered_key: None,
                restart_confirmed: None,
            }),
            recorder: Mutex::new(None),
            cmd: cmd_tx,
            done: done_rx,
        });
        tokio::spawn(run(Arc::downgrade(&inner), opts, platform, cmd_rx, done_tx));
        let guard = Arc::new(DropGuard(inner.cmd.clone()));
        Self {
            inner,
            _guard: guard,
        }
    }

    pub fn session_id(&self) -> &str {
        &self.inner.session_id
    }

    pub fn device_id(&self) -> &str {
        &self.inner.device_id
    }

    /// `session_attach`: routes events and video to a (new) window and returns the current state. A key frame is
    /// requested so the window gets a picture right away.
    pub fn attach(&self, events: EventSink, video: VideoSink) -> SessionSnapshot {
        let (snap, recording) = {
            let mut s = self.inner.shared.lock();
            s.events = Some(events);
            s.video = Some(video);
            (self.snapshot_locked(&s), s.state.recording.clone())
        };
        if let Some(ev @ SessionEvent::Recording { active: true, .. }) = recording {
            self.inner.emit(ev);
        }
        let _ = self.inner.cmd.send(ViewerCmd::Attached);
        snap
    }

    pub fn detach(&self) {
        let mut s = self.inner.shared.lock();
        s.events = None;
        s.video = None;
    }

    fn snapshot_locked(&self, s: &Shared) -> SessionSnapshot {
        SessionSnapshot {
            session_id: self.inner.session_id.clone(),
            device_id: self.inner.device_id.clone(),
            status: s.state.status,
            sas: s.state.sas.clone(),
            host: s.state.host.clone(),
            video: s.state.video,
            code: s.state.code,
            reason: s.state.reason.clone(),
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let s = self.inner.shared.lock();
        self.snapshot_locked(&s)
    }

    /// The latest `stats` event, if any.
    pub fn stats(&self) -> Option<SessionEvent> {
        self.inner.shared.lock().state.stats.clone()
    }

    /// `session_input`: one batch per animation frame.
    pub fn input(&self, events: Vec<InputEvent>) {
        let _ = self.inner.cmd.send(ViewerCmd::Input(events));
    }

    /// Puts this on the host's clipboard, also without clipboard sync. Resolves to false when it can't: not connected,
    /// not allowed or too large. Keys sent after that arrive after it.
    pub fn send_clipboard(&self, data: ClipboardData) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let _ = self.inner.cmd.send(ViewerCmd::Clipboard(data, tx));
        rx
    }

    /// `session_command`. Recording starts and stops in any state, also while reconnecting.
    pub fn command(&self, cmd: SessionCommand) {
        match cmd {
            SessionCommand::Record { enabled, dir } => {
                if self.inner.set_recording(enabled, dir) {
                    let _ = self
                        .inner
                        .cmd
                        .send(ViewerCmd::Command(SessionCommand::Keyframe));
                }
                return;
            }
            SessionCommand::Disconnect => self.inner.stop_recording(),
            _ => {}
        }
        let _ = self.inner.cmd.send(ViewerCmd::Command(cmd));
    }

    pub fn disconnect(&self) {
        self.command(SessionCommand::Disconnect);
    }

    /// `session_retry_with_password`.
    pub fn retry_with_password(&self, password: String) {
        let _ = self.inner.cmd.send(ViewerCmd::RetryWithPassword(password));
    }

    /// `accept_host_key_change`: pins the key the host presented and reconnects.
    pub fn accept_host_key_change(&self) {
        let _ = self.inner.cmd.send(ViewerCmd::AcceptHostKey);
    }

    /// Fingerprint of the key the host presented when it did not match the pinned one.
    pub fn offered_fingerprint(&self) -> Option<String> {
        self.inner
            .shared
            .lock()
            .offered_key
            .map(|k| rc_proto::keys::fingerprint(&k))
    }

    /// Waits until the session task has ended (after `disconnect`), including a running recording's last file.
    pub async fn wait_ended(&self) {
        let mut rx = self.inner.done.clone();
        let _ = rx.wait_for(|d| *d).await;
    }

    pub fn is_ended(&self) -> bool {
        *self.inner.done.borrow()
    }

    #[doc(hidden)]
    pub fn kill_direct(&self) {
        let _ = self.inner.cmd.send(ViewerCmd::KillDirect);
    }
}

struct Closed {
    code: CloseCode,
    reason: String,
    /// The computer goes on with another host process.
    handover: bool,
}

fn closed(code: CloseCode, reason: impl Into<String>) -> Closed {
    Closed {
        code,
        reason: reason.into(),
        handover: false,
    }
}

fn relay_code(code: &str) -> Closed {
    match code {
        "offline" => closed(CloseCode::Offline, "the computer is offline"),
        "timeout" => closed(CloseCode::Timeout, "the computer did not answer"),
        "rate_limited" => closed(
            CloseCode::Network,
            "too many connection attempts, try again in a minute",
        ),
        other => closed(CloseCode::Network, format!("relay error: {other}")),
    }
}

fn relay_close(code: Option<u16>, reason: &str) -> Closed {
    match code {
        Some(close::OFFLINE) => relay_code("offline"),
        Some(close::TIMEOUT) => relay_code("timeout"),
        Some(close::RATE_LIMITED) => relay_code("rate_limited"),
        Some(close::PEER_LEFT) => closed(CloseCode::PeerLeft, "the computer left"),
        _ => closed(
            CloseCode::Network,
            format!("relay closed the connection {reason}")
                .trim()
                .to_string(),
        ),
    }
}

fn handshake_error(e: &HandshakeError) -> Closed {
    match e {
        HandshakeError::WrongPassword => closed(CloseCode::WrongPassword, "wrong password"),
        HandshakeError::LockedOut { secs } => closed(
            CloseCode::LockedOut,
            format!(
                "too many wrong passwords, try again in {} min",
                secs.div_ceil(60)
            ),
        ),
        HandshakeError::Denied => closed(CloseCode::Denied, "the session was declined"),
        HandshakeError::PasswordRequired => closed(
            CloseCode::PasswordRequired,
            "this computer requires a password",
        ),
        HandshakeError::Busy => closed(CloseCode::Network, "the computer is busy"),
        HandshakeError::Version { .. } => closed(CloseCode::Version, "incompatible app versions"),
        HandshakeError::Internal => closed(CloseCode::Network, "the computer reported an error"),
    }
}

fn proto_error(e: rc_proto::Error) -> Closed {
    match e {
        rc_proto::Error::Rejected(h) => handshake_error(&h),
        rc_proto::Error::Version(_) => closed(CloseCode::Version, "incompatible app versions"),
        other => closed(CloseCode::Network, format!("handshake failed: {other}")),
    }
}

fn bye_code(reason: &str) -> Closed {
    if let Some(message) = reason.strip_prefix("error: ") {
        return closed(CloseCode::ClosedByHost, message);
    }
    match reason {
        HANDOVER => Closed {
            handover: true,
            ..closed(CloseCode::PeerLeft, "the computer changed its session")
        },
        "denied" => closed(CloseCode::Denied, "the session was declined"),
        "timeout" => closed(CloseCode::Timeout, "nobody answered the request"),
        _ => closed(CloseCode::ClosedByHost, "the other side ended the session"),
    }
}

/// Ends of a connection that a restart explains.
fn restart_explains(code: CloseCode) -> bool {
    retryable(code) || code == CloseCode::ClosedByHost
}

fn retryable(code: CloseCode) -> bool {
    matches!(
        code,
        CloseCode::Network | CloseCode::PeerLeft | CloseCode::Timeout | CloseCode::Offline
    )
}

async fn run(
    inner: std::sync::Weak<ViewerInner>,
    opts: ViewerOptions,
    platform: Platform,
    cmd_rx: mpsc::UnboundedReceiver<ViewerCmd>,
    done: watch::Sender<bool>,
) {
    run_session(&inner, opts, platform, cmd_rx).await;
    let writer = inner.upgrade().and_then(|me| {
        let mut slot = me.recorder.lock();
        let r = slot.as_mut()?;
        r.stop();
        r.take_thread()
    });
    if let Some(w) = writer {
        let _ = tokio::task::spawn_blocking(move || w.join()).await;
    }
    let _ = done.send(true);
}

async fn run_session(
    inner: &std::sync::Weak<ViewerInner>,
    mut opts: ViewerOptions,
    platform: Platform,
    mut cmd_rx: mpsc::UnboundedReceiver<ViewerCmd>,
) {
    if opts.identity.is_none() {
        opts.identity = Some(Identity::ephemeral());
    }
    let mut ever_connected = false;
    let mut retries = 0u32;
    let mut retry_since: Option<Instant> = None;
    // A one-time password works once; reconnects after it ask the host for approval instead.
    let mut otp_used = false;
    // Set while we wait for the computer to come back from a restart or a change of its session.
    let mut away: Option<Away> = None;
    loop {
        let Some(me) = inner.upgrade() else { break };
        me.status(match &away {
            Some(a) => a.status,
            None if ever_connected => SessionStatus::Reconnecting,
            None => SessionStatus::Connecting,
        });
        let mut connected = None;
        {
            let state = &me.shared.lock().state;
            (opts.quality, opts.max_fps) = state.quality.unwrap_or((opts.quality, opts.max_fps));
            opts.clipboard_sync = state.clipboard_sync.unwrap_or(opts.clipboard_sync);
            opts.decode_mode = state.decode_mode.unwrap_or(opts.decode_mode);
        }
        let attempt_opts = if otp_used {
            ViewerOptions {
                password: None,
                ..opts.clone()
            }
        } else {
            opts.clone()
        };
        let mut result =
            connect_once(&me, &attempt_opts, &platform, &mut cmd_rx, &mut connected).await;
        if let Some(mode) = connected {
            ever_connected = true;
            retries = 0;
            retry_since = None;
            away = None;
            otp_used = mode == AuthMode::OneTimePassword;
        }
        let confirmed = me.shared.lock().restart_confirmed.take();
        let mut offline_first = None;
        if opts.reconnect
            && restart_explains(result.code)
            && confirmed.is_some_and(|t| t.elapsed() < RESTART_DROP_WINDOW)
        {
            away = Some(Away {
                status: SessionStatus::Restarting,
                often_until: Instant::now(),
                until: Instant::now() + opts.restart_wait,
            });
            offline_first = Some(RESTART_OFFLINE_WAIT);
        } else if opts.reconnect && result.handover && away.is_none() {
            away = Some(Away {
                status: SessionStatus::Switching,
                often_until: Instant::now() + SWITCHING_POLL_FOR,
                until: Instant::now() + opts.handover_wait,
            });
            offline_first = Some(HANDOVER_OFFLINE_WAIT);
        }
        if let Some(Away {
            status,
            until,
            often_until,
        }) = away
            && match status {
                SessionStatus::Switching => retryable(result.code),
                _ => restart_explains(result.code),
            }
        {
            tracing::info!(reason = %result.reason, ?status, "waiting for the computer to come back");
            me.emit(SessionEvent::Status {
                status,
                sas: None,
                reason: None,
                code: None,
            });
            drop(me);
            match wait_for_host(&opts, inner, &mut cmd_rx, until, offline_first, often_until).await
            {
                HostWait::Back => continue,
                HostWait::Stop => break,
                HostWait::GaveUp => {
                    away = None;
                    result = closed(
                        CloseCode::Timeout,
                        match status {
                            SessionStatus::Restarting => {
                                "the computer did not come back after the restart"
                            }
                            _ => "the computer did not come back",
                        },
                    );
                }
            }
            let Some(again) = inner.upgrade() else { break };
            return_closed(&again, &result);
            if !wait_for_retry(inner, &mut opts, &mut cmd_rx, &mut otp_used).await {
                return;
            }
            retries = 0;
            retry_since = None;
            continue;
        }
        away = None;
        let can_retry = opts.reconnect
            && ever_connected
            && retryable(result.code)
            && retries < MAX_RECONNECTS
            && retry_since.is_none_or(|t| t.elapsed() < RECONNECT_WINDOW);
        if can_retry {
            retries += 1;
            retry_since.get_or_insert_with(Instant::now);
            tracing::info!(retries, reason = %result.reason, "connection lost, reconnecting");
            me.emit(SessionEvent::Status {
                status: SessionStatus::Reconnecting,
                sas: None,
                reason: Some(result.reason),
                code: None,
            });
            let wait = Duration::from_millis(500) * 2u32.pow(retries.min(4));
            drop(me);
            match wait_or_cmd(&mut cmd_rx, wait).await {
                WaitEnd::Elapsed => continue,
                WaitEnd::Stop => break,
                WaitEnd::Cmd(c) => {
                    otp_used &= !matches!(c, ViewerCmd::RetryWithPassword(_));
                    if !restart_cmd(inner, &mut opts, c) {
                        break;
                    }
                    continue;
                }
            }
        }
        return_closed(&me, &result);
        if result.code == CloseCode::ClosedByMe {
            break;
        }
        drop(me);
        if !wait_for_retry(inner, &mut opts, &mut cmd_rx, &mut otp_used).await {
            return;
        }
        retries = 0;
        retry_since = None;
    }
}

fn return_closed(me: &ViewerInner, result: &Closed) {
    tracing::info!(code = ?result.code, reason = %result.reason, "viewer session closed");
    me.stop_recording();
    me.emit(SessionEvent::Status {
        status: SessionStatus::Closed,
        sas: None,
        reason: Some(result.reason.clone()),
        code: Some(result.code),
    });
}

/// Closed: waits for a retry (password, accepted host key). Returns false when the session should end.
async fn wait_for_retry(
    inner: &std::sync::Weak<ViewerInner>,
    opts: &mut ViewerOptions,
    cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>,
    otp_used: &mut bool,
) -> bool {
    loop {
        match cmd_rx.recv().await {
            None => return false,
            Some(c) => match c {
                ViewerCmd::RetryWithPassword(_) | ViewerCmd::AcceptHostKey => {
                    *otp_used &= !matches!(c, ViewerCmd::RetryWithPassword(_));
                    if restart_cmd(inner, opts, c) {
                        return true;
                    }
                }
                ViewerCmd::Command(SessionCommand::Disconnect) => return false,
                _ => {}
            },
        }
    }
}

/// Why the computer is away and until when we wait for it.
#[derive(Clone, Copy)]
struct Away {
    status: SessionStatus,
    often_until: Instant,
    until: Instant,
}

enum HostWait {
    Back,
    Stop,
    GaveUp,
}

/// Asks the relay until the host is online again. With `offline_first` it first waits for the host to go offline
/// (the app may still be quitting), at most that long.
async fn wait_for_host(
    opts: &ViewerOptions,
    inner: &std::sync::Weak<ViewerInner>,
    cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>,
    until: Instant,
    mut offline_first: Option<Duration>,
    often_until: Instant,
) -> HostWait {
    let Some(id) = inner.upgrade().map(|me| me.device_id.clone()) else {
        return HostWait::Stop;
    };
    let started = Instant::now();
    loop {
        if Instant::now() >= until {
            return HostWait::GaveUp;
        }
        let ask = relay::presence(&opts.relay_url, std::slice::from_ref(&id));
        let online = tokio::select! {
            r = ask => r.ok().map(|m| m.get(&id).is_some_and(|p| p.online)),
            _ = until_disconnect(cmd_rx) => return HostWait::Stop,
        };
        match online {
            Some(false) => offline_first = None,
            Some(true) if offline_first.is_none_or(|max| started.elapsed() >= max) => {
                return HostWait::Back;
            }
            _ => {}
        }
        let every = match Instant::now() < often_until {
            true => opts.presence_every.min(SWITCHING_POLL),
            false => opts.presence_every,
        };
        match wait_or_cmd(cmd_rx, every).await {
            WaitEnd::Stop => return HostWait::Stop,
            WaitEnd::Elapsed | WaitEnd::Cmd(_) => {}
        }
    }
}

enum WaitEnd {
    Elapsed,
    Stop,
    Cmd(ViewerCmd),
}

async fn wait_or_cmd(cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>, wait: Duration) -> WaitEnd {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return WaitEnd::Elapsed,
            c = cmd_rx.recv() => match c {
                None | Some(ViewerCmd::Command(SessionCommand::Disconnect)) => return WaitEnd::Stop,
                Some(c @ (ViewerCmd::RetryWithPassword(_) | ViewerCmd::AcceptHostKey)) => return WaitEnd::Cmd(c),
                Some(_) => {}
            }
        }
    }
}

/// Applies a retry command. Returns false when the session should end instead.
fn restart_cmd(
    inner: &std::sync::Weak<ViewerInner>,
    opts: &mut ViewerOptions,
    c: ViewerCmd,
) -> bool {
    let Some(me) = inner.upgrade() else {
        return false;
    };
    match c {
        ViewerCmd::RetryWithPassword(pw) => {
            opts.password = Some(pw).filter(|p| !p.trim().is_empty());
            true
        }
        ViewerCmd::AcceptHostKey => {
            let key = me.shared.lock().offered_key.take();
            match key {
                Some(k) => {
                    opts.known_hosts.pin(&me.device_id, k);
                    true
                }
                None => false,
            }
        }
        _ => true,
    }
}

/// Reads relay control messages until paired, while still honouring a disconnect.
async fn wait_paired(
    ws: &mut relay::Ws,
    cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>,
) -> Result<(), Closed> {
    let deadline = tokio::time::Instant::now() + PAIR_TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        tokio::select! {
            m = relay::next_msg(ws, left) => match m {
                Ok(RelayIn::Msg(ServerMsg::Paired)) => return Ok(()),
                Ok(RelayIn::Msg(ServerMsg::Waiting { sid })) => tracing::debug!(%sid, "waiting for the host"),
                Ok(RelayIn::Msg(ServerMsg::Error { code, .. })) => return Err(relay_code(&code)),
                Ok(RelayIn::Closed { code, reason }) => return Err(relay_close(code, &reason)),
                Ok(_) => {}
                Err(RelayError::Timeout) => return Err(closed(CloseCode::Timeout, "the computer did not answer")),
                Err(e) => return Err(closed(CloseCode::Network, e.to_string())),
            },
            c = cmd_rx.recv() => {
                if matches!(c, None | Some(ViewerCmd::Command(SessionCommand::Disconnect))) {
                    return Err(closed(CloseCode::ClosedByMe, "disconnected"));
                }
            }
        }
    }
}

/// Resolves when the app asks to disconnect (or drops the session); other commands are dropped meanwhile.
async fn until_disconnect(cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>) {
    loop {
        if matches!(
            cmd_rx.recv().await,
            None | Some(ViewerCmd::Command(SessionCommand::Disconnect))
        ) {
            return;
        }
    }
}

async fn recv_step(
    link: &mut Link,
    cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>,
) -> Result<Vec<u8>, Closed> {
    tokio::select! {
        r = link.recv(HANDSHAKE_STEP) => r.map_err(|e| match e {
            crate::link::LinkEnd::Relay { code, reason } => relay_close(code, &reason),
            other => closed(CloseCode::Network, other.to_string()),
        }),
        _ = until_disconnect(cmd_rx) => Err(closed(CloseCode::ClosedByMe, "disconnected")),
    }
}

async fn connect_once(
    me: &Arc<ViewerInner>,
    opts: &ViewerOptions,
    platform: &Platform,
    cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>,
    connected: &mut Option<AuthMode>,
) -> Closed {
    let base = match relay::normalize_relay_url(&opts.relay_url) {
        Ok(b) => b,
        Err(e) => return closed(CloseCode::Network, e.to_string()),
    };
    let os = Os::current();
    let url = relay::endpoint(
        &base,
        rc_proto::relay::PATH_CONNECT,
        &[
            ("id", &me.device_id),
            ("name", &opts.name),
            ("os", os.as_str()),
        ],
    );
    let mut ws = tokio::select! {
        r = relay::ws_connect(&url) => match r {
            Ok(ws) => ws,
            Err(e) => return closed(CloseCode::Network, e.to_string()),
        },
        _ = until_disconnect(cmd_rx) => return closed(CloseCode::ClosedByMe, "disconnected"),
    };
    if let Err(c) = wait_paired(&mut ws, cmd_rx).await {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            tokio_tungstenite::WebSocketStream::close(&mut ws, None),
        )
        .await;
        return c;
    }
    me.status(SessionStatus::Handshaking);
    let mut link = Link::relay(ws);
    let identity = opts.identity.clone().unwrap_or_else(Identity::ephemeral);
    let info = PeerInfo {
        name: opts.name.clone(),
        os: rc_proto::handshake::Os::current(),
        app_version: opts.app_version.clone(),
        device_id: opts
            .own_device_id
            .clone()
            .or_else(|| opts.identity.as_ref().map(|i| i.id())),
    };
    let (hs, hello) = ViewerHandshake::start(info, opts.password.as_deref(), &identity.key());
    if let Err(e) = link.send(hello).await {
        return closed(CloseCode::Network, e.to_string());
    }
    let server_hello = match recv_step(&mut link, cmd_rx).await {
        Ok(p) => p,
        Err(c) => return c,
    };
    let pending = match hs.on_server_hello(&server_hello, None) {
        Ok(p) => p,
        Err(e) => {
            link.close().await;
            return proto_error(e);
        }
    };
    let fingerprint = rc_proto::keys::fingerprint(&pending.host_key);
    if let Some(pinned) = opts.known_hosts.get(&me.device_id)
        && pinned != pending.host_key
    {
        me.shared.lock().offered_key = Some(pending.host_key);
        link.close().await;
        return closed(
            CloseCode::HostKeyChanged,
            format!("the computer's identity changed (new fingerprint {fingerprint})"),
        );
    }
    if let Err(e) = link.send(pending.packet.clone()).await {
        return closed(CloseCode::Network, e.to_string());
    }
    let first = match recv_step(&mut link, cmd_rx).await {
        Ok(p) => p,
        Err(c) => return c,
    };
    let (mode, keys) = match pending.resolve(&first) {
        Ok(v) => v,
        Err(e) => {
            link.close().await;
            return proto_error(e);
        }
    };
    // With a password the session must be password-authenticated: never fall back to an approval request.
    if pending.with_password && mode == rc_proto::AuthMode::Approved {
        link.close().await;
        return closed(
            CloseCode::ClosedByHost,
            "the computer skipped the password check",
        );
    }
    let (channel, mut events) = channel::spawn(Role::Viewer, &keys, link, Some(first));

    // Authorization: AuthOk, or AwaitingApproval / SecondFactorRequired followed by AuthOk / Bye.
    let mut approval = false;
    let mut code_asked = false;
    let deadline = tokio::time::Instant::now() + HANDSHAKE_STEP;
    let permissions = loop {
        let wait = if approval || code_asked {
            APPROVAL_TIMEOUT
        } else {
            deadline.saturating_duration_since(tokio::time::Instant::now())
        };
        let ev = tokio::select! {
            ev = tokio::time::timeout(wait, events.recv()) => ev,
            c = cmd_rx.recv() => {
                match c {
                    None | Some(ViewerCmd::Command(SessionCommand::Disconnect)) => {
                        channel.close(Some("closed-by-viewer".into())).await;
                        return closed(CloseCode::ClosedByMe, "disconnected");
                    }
                    Some(ViewerCmd::Command(SessionCommand::SecondFactor { code, trust })) if code_asked => {
                        let code: String = code.chars().take(16).collect();
                        channel.outbox.send(Msg::SecondFactor { code, trust }).await;
                    }
                    _ => {}
                }
                continue;
            }
        };
        match ev {
            Err(_) => {
                channel.close(None).await;
                return closed(
                    CloseCode::Timeout,
                    if approval {
                        "nobody answered the request"
                    } else {
                        "the computer did not answer"
                    },
                );
            }
            Ok(None) | Ok(Some(ChannelEvent::Closed(_))) => {
                return closed(CloseCode::PeerLeft, "the computer closed the connection");
            }
            Ok(Some(ChannelEvent::Msg(Msg::SecondFactorRequired { wrong })))
                if pending.with_password =>
            {
                if !code_asked {
                    code_asked = true;
                    channel
                        .outbox
                        .send(Msg::Features {
                            list: vec![feature::SECOND_FACTOR.to_string()],
                        })
                        .await;
                }
                me.emit(SessionEvent::Status {
                    status: SessionStatus::AwaitingCode,
                    sas: None,
                    reason: wrong.then(|| "wrong-code".to_string()),
                    code: None,
                });
            }
            Ok(Some(ChannelEvent::Msg(Msg::AwaitingApproval))) => {
                approval = true;
                me.emit(SessionEvent::Status {
                    status: SessionStatus::AwaitingApproval,
                    sas: Some(pending.sas.clone()),
                    reason: None,
                    code: None,
                });
            }
            Ok(Some(ChannelEvent::Msg(Msg::AuthOk {
                mode: said,
                permissions,
            }))) => {
                // The keys decide the mode; an approval is valid only after the code was shown.
                if said != mode || (mode == rc_proto::AuthMode::Approved && !approval) {
                    channel.close(Some("protocol".into())).await;
                    return closed(
                        CloseCode::ClosedByHost,
                        "the computer broke the sign-in rules",
                    );
                }
                break permissions;
            }
            Ok(Some(ChannelEvent::Msg(Msg::Bye { reason }))) => {
                channel.close(None).await;
                return bye_code(&reason);
            }
            Ok(Some(_)) => {}
        }
    };
    if opts.known_hosts.get(&me.device_id).is_none() {
        opts.known_hosts.pin(&me.device_id, pending.host_key);
    }
    *connected = Some(mode.into());
    me.status(SessionStatus::Connected);
    let host = HostDetails {
        name: display_name(&pending.host_info.name),
        os: pending.host_info.os.into(),
        hostname: String::new(),
        displays: Vec::new(),
        active_display: 0,
        permissions,
        auth_mode: mode.into(),
        fingerprint,
        features: Vec::new(),
    };
    Live::new(me.clone(), opts, platform, channel, host)
        .run(&mut events, cmd_rx)
        .await
}

/// Native decoding on its own thread; it hands I420 frames to the video sink, then acknowledges them.
struct Decoder {
    tx: std::sync::mpsc::SyncSender<(u32, bool, u64, Vec<u8>)>,
}

impl Decoder {
    fn spawn(me: &Arc<ViewerInner>, platform: &Platform, outbox: Outbox) -> Result<Self, String> {
        let mut dec = (platform.open_decoder)().map_err(|e| e.to_string())?;
        let (tx, rx) = std::sync::mpsc::sync_channel::<(u32, bool, u64, Vec<u8>)>(8);
        let weak = Arc::downgrade(me);
        std::thread::Builder::new()
            .name("rc-decoder".into())
            .spawn(move || {
                rc_media::prioritize_current_thread();
                for (seq, key, ts, data) in rx {
                    match dec.decode(&data) {
                        Ok(Some(f)) => {
                            crate::trace::mark(seq, crate::trace::Stage::Decoded, Instant::now());
                            let Some(me) = weak.upgrade() else { return };
                            if let Some(sink) = me.video_sink() {
                                sink(video::native_packet(
                                    seq, key, ts, f.width, f.height, &f.i420,
                                ));
                            }
                        }
                        Ok(None) => {}
                        Err(e) => tracing::debug!("decode failed: {e}"),
                    }
                    if !outbox.send_blocking(Msg::VideoAck { seq }) {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { tx })
    }
}

struct Live {
    me: Arc<ViewerInner>,
    opts: ViewerOptions,
    platform: Platform,
    channel: ChannelHandle,
    outbox: Outbox,
    host: HostDetails,
    permissions: Permissions,
    mode: DecodeMode,
    decoder: Option<Decoder>,
    want_key: bool,
    encoder: String,
    path: PathKind,
    files: Files,
    next_file: u32,
    fetches: HashMap<u32, PathBuf>,
    clip: Arc<ClipSync>,
    clip_wanted: bool,
    frames: u32,
    bytes_at: u64,
    last_stats: Instant,
    dialing: bool,
    candidates: Vec<std::net::SocketAddr>,
    redial: Redial,
    audio_seq: u32,
}

/// When to try the direct link again after it failed or died: 2 s, 5 s, 15 s, then every 60 s. The sequence starts
/// over once a direct link lived for a minute.
#[derive(Default)]
struct Redial {
    attempt: u32,
    next: Option<Instant>,
    up_since: Option<Instant>,
}

impl Redial {
    const STEPS: [u64; 4] = [2, 5, 15, 60];

    fn schedule(&mut self) {
        if self
            .up_since
            .take()
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.attempt = 0;
        }
        let secs = Self::STEPS[(self.attempt as usize).min(Self::STEPS.len() - 1)];
        self.attempt += 1;
        self.next = Some(Instant::now() + Duration::from_secs(secs));
    }

    fn due(&self) -> bool {
        self.next.is_some_and(|t| Instant::now() >= t)
    }
}

impl Live {
    fn new(
        me: Arc<ViewerInner>,
        opts: &ViewerOptions,
        platform: &Platform,
        channel: ChannelHandle,
        host: HostDetails,
    ) -> Self {
        let outbox = channel.outbox.clone();
        let file_events = {
            let weak = Arc::downgrade(&me);
            Arc::new(move |t: FileTransfer| {
                if let Some(me) = weak.upgrade() {
                    me.emit(SessionEvent::File { transfer: t });
                }
            })
        };
        let permissions = host.permissions;
        let clip = ClipSync::new(
            platform.clipboard.clone(),
            opts.clipboard_sync && permissions.clipboard,
        );
        {
            let weak = Arc::downgrade(&me);
            let weak2 = weak.clone();
            let emit = move |weak: &std::sync::Weak<ViewerInner>, direction, kind| {
                if let Some(me) = weak.upgrade() {
                    me.emit(SessionEvent::Clipboard { direction, kind });
                }
            };
            clip.spawn(
                outbox.clone(),
                move |k| emit(&weak, ClipboardDirection::Sent, k),
                move |k| emit(&weak2, ClipboardDirection::Received, k),
            );
        }
        Self {
            files: Files::new(outbox.clone(), file_events),
            me,
            opts: opts.clone(),
            platform: platform.clone(),
            outbox,
            channel,
            permissions,
            host,
            mode: DecodeMode::Webcodecs,
            decoder: None,
            want_key: true,
            encoder: String::new(),
            path: PathKind::Relay,
            next_file: 1,
            fetches: HashMap::new(),
            clip,
            clip_wanted: opts.clipboard_sync,
            frames: 0,
            bytes_at: 0,
            last_stats: Instant::now(),
            dialing: false,
            candidates: Vec::new(),
            redial: Redial::default(),
            audio_seq: 0,
        }
    }

    async fn run(
        mut self,
        events: &mut ChannelEvents,
        cmd_rx: &mut mpsc::UnboundedReceiver<ViewerCmd>,
    ) -> Closed {
        self.outbox
            .send(Msg::SetQuality {
                quality: self.opts.quality.into(),
                max_fps: self.opts.max_fps.min(255) as u8,
            })
            .await;
        if self.me.shared.lock().state.audio_on {
            self.outbox.send(Msg::SetAudio { enabled: true }).await;
        }
        if self.opts.decode_mode == DecodeMode::Native {
            self.set_mode(DecodeMode::Native).await;
        }
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        let (dial_tx, mut dial_rx) = mpsc::unbounded_channel::<bool>();
        let result = loop {
            tokio::select! {
                ev = events.recv() => match ev {
                    None => break closed(CloseCode::PeerLeft, "the connection closed"),
                    Some(ChannelEvent::Closed(cause)) => break match cause {
                        CloseCause::Local => closed(CloseCode::ClosedByMe, "disconnected"),
                        CloseCause::PeerLeft => closed(CloseCode::PeerLeft, "the computer left"),
                        CloseCause::Network(e) => closed(CloseCode::Network, e),
                        CloseCause::Timeout => closed(CloseCode::Timeout, "the connection timed out"),
                    },
                    Some(ChannelEvent::Path { recv, fallback, .. }) => {
                        self.path = recv;
                        if fallback {
                            self.files.on_path_failure();
                            self.outbox.send(Msg::RequestKeyframe).await;
                            if self.redial.next.is_none() && !self.dialing && !self.candidates.is_empty() {
                                self.redial.schedule();
                            }
                        }
                    }
                    Some(ChannelEvent::Msg(m)) => {
                        if let Some(end) = self.on_msg(m, &dial_tx).await {
                            self.channel.close(None).await;
                            break end;
                        }
                    }
                },
                c = cmd_rx.recv() => match c {
                    None => {
                        self.leave(events).await;
                        break closed(CloseCode::ClosedByMe, "disconnected");
                    }
                    Some(c) => {
                        if let Some(end) = self.on_cmd(c).await {
                            if end.code == CloseCode::ClosedByMe {
                                self.leave(events).await;
                            }
                            break end;
                        }
                    }
                },
                Some(ok) = dial_rx.recv() => {
                    self.dialing = false;
                    if ok {
                        self.redial.up_since = Some(Instant::now());
                        self.redial.next = None;
                    } else {
                        self.redial.schedule();
                    }
                }
                _ = tick.tick() => {
                    self.stats();
                    if self.redial.due() && !self.dialing && self.path == PathKind::Relay {
                        self.redial.next = None;
                        self.start_dial(&dial_tx);
                    }
                }
            }
        };
        self.clip.stop();
        self.files.cancel_all();
        result
    }

    fn stats(&mut self) {
        let secs = self.last_stats.elapsed().as_secs_f32().max(0.001);
        self.last_stats = Instant::now();
        let bytes = self
            .channel
            .stats
            .bytes_in
            .load(std::sync::atomic::Ordering::Relaxed);
        let kbps = ((bytes - self.bytes_at) as f32 * 8.0 / 1000.0 / secs) as u32;
        self.bytes_at = bytes;
        let fps = self.frames as f32 / secs;
        self.frames = 0;
        // 0 = not measured yet; real samples are at least 0.01 ms.
        let rtt_ms = self
            .channel
            .stats
            .rtt()
            .map(|d| ((d.as_secs_f32() * 100_000.0).round() / 100.0).max(0.01))
            .unwrap_or(0.0);
        self.me.emit(SessionEvent::Stats {
            fps: (fps * 10.0).round() / 10.0,
            kbps,
            rtt_ms,
            path: self.path,
            encoder: self.encoder.clone(),
        });
    }

    async fn set_mode(&mut self, mode: DecodeMode) {
        self.decoder = None;
        self.mode = mode;
        if mode == DecodeMode::Native {
            match Decoder::spawn(&self.me, &self.platform, self.outbox.clone()) {
                Ok(d) => self.decoder = Some(d),
                Err(e) => {
                    self.mode = DecodeMode::Webcodecs;
                    self.me.emit(SessionEvent::Error {
                        message: format!("native decoding unavailable: {e}"),
                    });
                }
            }
        }
        self.want_key = true;
        self.outbox.send(Msg::RequestKeyframe).await;
    }

    async fn on_video(&mut self, seq: u32, key: bool, ts_us: u64, data: Vec<u8>) {
        crate::trace::mark(seq, crate::trace::Stage::Received, Instant::now());
        if self.me.record_frame(seq, key, ts_us, &data) {
            self.outbox.send(Msg::RequestKeyframe).await;
        }
        if self.want_key && !key {
            self.outbox.send(Msg::VideoAck { seq }).await;
            return;
        }
        let Some(sink) = self.me.video_sink() else {
            self.want_key = true;
            self.outbox.send(Msg::VideoAck { seq }).await;
            return;
        };
        self.want_key = false;
        self.frames += 1;
        if let Some(dec) = &self.decoder {
            match dec.tx.try_send((seq, key, ts_us, data)) {
                Ok(()) => return,
                Err(_) => {
                    self.want_key = true;
                    self.outbox.send(Msg::RequestKeyframe).await;
                }
            }
        } else {
            sink(video::webcodecs_packet(seq, key, ts_us, &data));
        }
        self.outbox.send(Msg::VideoAck { seq }).await;
    }

    fn emit_host(&self) {
        let mut h = self.host.clone();
        h.permissions = self.permissions;
        self.me.emit(SessionEvent::Host(h));
    }

    fn start_dial(&mut self, dial_tx: &mpsc::UnboundedSender<bool>) {
        if self.candidates.is_empty() {
            return;
        }
        self.dialing = true;
        tokio::spawn(dial_direct(
            self.channel.clone(),
            self.candidates.clone(),
            dial_tx.clone(),
        ));
    }

    async fn on_msg(&mut self, m: Msg, dial_tx: &mpsc::UnboundedSender<bool>) -> Option<Closed> {
        match m {
            Msg::VideoFrame {
                seq,
                key,
                ts_us,
                data,
            } => self.on_video(seq, key, ts_us, data).await,
            Msg::HostInfo {
                hostname,
                displays,
                active_display,
                ..
            } => {
                self.host.hostname = display_name(&hostname);
                self.host.displays = displays;
                self.host.active_display = active_display;
                self.emit_host();
            }
            Msg::VideoConfig {
                display,
                width,
                height,
                ..
            } => {
                self.host.active_display = display;
                self.me.emit(SessionEvent::VideoConfig(VideoConfig {
                    display,
                    width,
                    height,
                    codec: Codec::H264,
                }));
            }
            Msg::EncoderInfo { name } => self.encoder = name,
            Msg::Features { list } => {
                self.host.features = list
                    .into_iter()
                    .take(64)
                    .map(|f| f.chars().take(64).collect())
                    .collect();
                self.emit_host();
                self.outbox
                    .send(Msg::Features {
                        list: vec![feature::SECOND_FACTOR.to_string()],
                    })
                    .await;
            }
            Msg::WakeInfo { macs } => {
                let macs = crate::wake::usable_macs(macs)
                    .into_iter()
                    .map(crate::wake::format_mac)
                    .collect();
                self.me.emit(SessionEvent::WakeInfo { macs });
            }
            Msg::ActionResult { action, error } => {
                if action == "restart" {
                    self.me.shared.lock().restart_confirmed = error.is_none().then(Instant::now);
                }
                self.me.emit(SessionEvent::Action { action, error });
            }
            Msg::AudioConfig {
                sample_rate,
                channels,
            } => {
                let ev = SessionEvent::AudioConfig {
                    sample_rate,
                    channels,
                    codec: AudioCodec::Opus,
                };
                self.me.shared.lock().state.audio_config = Some(ev.clone());
                self.me.emit(ev);
            }
            Msg::AudioFrame { ts_us, opus } => {
                if let Some(sink) = self.me.video_sink() {
                    sink(video::audio_packet(self.audio_seq, ts_us, &opus));
                    self.audio_seq = self.audio_seq.wrapping_add(1);
                }
            }
            Msg::CursorPos { x, y, visible } => {
                self.me.emit(SessionEvent::CursorPos { x, y, visible })
            }
            Msg::CursorShape {
                id,
                width,
                height,
                hot_x,
                hot_y,
                rgba,
            } => {
                if let Some(png) = rgba_png_data_url(width, height, &rgba) {
                    self.me.emit(SessionEvent::CursorShape {
                        id,
                        width,
                        height,
                        hot_x,
                        hot_y,
                        png,
                    });
                }
            }
            Msg::CursorRef { id } => self.me.emit(SessionEvent::CursorRef { id }),
            Msg::PermissionsChanged(p) => {
                let old = self.permissions;
                self.permissions = p;
                self.host.permissions = p;
                self.clip.set_enabled(self.clip_wanted && p.clipboard);
                if old.files && !p.files {
                    self.files.cancel_all();
                }
                self.me.emit(SessionEvent::Permissions { permissions: p });
            }
            Msg::Clipboard(data) => self.clip.push_remote(data),
            Msg::Chat { text } => self.me.emit(SessionEvent::Chat {
                from: ChatFrom::Peer,
                text,
                ts: now_ms(),
            }),
            Msg::DirListing {
                req,
                path,
                entries,
                error,
            } => self.me.emit(SessionEvent::DirListing {
                req,
                path,
                entries: entries.into_iter().map(Into::into).collect(),
                error,
            }),
            Msg::FileOffer { id, name, size, .. } => match self.fetches.remove(&id) {
                Some(dir) => self.files.receive(id, name, size, dir),
                None => {
                    self.outbox
                        .send(Msg::FileReject {
                            id,
                            reason: "not requested".into(),
                        })
                        .await;
                }
            },
            Msg::FileReject { id, reason } if self.fetches.contains_key(&id) => {
                self.fetches.remove(&id);
                self.me.emit(SessionEvent::File {
                    transfer: FileTransfer {
                        id,
                        name: String::new(),
                        size: 0,
                        transferred: 0,
                        direction: TransferDirection::Download,
                        status: TransferStatus::Failed,
                        path: None,
                        error: Some(reason),
                    },
                });
            }
            Msg::Candidates { addrs } => {
                if self.opts.direct {
                    self.candidates =
                        crate::direct::parse_candidates(&addrs, self.opts.allow_loopback);
                    if !self.dialing {
                        self.start_dial(dial_tx);
                    }
                }
            }
            Msg::Bye { reason } => return Some(bye_code(&reason)),
            Msg::AuthOk { .. } | Msg::AwaitingApproval => {}
            m => {
                if !self.files.on_msg(&m) {
                    tracing::debug!("ignoring {:?}", std::mem::discriminant(&m));
                }
            }
        }
        None
    }

    async fn on_cmd(&mut self, c: ViewerCmd) -> Option<Closed> {
        match c {
            ViewerCmd::Input(events) => self.input(events).await,
            ViewerCmd::Attached => {
                self.want_key = true;
                self.outbox.send(Msg::RequestKeyframe).await;
                if !self.host.displays.is_empty() {
                    self.emit_host();
                }
                let audio = self.me.shared.lock().state.audio_config.clone();
                if let Some(ev) = audio {
                    self.me.emit(ev);
                }
            }
            ViewerCmd::KillDirect => self.channel.kill_direct(),
            ViewerCmd::Clipboard(data, sent) => {
                let ok = self.permissions.clipboard && clipsync::fits(&data);
                let kind = clipsync::kind(&data);
                let ok = ok && self.outbox.send(Msg::Clipboard(data)).await;
                if ok {
                    let direction = ClipboardDirection::Sent;
                    self.me.emit(SessionEvent::Clipboard { direction, kind });
                }
                let _ = sent.send(ok);
            }
            ViewerCmd::RetryWithPassword(_) | ViewerCmd::AcceptHostKey => {}
            ViewerCmd::Command(cmd) => return self.command(cmd).await,
        }
        None
    }

    async fn input(&mut self, events: Vec<InputEvent>) {
        let mut pending_move: Option<(f32, f32)> = None;
        let mut msgs = Vec::with_capacity(events.len());
        for e in events {
            if let InputEvent::Move { x, y } = e {
                pending_move = Some((x, y));
                continue;
            }
            if let Some((x, y)) = pending_move.take() {
                msgs.push(Msg::MouseMove { x, y });
            }
            msgs.push(match e {
                InputEvent::Move { .. } => unreachable!("handled above"),
                InputEvent::Button { button, down } => Msg::MouseButton {
                    button: button.into(),
                    down,
                },
                InputEvent::Wheel { dx, dy } => Msg::Wheel { dx, dy },
                InputEvent::Key { code, down } => Msg::Key { code, down },
                InputEvent::Text { text } => Msg::Text { text },
                InputEvent::ReleaseAll => Msg::ReleaseAll,
                InputEvent::SecureAttention => Msg::SecureAttention,
            });
        }
        if let Some((x, y)) = pending_move {
            msgs.push(Msg::MouseMove { x, y });
        }
        for m in msgs {
            if !self.permissions.control && !matches!(m, Msg::ReleaseAll) {
                continue;
            }
            self.outbox.send(m).await;
        }
    }

    /// Ends the session from this side; locks the host first when asked to (and waits briefly for it).
    async fn leave(&mut self, events: &mut ChannelEvents) {
        let lock = self.me.shared.lock().state.lock_on_end
            && self.permissions.control
            && self.host.features.iter().any(|f| f == feature::LOCK);
        if lock {
            self.outbox.send(Msg::LockScreen).await;
            let locked = async {
                while let Some(ev) = events.recv().await {
                    match ev {
                        ChannelEvent::Msg(Msg::ActionResult { action, .. }) if action == "lock" => {
                            return;
                        }
                        ChannelEvent::Closed(_) => return,
                        _ => {}
                    }
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(2), locked).await;
        }
        self.channel.close(Some("closed-by-viewer".into())).await;
    }

    async fn power(&mut self, msg: Msg, feature: &str, action: &str) {
        if self.host.features.iter().any(|f| f == feature) {
            self.outbox.send(msg).await;
        } else {
            self.me.emit(SessionEvent::Action {
                action: action.into(),
                error: Some("the other computer's RemoteControl is too old for this".into()),
            });
        }
    }

    fn file_id(&mut self) -> u32 {
        let id = self.next_file;
        self.next_file = self.next_file.wrapping_add(1).max(1);
        id
    }

    async fn command(&mut self, cmd: SessionCommand) -> Option<Closed> {
        match cmd {
            SessionCommand::SelectDisplay { id } => {
                self.outbox.send(Msg::SelectDisplay { id }).await;
            }
            SessionCommand::Quality { quality, max_fps } => {
                self.me.shared.lock().state.quality = Some((quality, max_fps));
                self.outbox
                    .send(Msg::SetQuality {
                        quality: quality.into(),
                        max_fps: max_fps.min(255) as u8,
                    })
                    .await;
            }
            SessionCommand::Keyframe => {
                self.outbox.send(Msg::RequestKeyframe).await;
            }
            SessionCommand::DecodeMode { mode } => {
                self.me.shared.lock().state.decode_mode = Some(mode);
                self.set_mode(mode).await;
            }
            SessionCommand::Audio { enabled } => {
                self.me.shared.lock().state.audio_on = enabled;
                self.outbox.send(Msg::SetAudio { enabled }).await;
            }
            SessionCommand::ClipboardSync { enabled } => {
                self.me.shared.lock().state.clipboard_sync = Some(enabled);
                self.clip_wanted = enabled;
                self.clip.set_enabled(enabled && self.permissions.clipboard);
            }
            SessionCommand::Chat { text } => {
                self.outbox.send(Msg::Chat { text: text.clone() }).await;
                self.me.emit(SessionEvent::Chat {
                    from: ChatFrom::Me,
                    text,
                    ts: now_ms(),
                });
            }
            SessionCommand::ListDir { req, path } => {
                self.outbox.send(Msg::ListDir { req, path }).await;
            }
            SessionCommand::FetchFile { path, save_dir } => {
                let id = self.file_id();
                let dir = save_dir
                    .map(PathBuf::from)
                    .or_else(|| self.opts.downloads_dir.clone())
                    .unwrap_or_else(files::downloads_dir);
                self.fetches.insert(id, dir);
                let name = path.rsplit(['/', '\\']).next().unwrap_or("").to_string();
                self.me.emit(SessionEvent::File {
                    transfer: FileTransfer {
                        id,
                        name,
                        size: 0,
                        transferred: 0,
                        direction: TransferDirection::Download,
                        status: TransferStatus::Waiting,
                        path: None,
                        error: None,
                    },
                });
                self.outbox.send(Msg::FetchFile { id, path }).await;
            }
            SessionCommand::SendFiles { paths, dest_dir } => {
                for p in paths {
                    let id = self.file_id();
                    let dest = dest_dir
                        .clone()
                        .map(FileDest::Dir)
                        .unwrap_or(FileDest::Downloads);
                    self.files.send_file(id, PathBuf::from(p), dest, false);
                }
            }
            SessionCommand::CancelFile { id } => {
                if !self.files.cancel(id) && self.fetches.remove(&id).is_some() {
                    self.outbox
                        .send(Msg::FileCancel {
                            id,
                            reason: "cancelled".into(),
                        })
                        .await;
                }
            }
            SessionCommand::Restart => self.power(Msg::Restart, feature::RESTART, "restart").await,
            SessionCommand::LockScreen => self.power(Msg::LockScreen, feature::LOCK, "lock").await,
            SessionCommand::SecondFactor { .. } => {}
            SessionCommand::LockOnDisconnect { enabled } => {
                self.me.shared.lock().state.lock_on_end = enabled;
            }
            SessionCommand::Record { enabled, dir } => {
                if self.me.set_recording(enabled, dir) {
                    self.outbox.send(Msg::RequestKeyframe).await;
                }
            }
            SessionCommand::Disconnect => {
                return Some(closed(CloseCode::ClosedByMe, "disconnected"));
            }
        }
        None
    }
}

async fn dial_direct(
    channel: ChannelHandle,
    mut cands: Vec<std::net::SocketAddr>,
    done: mpsc::UnboundedSender<bool>,
) {
    let mut ok = false;
    while !cands.is_empty() && !channel.is_closed() {
        let Some((stream, addr)) = crate::direct::dial(&cands, channel.direct_tag).await else {
            break;
        };
        let kind = crate::direct::classify(addr.ip());
        tracing::debug!(%addr, ?kind, "direct link connected, probing");
        if channel.add_direct(stream, kind).await.unwrap_or(false) {
            tracing::info!(%addr, ?kind, "direct link established");
            ok = true;
            break;
        }
        cands.retain(|a| *a != addr);
    }
    let _ = done.send(ok);
}

fn rgba_png_data_url(width: u16, height: u16, rgba: &[u8]) -> Option<String> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return None;
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width as u32, height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().ok()?;
        w.write_image_data(rgba).ok()?;
    }
    Some(format!("data:image/png;base64,{}", B64.encode(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_png() {
        let url = rgba_png_data_url(2, 2, &[255u8; 16]).unwrap();
        assert!(url.starts_with("data:image/png;base64,"));
        assert!(rgba_png_data_url(2, 2, &[0u8; 3]).is_none());
    }

    #[test]
    fn close_code_mapping() {
        assert_eq!(relay_close(Some(4004), "").code, CloseCode::Offline);
        assert_eq!(relay_close(Some(4010), "").code, CloseCode::PeerLeft);
        assert_eq!(relay_code("rate_limited").code, CloseCode::Network);
        assert_eq!(
            handshake_error(&HandshakeError::LockedOut { secs: 300 }).code,
            CloseCode::LockedOut
        );
        assert_eq!(
            handshake_error(&HandshakeError::PasswordRequired).code,
            CloseCode::PasswordRequired
        );
        assert_eq!(bye_code("denied").code, CloseCode::Denied);
        assert_eq!(bye_code("closed-by-host").code, CloseCode::ClosedByHost);
        assert!(retryable(CloseCode::PeerLeft) && !retryable(CloseCode::WrongPassword));
    }
}
