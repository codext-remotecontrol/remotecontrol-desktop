//! Host service: keeps this computer reachable on the relay, authenticates viewers (passwords, approval,
//! lockout) and runs one [`crate::host_session`] per connected viewer.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use rand::Rng;
use rc_proto::cipher::Role;
use rc_proto::handshake::{HandshakeError, HostAuth, HostAuthOutcome, PeerInfo};
use rc_proto::msg::{Msg, Permissions, feature};
use rc_proto::relay::{ClientMsg, ServerMsg};
use rc_proto::{AuthMode as ProtoAuthMode, HostHandshake, HostPending};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use crate::api::{
    AcceptMode, AuthMode, ChatFrom, HostEvent, HostSession, IncomingRequest, Os, RelayState,
    RelayStatus, now_ms,
};
use crate::channel::{self, ChannelEvent, ChannelEvents, ChannelHandle};
use crate::direct::DirectListener;
use crate::host_session::{self, SessionCmd};
use crate::identity::{Identity, KnownViewers, TrustedViewers, UsedCodes, display_name};
use crate::link::Link;
use crate::platform::Platform;
use crate::relay::{self, RelayIn};
use crate::totp;

const HANDSHAKE_STEP: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(25);
const PONG_DEADLINE: Duration = Duration::from_secs(60);
const LOCKOUT_FAILURES: usize = 5;
const LOCKOUT_WINDOW: Duration = Duration::from_secs(10 * 60);
const LOCKOUT_FOR: Duration = Duration::from_secs(5 * 60);
/// How long a viewer has to enter the authenticator code.
const CODE_TIMEOUT: Duration = Duration::from_secs(120);
/// A viewer that can enter a code says so this soon after it is asked; 2.0 viewers stay silent.
const CODE_CAPABLE_WAIT: Duration = Duration::from_secs(5);
/// How long "trust this device" skips the code.
const TRUST_FOR: Duration = Duration::from_secs(30 * 24 * 3600);

/// Direct (LAN / Tailscale) connections of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectConfig {
    pub enabled: bool,
    /// Listening port; falls back to a random one when taken. 0 = random.
    pub port: u16,
    /// Offer the addresses of this computer's network interfaces.
    pub gather_interfaces: bool,
    /// Additional addresses to offer (tests use 127.0.0.1).
    pub extra_addrs: Vec<IpAddr>,
    /// Wait this long after a session starts before offering the candidates.
    pub offer_delay: Duration,
}

impl Default for DirectConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: rc_proto::wire::DIRECT_PORT,
            gather_interfaces: true,
            extra_addrs: Vec::new(),
            offer_delay: Duration::ZERO,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct HostConfig {
    pub relay_url: String,
    pub device_name: String,
    pub accept_mode: AcceptMode,
    /// Whether the one-time password slot is enabled.
    pub one_time_password: bool,
    pub permanent_password: Option<String>,
    pub default_permissions: Permissions,
    pub direct: DirectConfig,
    /// Where received files go; `None` = the user's Downloads folder.
    pub downloads_dir: Option<PathBuf>,
    pub approval_timeout: Duration,
    pub app_version: String,
    /// Lock the screen when the last session ends.
    pub lock_on_session_end: bool,
    /// The app starts with the user's login session, so viewers can reconnect after a restart.
    pub autostart: bool,
    /// TOTP secret: sessions with the permanent password also need a code from an authenticator app.
    pub second_factor: Option<Vec<u8>>,
    /// The permanent password works only from viewer devices the user approved before; other devices are asked
    /// for like a request without a password.
    pub approved_only: bool,
    /// Hosting the login screen: nobody is there to approve anything.
    pub login_screen: bool,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            relay_url: rc_proto::DEFAULT_RELAY.into(),
            device_name: "Computer".into(),
            accept_mode: AcceptMode::Ask,
            one_time_password: true,
            permanent_password: None,
            default_permissions: Permissions::default(),
            direct: DirectConfig::default(),
            downloads_dir: None,
            approval_timeout: Duration::from_secs(60),
            app_version: env!("CARGO_PKG_VERSION").into(),
            lock_on_session_end: false,
            autostart: false,
            second_factor: None,
            approved_only: false,
            login_screen: false,
        }
    }
}

impl std::fmt::Debug for HostConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostConfig")
            .field("relay_url", &self.relay_url)
            .field("device_name", &self.device_name)
            .field("accept_mode", &self.accept_mode)
            .field("one_time_password", &self.one_time_password)
            .field(
                "permanent_password",
                &self.permanent_password.as_ref().map(|_| "<redacted>"),
            )
            .field("default_permissions", &self.default_permissions)
            .field("direct", &self.direct)
            .field("downloads_dir", &self.downloads_dir)
            .field("approval_timeout", &self.approval_timeout)
            .field("app_version", &self.app_version)
            .field("lock_on_session_end", &self.lock_on_session_end)
            .field("autostart", &self.autostart)
            .field("approved_only", &self.approved_only)
            .field("login_screen", &self.login_screen)
            .field(
                "second_factor",
                &self.second_factor.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// Snapshot of the host side for the app's `AppState`.
#[derive(Clone, Debug, PartialEq)]
pub struct HostState {
    pub device_id: String,
    pub relay: RelayStatus,
    pub one_time_password: Option<String>,
    pub permanent_password_set: bool,
    pub sessions: Vec<HostSession>,
    pub pending: Vec<IncomingRequest>,
    /// Sessions with the permanent password also need an authenticator code.
    pub second_factor: bool,
    /// Viewer devices that skip the code for now ("trust this device").
    pub trusted_devices: usize,
}

pub type HostEventFn = Arc<dyn Fn(HostEvent) + Send + Sync>;

enum Decision {
    Accept(Permissions),
    Deny,
}

struct Pending {
    request: IncomingRequest,
    respond: Option<oneshot::Sender<Decision>>,
    viewer_key: [u8; 32],
}

/// Open approval requests at most (more are refused as busy).
const MAX_PENDING: usize = 3;
/// After a decline or an unanswered request, the same viewer key may not ask again for this long.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(60);

pub(crate) struct SessionEntry {
    pub info: HostSession,
    pub cmd: mpsc::UnboundedSender<SessionCmd>,
}

/// Wrong-password limit. Attempts are reserved before any handshake work, so parallel attempts can't exceed it.
#[derive(Default)]
struct Lockout {
    failures: VecDeque<Instant>,
    until: Option<Instant>,
    in_flight: usize,
}

/// Seconds a viewer is told to wait when the limit is reached by attempts still in progress.
const BUSY_RETRY_SECS: u32 = 10;

impl Lockout {
    fn remaining(&mut self) -> Option<Duration> {
        match self.until {
            Some(t) if t > Instant::now() => Some(t - Instant::now()),
            Some(_) => {
                self.until = None;
                None
            }
            None => None,
        }
    }

    fn prune(&mut self, now: Instant) {
        while self
            .failures
            .front()
            .is_some_and(|t| now.duration_since(*t) > LOCKOUT_WINDOW)
        {
            self.failures.pop_front();
        }
    }

    /// Reserves one password attempt, or returns the seconds to wait.
    fn reserve(&mut self) -> Result<(), u32> {
        if let Some(left) = self.remaining() {
            return Err(left.as_secs().max(1) as u32);
        }
        self.prune(Instant::now());
        if self.failures.len() + self.in_flight >= LOCKOUT_FAILURES {
            return Err(BUSY_RETRY_SECS);
        }
        self.in_flight += 1;
        Ok(())
    }

    fn release(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// Ends a reserved attempt with a wrong password.
    fn fail(&mut self) -> HandshakeError {
        self.release();
        let now = Instant::now();
        self.failures.push_back(now);
        self.prune(now);
        if self.failures.len() >= LOCKOUT_FAILURES {
            self.failures.clear();
            self.until = Some(now + LOCKOUT_FOR);
            tracing::warn!(
                "too many wrong passwords, refusing passwords for {} s",
                LOCKOUT_FOR.as_secs()
            );
            return HandshakeError::LockedOut {
                secs: LOCKOUT_FOR.as_secs() as u32,
            };
        }
        HandshakeError::WrongPassword
    }
}

/// A reserved password attempt; released when dropped unless it was counted as a failure.
struct Attempt {
    inner: Arc<HostInner>,
    open: bool,
}

impl Attempt {
    fn fail(mut self) -> HandshakeError {
        self.open = false;
        self.inner.lockout.lock().fail()
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if self.open {
            self.inner.lockout.lock().release();
        }
    }
}

pub(crate) struct HostInner {
    pub identity: Identity,
    pub platform: Platform,
    pub cfg: Mutex<HostConfig>,
    pub on_event: HostEventFn,
    relay: Mutex<RelayStatus>,
    otp: Mutex<Option<String>>,
    pub sessions: Mutex<HashMap<String, SessionEntry>>,
    pending: Mutex<HashMap<String, Pending>>,
    /// Viewer keys whose last request was declined or timed out, and when.
    declined: Mutex<HashMap<[u8; 32], Instant>>,
    known_viewers: KnownViewers,
    trusted_viewers: TrustedViewers,
    /// A code works once.
    used_codes: UsedCodes,
    lockout: Mutex<Lockout>,
    /// Held by the sessions; gone (all sockets closed) when none is left.
    listener: Mutex<std::sync::Weak<DirectListener>>,
    reconnect: Notify,
    /// Another process hosts for now.
    paused: watch::Sender<bool>,
    cancel: CancellationToken,
}

impl HostInner {
    pub fn is_paused(&self) -> bool {
        *self.paused.borrow()
    }

    pub fn emit(&self, e: HostEvent) {
        (self.on_event)(e);
    }

    fn set_relay(&self, status: RelayState, error: Option<String>) {
        let changed = {
            let mut r = self.relay.lock();
            let changed = r.status != status || r.error != error;
            r.status = status;
            r.error = error;
            changed
        };
        if changed {
            self.emit(HostEvent::StateChanged);
        }
    }

    /// Registers an approval request, unless this viewer already has one open, was turned down a moment ago, or
    /// too many are open.
    fn add_request(&self, request_id: &str, p: Pending) -> Result<(), HandshakeError> {
        {
            let mut declined = self.declined.lock();
            declined.retain(|_, at| at.elapsed() < ASK_AGAIN_AFTER);
            if declined.contains_key(&p.viewer_key) {
                return Err(HandshakeError::Denied);
            }
        }
        {
            let mut pending = self.pending.lock();
            if pending.len() >= MAX_PENDING
                || pending.values().any(|o| o.viewer_key == p.viewer_key)
            {
                return Err(HandshakeError::Busy);
            }
            pending.insert(request_id.to_string(), p);
        }
        self.emit(HostEvent::IncomingRequest {
            request_id: request_id.to_string(),
        });
        self.emit(HostEvent::StateChanged);
        Ok(())
    }

    /// The shared direct listener, created on first use.
    pub fn direct_listener(&self) -> Option<Arc<DirectListener>> {
        let cfg = self.cfg.lock().direct.clone();
        if !cfg.enabled {
            return None;
        }
        let mut l = self.listener.lock();
        if let Some(listener) = l.upgrade() {
            return Some(listener);
        }
        let listener = Arc::new(DirectListener::new(cfg.port));
        *l = Arc::downgrade(&listener);
        Some(listener)
    }

    fn close_listener(&self) {
        let old = std::mem::take(&mut *self.listener.lock());
        if let Some(l) = old.upgrade() {
            l.close();
        }
    }

    pub fn update_session(&self, info: &HostSession) {
        if let Some(e) = self.sessions.lock().get_mut(&info.session_id) {
            e.info = info.clone();
        }
        self.emit(HostEvent::SessionChanged(info.clone()));
        self.emit(HostEvent::StateChanged);
    }
}

/// This computer as a host. Cheap to clone. Must be created inside a tokio runtime.
#[derive(Clone)]
pub struct HostService {
    inner: Arc<HostInner>,
}

impl HostService {
    /// Starts serving: connects to the relay and keeps the connection alive until [`HostService::shutdown`].
    pub fn start(
        identity: Identity,
        platform: Platform,
        cfg: HostConfig,
        on_event: HostEventFn,
    ) -> Self {
        let custom = cfg.relay_url.trim_end_matches('/') != rc_proto::DEFAULT_RELAY;
        let otp = cfg
            .one_time_password
            .then(rc_proto::id::generate_one_time_password);
        let known_viewers = identity
            .data_dir()
            .map(KnownViewers::load)
            .unwrap_or_default();
        let trusted_viewers = identity
            .data_dir()
            .map(TrustedViewers::load)
            .unwrap_or_default();
        let used_codes = identity.data_dir().map(UsedCodes::load).unwrap_or_default();
        let inner = Arc::new(HostInner {
            identity,
            platform,
            relay: Mutex::new(RelayStatus {
                url: cfg.relay_url.clone(),
                custom,
                status: RelayState::Connecting,
                error: None,
            }),
            cfg: Mutex::new(cfg),
            on_event,
            otp: Mutex::new(otp),
            sessions: Mutex::default(),
            pending: Mutex::default(),
            declined: Mutex::default(),
            known_viewers,
            trusted_viewers,
            used_codes,
            lockout: Mutex::default(),
            listener: Mutex::default(),
            reconnect: Notify::new(),
            paused: watch::Sender::new(false),
            cancel: CancellationToken::new(),
        });
        tokio::spawn(control_loop(inner.clone()));
        warm_up_encoder(&inner.platform);
        Self { inner }
    }

    pub fn device_id(&self) -> String {
        self.inner.identity.id()
    }

    pub fn identity(&self) -> &Identity {
        &self.inner.identity
    }

    pub fn relay_status(&self) -> RelayStatus {
        self.inner.relay.lock().clone()
    }

    pub fn state(&self) -> HostState {
        let cfg = self.inner.cfg.lock().clone();
        HostState {
            device_id: self.device_id(),
            relay: self.relay_status(),
            one_time_password: self.one_time_password(),
            permanent_password_set: cfg
                .permanent_password
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty()),
            sessions: self.sessions(),
            pending: self.pending_requests(),
            second_factor: cfg.second_factor.is_some(),
            trusted_devices: self.inner.trusted_viewers.count(now_ms()),
        }
    }

    /// Viewer devices the user approved (the incoming prompt marks them as known).
    pub fn approved_devices(&self) -> Vec<crate::identity::ApprovedDevice> {
        self.inner.known_viewers.list()
    }

    /// Removes an approved device; it is asked for again next time. False when there is none with this fingerprint.
    pub fn forget_approved_device(&self, fingerprint: &str) -> bool {
        let found = self.inner.known_viewers.forget(fingerprint);
        if found {
            self.inner.emit(HostEvent::StateChanged);
        }
        found
    }

    /// Makes every trusted device enter the authenticator code again.
    pub fn forget_trusted_devices(&self) {
        self.inner.trusted_viewers.clear();
        self.inner.emit(HostEvent::StateChanged);
    }

    pub fn config(&self) -> HostConfig {
        self.inner.cfg.lock().clone()
    }

    /// Applies new settings. Relay or name changes reconnect the control socket; turning direct connections off
    /// closes the listener (running sessions keep their current path).
    pub fn set_config(&self, cfg: HostConfig) {
        let (reconnect, otp_toggle, direct_change, new_secret) = {
            let mut cur = self.inner.cfg.lock();
            let reconnect = cur.relay_url != cfg.relay_url || cur.device_name != cfg.device_name;
            let otp_toggle = cur.one_time_password != cfg.one_time_password;
            let direct_change = cur.direct != cfg.direct;
            let new_secret = cur.second_factor != cfg.second_factor;
            *cur = cfg.clone();
            (reconnect, otp_toggle, direct_change, new_secret)
        };
        if new_secret {
            self.inner.trusted_viewers.clear();
        }
        if direct_change {
            self.inner.close_listener();
        }
        if otp_toggle {
            *self.inner.otp.lock() = cfg
                .one_time_password
                .then(rc_proto::id::generate_one_time_password);
        }
        if reconnect {
            {
                let mut r = self.inner.relay.lock();
                r.url = cfg.relay_url.clone();
                r.custom = cfg.relay_url.trim_end_matches('/') != rc_proto::DEFAULT_RELAY;
            }
            self.inner.reconnect.notify_one();
        }
        self.inner.emit(HostEvent::StateChanged);
    }

    /// Reconnects the relay control socket now (e.g. after the network changed).
    pub fn reconnect(&self) {
        self.inner.reconnect.notify_one();
    }

    pub fn one_time_password(&self) -> Option<String> {
        self.inner.otp.lock().clone()
    }

    pub fn refresh_one_time_password(&self) -> String {
        let p = rc_proto::id::generate_one_time_password();
        *self.inner.otp.lock() = Some(p.clone());
        self.inner.cfg.lock().one_time_password = true;
        self.inner.emit(HostEvent::StateChanged);
        p
    }

    pub fn set_permanent_password(&self, password: Option<String>) {
        self.inner.cfg.lock().permanent_password = password.filter(|p| !p.trim().is_empty());
        self.inner.emit(HostEvent::StateChanged);
    }

    pub fn sessions(&self) -> Vec<HostSession> {
        let mut v: Vec<HostSession> = self
            .inner
            .sessions
            .lock()
            .values()
            .map(|e| e.info.clone())
            .collect();
        v.sort_by_key(|s| s.started_at);
        v
    }

    pub fn pending_requests(&self) -> Vec<IncomingRequest> {
        self.inner
            .pending
            .lock()
            .values()
            .map(|p| p.request.clone())
            .collect()
    }

    /// `incoming_get`.
    pub fn incoming(&self, request_id: &str) -> Option<IncomingRequest> {
        self.inner
            .pending
            .lock()
            .get(request_id)
            .map(|p| p.request.clone())
    }

    /// `incoming_respond`. Returns false when the request is gone (answered, timed out or cancelled).
    pub fn respond(
        &self,
        request_id: &str,
        accept: bool,
        permissions: Option<Permissions>,
    ) -> bool {
        let tx = self
            .inner
            .pending
            .lock()
            .get_mut(request_id)
            .and_then(|p| p.respond.take());
        let Some(tx) = tx else { return false };
        let default = self.inner.cfg.lock().default_permissions;
        let d = if accept {
            Decision::Accept(permissions.unwrap_or(default))
        } else {
            Decision::Deny
        };
        tx.send(d).is_ok()
    }

    fn session_cmd(&self, session_id: &str, cmd: SessionCmd) -> bool {
        self.inner
            .sessions
            .lock()
            .get(session_id)
            .is_some_and(|e| e.cmd.send(cmd).is_ok())
    }

    /// `host_session_update`: changes what the viewer may do, effective immediately.
    pub fn set_permissions(&self, session_id: &str, permissions: Permissions) -> bool {
        self.session_cmd(session_id, SessionCmd::Permissions(permissions))
    }

    /// `host_session_disconnect`.
    pub fn disconnect(&self, session_id: &str) -> bool {
        self.session_cmd(session_id, SessionCmd::Disconnect)
    }

    /// `host_chat`.
    pub fn chat(&self, session_id: &str, text: &str) -> bool {
        self.session_cmd(session_id, SessionCmd::Chat(text.to_string()))
    }

    /// Counters of a session's video pipeline (tests, diagnostics).
    pub async fn video_stats(&self, session_id: &str) -> Option<crate::pipeline::PipelineStats> {
        let (tx, rx) = oneshot::channel();
        if !self.session_cmd(session_id, SessionCmd::Stats(tx)) {
            return None;
        }
        rx.await.ok()
    }

    /// Goes offline while another process hosts this computer under the same id. Sessions that don't `stay` end, and
    /// their viewers wait for the other host.
    pub fn pause(&self, stay: impl Fn(&HostSession) -> bool) {
        if self.set_paused(true) {
            self.inner.pending.lock().clear();
            self.inner.close_listener();
        }
        for entry in self.inner.sessions.lock().values() {
            if !stay(&entry.info) {
                let _ = entry.cmd.send(SessionCmd::Handover);
            }
        }
    }

    pub fn resume(&self) {
        self.set_paused(false);
    }

    fn set_paused(&self, paused: bool) -> bool {
        // Only a real change may wake the relay loop out of its wait.
        self.inner
            .paused
            .send_if_modified(|p| std::mem::replace(p, paused) != paused)
    }

    /// Another host of this computer accepted the authenticator code of this time step.
    pub fn code_used(&self, step: u64) {
        self.inner.used_codes.take(step);
    }

    /// Time step of the last authenticator code accepted here.
    pub fn last_code_step(&self) -> u64 {
        self.inner.used_codes.last()
    }

    pub fn is_shut_down(&self) -> bool {
        self.inner.cancel.is_cancelled()
    }

    fn end_sessions(&self, cmd: fn() -> SessionCmd) {
        for entry in self.inner.sessions.lock().values() {
            let _ = entry.cmd.send(cmd());
        }
    }

    /// Ends every session (they get `Bye`) and goes offline.
    pub async fn shutdown(&self) {
        self.shut_down(|| SessionCmd::Disconnect).await;
    }

    /// Like [`HostService::shutdown`], but viewers wait for the process that hosts this computer next.
    pub async fn hand_over(&self) {
        self.shut_down(|| SessionCmd::Handover).await;
    }

    async fn shut_down(&self, cmd: fn() -> SessionCmd) {
        self.inner.cancel.cancel();
        // Dropping the responders cancels pending approval prompts.
        self.inner.pending.lock().clear();
        self.end_sessions(cmd);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.inner.sessions.lock().is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.inner.close_listener();
        self.inner.set_relay(RelayState::Offline, None);
    }

    /// Whether the direct listener is open (tests).
    #[doc(hidden)]
    pub fn direct_listening(&self) -> bool {
        self.inner.listener.lock().strong_count() > 0
    }

    #[doc(hidden)]
    pub fn kill_direct(&self, session_id: &str) -> bool {
        self.session_cmd(session_id, SessionCmd::KillDirect)
    }
}

// ------------------------------------------------------------------------------------------- relay control

enum ControlEnd {
    Reconnect,
    Cancelled,
}

enum ControlError {
    IdTaken,
    Auth(String),
    Replaced,
    Net(String),
}

async fn until_paused(paused: &mut watch::Receiver<bool>, state: bool) {
    let _ = paused.wait_for(|p| *p == state).await;
}

async fn control_loop(inner: Arc<HostInner>) {
    let mut attempt = 0u32;
    let mut id_changes = 0u32;
    let mut paused = inner.paused.subscribe();
    loop {
        if *paused.borrow_and_update() {
            inner.set_relay(RelayState::Offline, None);
            attempt = 0;
            tokio::select! {
                _ = until_paused(&mut paused, false) => {}
                _ = inner.cancel.cancelled() => break,
            }
        }
        if inner.cancel.is_cancelled() {
            break;
        }
        inner.set_relay(RelayState::Connecting, None);
        let mut was_online = false;
        let result = control_session(&inner, &mut was_online).await;
        if was_online {
            attempt = 0;
            id_changes = 0;
        }
        let mut min_wait = Duration::ZERO;
        match result {
            Ok(ControlEnd::Cancelled) => break,
            Ok(ControlEnd::Reconnect) => continue,
            Err(ControlError::IdTaken) => {
                match inner.identity.regenerate_id() {
                    Ok(id) => {
                        tracing::info!(id, "device id was taken, switched to a new one");
                        inner.emit(HostEvent::IdChanged { id });
                        inner.emit(HostEvent::StateChanged);
                    }
                    Err(e) => tracing::error!("saving the new device id failed: {e}"),
                }
                id_changes += 1;
                if id_changes <= 5 {
                    continue;
                }
                inner.set_relay(
                    RelayState::Error,
                    Some("device id rejected by the relay".into()),
                );
            }
            Err(ControlError::Auth(e)) => {
                inner.set_relay(RelayState::Error, Some(e));
                min_wait = Duration::from_secs(30);
            }
            Err(ControlError::Replaced) => {
                inner.set_relay(
                    RelayState::Error,
                    Some("this id is online elsewhere".into()),
                );
                min_wait = Duration::from_secs(30);
            }
            Err(ControlError::Net(e)) => inner.set_relay(RelayState::Offline, Some(e)),
        }
        attempt = attempt.saturating_add(1);
        let base = Duration::from_secs(1) * 2u32.pow(attempt.min(5));
        let wait = base
            .min(Duration::from_secs(30))
            .mul_f64(rand::thread_rng().gen_range(0.5..1.0))
            .max(min_wait);
        tracing::debug!(?wait, "relay reconnect scheduled");
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = inner.reconnect.notified() => {}
            _ = paused.changed() => {}
            _ = inner.cancel.cancelled() => break,
        }
    }
    inner.set_relay(RelayState::Offline, None);
}

/// One control socket lifetime. Sets `online` once authenticated.
async fn control_session(
    inner: &Arc<HostInner>,
    online: &mut bool,
) -> Result<ControlEnd, ControlError> {
    let cfg = inner.cfg.lock().clone();
    let id = inner.identity.id();
    let key = inner.identity.key();
    let base = relay::normalize_relay_url(&cfg.relay_url)
        .map_err(|e| ControlError::Auth(e.to_string()))?;
    let url = relay::endpoint(&base, rc_proto::relay::PATH_HOST, &[("id", &id)]);
    let mut ws = relay::ws_connect(&url)
        .await
        .map_err(|e| ControlError::Net(e.to_string()))?;
    let nonce = match relay::next_msg(&mut ws, relay::CONNECT_TIMEOUT).await {
        Ok(RelayIn::Msg(ServerMsg::Challenge { nonce })) => nonce,
        Ok(other) => {
            return Err(ControlError::Net(format!(
                "unexpected relay answer: {other:?}"
            )));
        }
        Err(e) => return Err(ControlError::Net(e.to_string())),
    };
    // Signing in would push the other host of this computer off the relay.
    if inner.is_paused() {
        return Ok(ControlEnd::Reconnect);
    }
    let auth = ClientMsg::Auth {
        key: key.public_b64(),
        sig: key.sign_b64(&rc_proto::keys::relay_auth_message(
            &relay::relay_host(&base),
            &id,
            &nonce,
        )),
        name: cfg.device_name.clone(),
        os: Os::current().as_str().into(),
        ver: cfg.app_version.clone(),
    };
    relay::send_json(&mut ws, &auth)
        .await
        .map_err(|e| ControlError::Net(e.to_string()))?;
    match relay::next_msg(&mut ws, relay::CONNECT_TIMEOUT).await {
        Ok(RelayIn::Msg(ServerMsg::Ok { claimed })) => {
            tracing::info!(id, claimed, "online on the relay");
        }
        Ok(RelayIn::Msg(ServerMsg::Error { code, .. })) => {
            return Err(match code.as_str() {
                "id_taken" => ControlError::IdTaken,
                _ => ControlError::Auth(format!("relay refused: {code}")),
            });
        }
        Ok(RelayIn::Closed {
            code: Some(rc_proto::relay::close::ID_TAKEN),
            ..
        }) => return Err(ControlError::IdTaken),
        Ok(other) => {
            return Err(ControlError::Net(format!(
                "unexpected relay answer: {other:?}"
            )));
        }
        Err(e) => return Err(ControlError::Net(e.to_string())),
    }
    *online = true;
    inner.set_relay(RelayState::Online, None);

    let mut paused = inner.paused.subscribe();
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut last_pong = Instant::now();
    loop {
        tokio::select! {
            item = ws.next() => match item {
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<ServerMsg>(t.as_str()) {
                    Ok(ServerMsg::Incoming { sid, name, os, .. }) => {
                        tracing::info!(%sid, viewer = %name, "incoming session");
                        tokio::spawn(accept_flow(inner.clone(), sid, name, os));
                    }
                    Ok(ServerMsg::Pong) => last_pong = Instant::now(),
                    Ok(ServerMsg::Error { code, .. }) => {
                        return Err(ControlError::Net(format!("relay error: {code}")));
                    }
                    _ => {}
                },
                Some(Ok(Message::Close(f))) => {
                    let code = f.as_ref().map(|f| u16::from(f.code));
                    return match code {
                        Some(rc_proto::relay::close::REPLACED) => Err(ControlError::Replaced),
                        Some(rc_proto::relay::close::ID_TAKEN) => Err(ControlError::IdTaken),
                        _ => Err(ControlError::Net(format!("relay closed the connection ({code:?})"))),
                    };
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(ControlError::Net(e.to_string())),
                None => return Err(ControlError::Net("relay connection lost".into())),
            },
            _ = ping.tick() => {
                if last_pong.elapsed() > PONG_DEADLINE {
                    return Err(ControlError::Net("relay stopped answering".into()));
                }
                let text = serde_json::to_string(&ClientMsg::Ping).unwrap_or_default();
                let sent = tokio::time::timeout(Duration::from_secs(10), ws.send(Message::Text(text.into()))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return Err(ControlError::Net("relay connection lost".into()));
                }
            }
            _ = until_paused(&mut paused, true) => {
                let _ = tokio::time::timeout(Duration::from_secs(2), WebSocketStream::close(&mut ws, None)).await;
                return Ok(ControlEnd::Reconnect);
            }
            _ = inner.reconnect.notified() => {
                let _ = tokio::time::timeout(Duration::from_secs(2), WebSocketStream::close(&mut ws, None)).await;
                return Ok(ControlEnd::Reconnect);
            }
            _ = inner.cancel.cancelled() => {
                let _ = tokio::time::timeout(Duration::from_secs(2), WebSocketStream::close(&mut ws, None)).await;
                return Ok(ControlEnd::Cancelled);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------ incoming sessions

fn new_session_id() -> String {
    hex::encode(rand::random::<[u8; 8]>())
}

async fn accept_flow(inner: Arc<HostInner>, sid: String, relay_name: String, relay_os: String) {
    if let Err(e) = accept_inner(&inner, &sid, &relay_name, &relay_os).await {
        tracing::info!(%sid, "incoming session ended before it started: {e}");
    }
}

async fn send_error(link: &mut Link, err: HandshakeError) {
    let _ = link.send(HostPending::error_packet(err)).await;
}

async fn accept_inner(
    inner: &Arc<HostInner>,
    sid: &str,
    relay_name: &str,
    relay_os: &str,
) -> Result<(), String> {
    let cfg = inner.cfg.lock().clone();
    let id = inner.identity.id();
    let key = inner.identity.key();
    let base = relay::normalize_relay_url(&cfg.relay_url).map_err(|e| e.to_string())?;
    let sig = URL_SAFE_NO_PAD.encode(key.sign(&rc_proto::keys::relay_accept_message(
        &relay::relay_host(&base),
        &id,
        sid,
    )));
    let url = relay::endpoint(
        &base,
        rc_proto::relay::PATH_ACCEPT,
        &[("id", &id), ("sid", sid), ("sig", &sig)],
    );
    let mut ws = relay::ws_connect(&url).await.map_err(|e| e.to_string())?;
    match relay::next_msg(&mut ws, relay::CONNECT_TIMEOUT)
        .await
        .map_err(|e| e.to_string())?
    {
        RelayIn::Msg(ServerMsg::Paired) => {}
        other => return Err(format!("not paired: {other:?}")),
    }
    let mut link = Link::relay(ws);
    let hello = link.recv(HANDSHAKE_STEP).await.map_err(|e| e.to_string())?;
    if cfg.accept_mode == AcceptMode::Off {
        send_error(&mut link, HandshakeError::Denied).await;
        link.close().await;
        return Err("incoming sessions are turned off".into());
    }
    let has_password = rc_proto::handshake::peek_client_hello(&hello).is_some_and(|ch| ch.password);
    if !has_password && cfg.accept_mode == AcceptMode::PasswordOnly {
        send_error(&mut link, HandshakeError::PasswordRequired).await;
        link.close().await;
        return Err("password required".into());
    }
    // Reserve a password attempt before any expensive work, so parallel guesses can't exceed the limit.
    let attempt = if has_password {
        let reserved = inner.lockout.lock().reserve();
        match reserved {
            Ok(()) => Some(Attempt {
                inner: inner.clone(),
                open: true,
            }),
            Err(secs) => {
                send_error(&mut link, HandshakeError::LockedOut { secs }).await;
                link.close().await;
                return Err("locked out".into());
            }
        }
    } else {
        None
    };
    let otp = if cfg.one_time_password {
        inner.otp.lock().clone()
    } else {
        None
    };
    let perm = cfg.permanent_password.clone();
    let info = PeerInfo {
        name: cfg.device_name.clone(),
        os: rc_proto::handshake::Os::current(),
        app_version: cfg.app_version.clone(),
        device_id: Some(id.clone()),
    };
    let (pending, server_hello) =
        match HostHandshake::respond(&key, info, &hello, [otp.as_deref(), perm.as_deref()]) {
            Ok(v) => v,
            Err(rc_proto::Error::Version(_)) => {
                let v = rc_proto::PROTO_VERSION;
                send_error(&mut link, HandshakeError::Version { min: v, max: v }).await;
                link.close().await;
                return Err("protocol version mismatch".into());
            }
            Err(e) => return Err(format!("bad hello: {e}")),
        };
    link.send(server_hello).await.map_err(|e| e.to_string())?;
    let auth = link.recv(HANDSHAKE_STEP).await.map_err(|e| e.to_string())?;
    let viewer = pending.viewer_info.clone();
    let HostAuth {
        outcome,
        viewer_key,
    } = pending
        .on_client_auth(&auth)
        .map_err(|e| format!("bad auth: {e}"))?;
    let viewer_name = match display_name(&viewer.name) {
        n if n.is_empty() => display_name(relay_name),
        n => n,
    };
    let viewer_device_id = viewer
        .device_id
        .as_deref()
        .and_then(rc_proto::id::normalize_id);
    let viewer_fingerprint = rc_proto::keys::fingerprint(&viewer_key);
    let known_device = inner
        .known_viewers
        .is_known(&viewer_key, viewer_device_id.as_deref());
    let viewer_os = match viewer.os {
        rc_proto::handshake::Os::Other => Os::parse(relay_os),
        o => o.into(),
    };
    // A one-time password works once: it is replaced the moment it is used. A parallel handshake that used the
    // same password loses (the password changed under it).
    let outcome = match outcome {
        HostAuthOutcome::Password {
            slot: rc_proto::PasswordSlot::OneTime,
            keys,
        } => {
            let fresh = {
                let mut cur = inner.otp.lock();
                let fresh = otp.is_some() && *cur == otp;
                if fresh {
                    *cur = Some(rc_proto::id::generate_one_time_password());
                }
                fresh
            };
            if fresh {
                inner.emit(HostEvent::StateChanged);
                HostAuthOutcome::Password {
                    slot: rc_proto::PasswordSlot::OneTime,
                    keys,
                }
            } else {
                HostAuthOutcome::WrongPassword
            }
        }
        o => o,
    };
    match outcome {
        HostAuthOutcome::WrongPassword => {
            let err = match attempt {
                Some(a) => a.fail(),
                None => HandshakeError::WrongPassword,
            };
            send_error(&mut link, err).await;
            link.close().await;
            Err("wrong password".into())
        }
        HostAuthOutcome::Password { slot, keys } => {
            drop(attempt);
            let (channel, mut events) = channel::spawn(Role::Host, &keys, link, None);
            let permanent = slot == rc_proto::PasswordSlot::Permanent;
            let mut permissions = cfg.default_permissions;
            let mut approved_now = false;
            if permanent && cfg.approved_only && !known_device {
                let request = IncomingRequest {
                    request_id: new_session_id(),
                    viewer_name: viewer_name.clone(),
                    viewer_os,
                    viewer_device_id: viewer_device_id.clone(),
                    viewer_fingerprint: viewer_fingerprint.clone(),
                    known_device,
                    sas: keys.sas.clone(),
                    permissions: cfg.default_permissions,
                };
                permissions =
                    approve_new_device(inner, &cfg, request, viewer_key, &channel, &mut events)
                        .await?;
                approved_now = true;
            }
            if permanent
                && !approved_now
                && let Some(secret) = cfg.second_factor.as_deref()
                && !inner.trusted_viewers.is_trusted(&viewer_key, now_ms())
            {
                second_factor(inner, secret, &viewer_key, &channel, &mut events).await?;
            }
            let mode = ProtoAuthMode::Password(slot);
            let info = HostSession {
                session_id: new_session_id(),
                viewer_name,
                viewer_os,
                viewer_device_id,
                viewer_fingerprint,
                known_device,
                started_at: now_ms(),
                auth_mode: mode.into(),
                permissions,
                path: crate::api::PathKind::Relay,
            };
            host_session::run(inner.clone(), info, mode, keys, channel, events).await;
            Ok(())
        }
        HostAuthOutcome::NeedsApproval { keys } => {
            let request_id = new_session_id();
            let (tx, rx) = oneshot::channel();
            let request = IncomingRequest {
                request_id: request_id.clone(),
                viewer_name: viewer_name.clone(),
                viewer_os,
                viewer_device_id: viewer_device_id.clone(),
                viewer_fingerprint: viewer_fingerprint.clone(),
                known_device,
                sas: keys.sas.clone(),
                permissions: cfg.default_permissions,
            };
            if let Err(e) = inner.add_request(
                &request_id,
                Pending {
                    request,
                    respond: Some(tx),
                    viewer_key,
                },
            ) {
                send_error(&mut link, e).await;
                link.close().await;
                return Err("approval request refused".into());
            }
            let (channel, mut events) = channel::spawn(Role::Host, &keys, link, None);
            channel.outbox.send(Msg::AwaitingApproval).await;
            let waited =
                wait_for_decision(inner, &cfg, &request_id, rx, viewer_key, &mut events).await;
            match waited {
                Waited::Decided(Decision::Accept(permissions)) => {
                    inner.known_viewers.remember(
                        &viewer_key,
                        viewer_device_id.as_deref(),
                        &viewer_name,
                    );
                    let mode = ProtoAuthMode::Approved;
                    let info = HostSession {
                        session_id: request_id,
                        viewer_name,
                        viewer_os,
                        viewer_device_id,
                        viewer_fingerprint,
                        known_device,
                        started_at: now_ms(),
                        auth_mode: AuthMode::Approved,
                        permissions,
                        path: crate::api::PathKind::Relay,
                    };
                    host_session::run(inner.clone(), info, mode, keys, channel, events).await;
                    Ok(())
                }
                Waited::Decided(Decision::Deny) => {
                    channel.close(Some("denied".into())).await;
                    Err("denied".into())
                }
                Waited::Left => {
                    inner.emit(HostEvent::IncomingCancelled { request_id });
                    channel.close(None).await;
                    Err("viewer left before approval".into())
                }
                Waited::TimedOut => {
                    inner.emit(HostEvent::IncomingCancelled { request_id });
                    channel.close(Some("timeout".into())).await;
                    Err("approval timed out".into())
                }
            }
        }
    }
}

enum Waited {
    Decided(Decision),
    Left,
    TimedOut,
}

/// Waits for the local user's answer to an approval request, the viewer leaving or the timeout, then removes the
/// request. A decline or timeout keeps this viewer key from asking again for a minute.
async fn wait_for_decision(
    inner: &Arc<HostInner>,
    cfg: &HostConfig,
    request_id: &str,
    rx: oneshot::Receiver<Decision>,
    viewer_key: [u8; 32],
    events: &mut ChannelEvents,
) -> Waited {
    let wait = async {
        let mut rx = rx;
        loop {
            tokio::select! {
                d = &mut rx => return match d {
                    Ok(d) => Waited::Decided(d),
                    Err(_) => Waited::Left,
                },
                ev = events.recv() => match ev {
                    Some(ChannelEvent::Closed(_)) | None => return Waited::Left,
                    Some(ChannelEvent::Msg(Msg::Bye { .. })) => return Waited::Left,
                    Some(_) => {}
                },
            }
        }
    };
    let waited = tokio::time::timeout(cfg.approval_timeout, wait)
        .await
        .unwrap_or(Waited::TimedOut);
    inner.pending.lock().remove(request_id);
    inner.emit(HostEvent::StateChanged);
    if matches!(waited, Waited::Decided(Decision::Deny) | Waited::TimedOut) {
        inner.declined.lock().insert(viewer_key, Instant::now());
    }
    waited
}

/// The permanent password from a device the user has not approved yet: ask the user like a request without a
/// password (same prompt and code). 2.0 viewers accept `AwaitingApproval` before a password `AuthOk`. Returns the
/// permissions the user granted; the device is approved from then on.
async fn approve_new_device(
    inner: &Arc<HostInner>,
    cfg: &HostConfig,
    request: IncomingRequest,
    viewer_key: [u8; 32],
    channel: &ChannelHandle,
    events: &mut ChannelEvents,
) -> Result<Permissions, String> {
    if cfg.login_screen {
        let why = "error: Nobody is logged in there to approve this device. Connect once while someone is.";
        channel.close(Some(why.into())).await;
        return Err("a new device at the login screen".into());
    }
    let request_id = request.request_id.clone();
    let device_id = request.viewer_device_id.clone();
    let name = request.viewer_name.clone();
    let (tx, rx) = oneshot::channel();
    if let Err(e) = inner.add_request(
        &request_id,
        Pending {
            request,
            respond: Some(tx),
            viewer_key,
        },
    ) {
        let why = match e {
            HandshakeError::Denied => "denied".to_string(),
            _ => "error: This computer is busy with other requests. Try again in a minute."
                .to_string(),
        };
        channel.close(Some(why)).await;
        return Err("approval request refused".into());
    }
    channel.outbox.send(Msg::AwaitingApproval).await;
    match wait_for_decision(inner, cfg, &request_id, rx, viewer_key, events).await {
        Waited::Decided(Decision::Accept(permissions)) => {
            inner
                .known_viewers
                .remember(&viewer_key, device_id.as_deref(), &name);
            Ok(permissions)
        }
        Waited::Decided(Decision::Deny) => {
            channel.close(Some("denied".into())).await;
            Err("denied".into())
        }
        Waited::Left => {
            inner.emit(HostEvent::IncomingCancelled { request_id });
            channel.close(None).await;
            Err("viewer left before approval".into())
        }
        Waited::TimedOut => {
            inner.emit(HostEvent::IncomingCancelled { request_id });
            channel.close(Some("timeout".into())).await;
            Err("approval timed out".into())
        }
    }
}

/// Asks the viewer for the code from the authenticator app until it is right, the viewer leaves, the time is up
/// or wrong codes reach the password limit (they count like wrong passwords).
async fn second_factor(
    inner: &Arc<HostInner>,
    secret: &[u8],
    viewer_key: &[u8; 32],
    channel: &ChannelHandle,
    events: &mut ChannelEvents,
) -> Result<(), String> {
    channel
        .outbox
        .send(Msg::SecondFactorRequired { wrong: false })
        .await;
    let deadline = tokio::time::Instant::now() + CODE_TIMEOUT;
    let capable_by = tokio::time::Instant::now() + CODE_CAPABLE_WAIT;
    let mut capable = false;
    loop {
        let until = if capable { deadline } else { capable_by };
        let ev = match tokio::time::timeout_at(until, events.recv()).await {
            Ok(ev) => ev,
            Err(_) if !capable => {
                let why = "error: This computer also asks for a code from an authenticator app. Update RemoteControl to 2.0.2 or later to connect.";
                channel.close(Some(why.into())).await;
                return Err("the viewer can't enter a code".into());
            }
            Err(_) => {
                channel.close(Some("timeout".into())).await;
                return Err("no code in time".into());
            }
        };
        match ev {
            None | Some(ChannelEvent::Closed(_)) | Some(ChannelEvent::Msg(Msg::Bye { .. })) => {
                return Err("viewer left before entering the code".into());
            }
            Some(ChannelEvent::Msg(Msg::Features { list })) => {
                capable |= list.iter().any(|f| f == feature::SECOND_FACTOR);
            }
            Some(ChannelEvent::Msg(Msg::SecondFactor { code, trust })) => {
                capable = true;
                let reserved = inner.lockout.lock().reserve();
                if let Err(secs) = reserved {
                    let why = format!(
                        "error: Too many wrong codes or passwords. Try again in {} min.",
                        secs.div_ceil(60)
                    );
                    channel.close(Some(why)).await;
                    return Err("locked out".into());
                }
                let attempt = Attempt {
                    inner: inner.clone(),
                    open: true,
                };
                let fresh = totp::verify(secret, &code, totp::unix_now())
                    .is_some_and(|step| inner.used_codes.take(step));
                if fresh {
                    drop(attempt);
                    if trust {
                        inner
                            .trusted_viewers
                            .trust(viewer_key, now_ms() + TRUST_FOR.as_millis() as u64);
                    }
                    return Ok(());
                }
                if let HandshakeError::LockedOut { secs } = attempt.fail() {
                    let why = format!(
                        "error: Too many wrong codes or passwords. Try again in {} min.",
                        secs.div_ceil(60)
                    );
                    channel.close(Some(why)).await;
                    return Err("locked out".into());
                }
                channel
                    .outbox
                    .send(Msg::SecondFactorRequired { wrong: true })
                    .await;
            }
            Some(_) => {}
        }
    }
}

/// The first video encoder a process opens is slow (VideoToolbox: ~150 ms more); open and drop one in the
/// background so the first session's picture is not held up by it.
fn warm_up_encoder(platform: &Platform) {
    let open = platform.open_encoder.clone();
    let cfg = rc_media::EncoderConfig {
        width: 640,
        height: 360,
        fps: 30,
        bitrate_bps: 1_000_000,
        hardware: std::env::var_os("RC_NO_HW_ENCODER").is_none(),
    };
    let _ = std::thread::Builder::new()
        .name("rc-encoder-warm-up".into())
        .spawn(move || {
            if let Err(e) = open(&cfg) {
                tracing::debug!("encoder warm-up: {e}");
            }
        });
}

pub(crate) fn chat_event(session_id: &str, from: ChatFrom, text: String) -> HostEvent {
    HostEvent::Chat {
        session_id: session_id.to_string(),
        from,
        text,
        ts: now_ms(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_debug_hides_the_password() {
        let cfg = HostConfig {
            permanent_password: Some("hunter2".into()),
            ..HostConfig::default()
        };
        let s = format!("{cfg:?}");
        assert!(!s.contains("hunter2") && s.contains("<redacted>"), "{s}");
    }

    #[test]
    fn lockout_after_five_failures() {
        let mut l = Lockout::default();
        assert!(l.remaining().is_none());
        for _ in 0..4 {
            l.reserve().unwrap();
            assert_eq!(l.fail(), HandshakeError::WrongPassword);
        }
        l.reserve().unwrap();
        assert!(matches!(l.fail(), HandshakeError::LockedOut { secs: 300 }));
        assert!(l.reserve().is_err());
        let left = l.remaining().unwrap();
        assert!(left > Duration::from_secs(290) && left <= LOCKOUT_FOR);
        l.until = Some(Instant::now() - Duration::from_secs(1));
        assert!(l.remaining().is_none());
        l.reserve().unwrap();
        assert_eq!(l.fail(), HandshakeError::WrongPassword);
    }

    #[test]
    fn attempts_in_progress_count_toward_the_limit() {
        let mut l = Lockout::default();
        for _ in 0..5 {
            l.reserve().unwrap();
        }
        assert_eq!(l.reserve(), Err(BUSY_RETRY_SECS));
        l.release();
        l.reserve().unwrap();
        for _ in 0..3 {
            l.release();
        }
        assert_eq!(l.in_flight, 2);
        l.fail();
        l.fail();
        assert_eq!((l.in_flight, l.failures.len()), (0, 2));
    }
}
