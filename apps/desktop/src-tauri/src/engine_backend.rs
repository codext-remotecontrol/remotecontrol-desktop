//! [`Backend`] on top of `rc-engine`: the host service shares this computer, viewer sessions control others.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use rc_engine as engine;
use rc_service::awake::KeepAwake;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use crate::backend::{AppEvent, Backend, BackendError, BackendResult, SessionSink, Shell};
use crate::history::{self, History, HistoryEntry, IncomingSession};
use crate::login_screen::{self, LoginScreenService};
use crate::secrets::{self, Secrets};
use crate::types::*;

const SETTINGS_FILE: &str = "settings.json";
const DEVICES_FILE: &str = "devices.json";
const LEGACY_MOCK_FILE: &str = "state.json";
const PERMISSION_WATCH: Duration = Duration::from_secs(60);

fn convert<A: Serialize, B: DeserializeOwned>(value: &A) -> BackendResult<B> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|e| BackendError::internal(format!("Unexpected engine data: {e}")))
}

fn engine_permissions(p: Permissions) -> engine::Permissions {
    engine::Permissions {
        control: p.control,
        clipboard: p.clipboard,
        files: p.files,
        audio: p.audio,
    }
}

fn permission_state(kind: rc_media::PermissionKind) -> PermissionState {
    match rc_media::permission(kind) {
        rc_media::PermissionState::Granted => PermissionState::Granted,
        rc_media::PermissionState::Denied => PermissionState::Denied,
        rc_media::PermissionState::Unknown => PermissionState::Unknown,
        rc_media::PermissionState::NotNeeded => PermissionState::NotNeeded,
    }
}

fn accessibility_pane() -> AccessibilityPane {
    match rc_media::accessibility_pane() {
        rc_media::AccessibilityPane::Accessibility => AccessibilityPane::Accessibility,
        rc_media::AccessibilityPane::DeviceControl => AccessibilityPane::DeviceControl,
        rc_media::AccessibilityPane::ProtectionOverride => AccessibilityPane::ProtectionOverride,
    }
}

fn media_kind(kind: PermissionKind) -> rc_media::PermissionKind {
    match kind {
        PermissionKind::ScreenRecording => rc_media::PermissionKind::ScreenRecording,
        PermissionKind::Accessibility => rc_media::PermissionKind::Accessibility,
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!("ignoring unreadable {}: {e}", path.display());
            None
        }
    }
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) {
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?,
        )?;
        restrict_to_owner(&tmp)?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        tracing::warn!("could not save {}: {e}", path.display());
    }
}

/// State files hold device ids and settings; only this user may read them.
pub fn restrict_to_owner(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The addresses `wake_device` sends to; an error when none is known yet.
pub(crate) fn wake_macs(macs: &[String]) -> BackendResult<Vec<[u8; 6]>> {
    let macs = engine::wake::usable_macs(macs.iter().filter_map(|m| engine::wake::parse_mac(m)));
    if macs.is_empty() {
        return Err(BackendError::unsupported(
            "Connect to this computer once while it is awake, then it can be woken up from here.",
        ));
    }
    Ok(macs)
}

/// Removes the address book of the development mock (fake devices) if an older build left it behind.
fn remove_legacy_mock_state(data_dir: &Path) {
    let path = data_dir.join(LEGACY_MOCK_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    if crate::mock::store::SEEDS.iter().any(|s| raw.contains(s.id)) {
        match std::fs::remove_file(&path) {
            Ok(()) => tracing::info!("removed the development address book {}", path.display()),
            Err(e) => tracing::warn!("could not remove {}: {e}", path.display()),
        }
    }
}

struct Viewer {
    session: engine::ViewerSession,
    device_id: String,
    name: String,
    sink: Arc<Mutex<Option<SessionSink>>>,
    remember: Option<String>,
    os: Option<Os>,
    macs: Vec<String>,
    recorded: bool,
}

enum Internal {
    Host(engine::HostEvent),
    Viewer {
        session_id: String,
        event: engine::SessionEvent,
    },
    State,
}

struct St {
    settings: Settings,
    devices: Vec<SavedDevice>,
    viewers: HashMap<String, Viewer>,
}

struct Inner {
    shell: Arc<dyn Shell>,
    data_dir: PathBuf,
    host: engine::HostService,
    known_hosts: engine::KnownHosts,
    secrets: Secrets,
    st: Mutex<St>,
    history: Mutex<History>,
    tx: mpsc::UnboundedSender<Internal>,
    /// Secret of an authenticator setup that waits for its first code.
    pending_second_factor: Mutex<Option<Vec<u8>>>,
    login_screen: Arc<LoginScreenService>,
    keep_awake: Arc<KeepAwake>,
}

pub struct EngineBackend {
    inner: Arc<Inner>,
}

impl EngineBackend {
    /// Must run inside the tokio runtime.
    pub fn new(shell: Arc<dyn Shell>, data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| format!("{}: {e}", data_dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700));
        }
        remove_legacy_mock_state(&data_dir);
        let identity =
            engine::Identity::load_or_create(&data_dir).map_err(|e| format!("identity: {e}"))?;
        let known_hosts = engine::KnownHosts::load(&data_dir);
        let secrets = Secrets::new(&data_dir);
        let mut settings: Settings = read_json(&data_dir.join(SETTINGS_FILE)).unwrap_or_default();
        if settings.device_name.trim().is_empty() {
            settings.device_name = rc_media::device_name();
        }
        let mut devices: Vec<SavedDevice> =
            read_json(&data_dir.join(DEVICES_FILE)).unwrap_or_default();
        devices.retain(|d| rc_proto::id::normalize_id(&d.id).as_deref() == Some(d.id.as_str()));
        let history = History::load(Some(data_dir.join(history::HISTORY_FILE)));

        let (tx, rx) = mpsc::unbounded_channel();
        let host_tx = tx.clone();
        let (password, second_factor) = unattended_secrets(&secrets);
        let cfg = host_config(&settings, password, second_factor);
        let host = engine::HostService::start(
            identity,
            engine::Platform::system(),
            cfg,
            Arc::new(move |e| {
                let _ = host_tx.send(Internal::Host(e));
            }),
        );
        let awake_tx = tx.clone();
        let keep_awake = KeepAwake::for_app(&data_dir, settings.keep_awake, move || {
            let _ = awake_tx.send(Internal::State);
        });
        let keep_awake = Arc::new(keep_awake);
        let login_screen = Arc::new(LoginScreenService::new(keep_awake.clone()));
        login_screen.set_keep_awake(settings.keep_awake);
        let inner = Arc::new(Inner {
            shell,
            data_dir,
            host,
            known_hosts,
            secrets,
            st: Mutex::new(St {
                settings,
                devices,
                viewers: HashMap::new(),
            }),
            history: Mutex::new(history),
            tx,
            pending_second_factor: Mutex::new(None),
            login_screen,
            keep_awake,
        });
        inner.save_settings();
        let state_tx = inner.tx.clone();
        inner.login_screen.watch(inner.host.clone(), move || {
            let _ = state_tx.send(Internal::State);
        });
        tokio::spawn(event_loop(Arc::downgrade(&inner), rx));
        Ok(Self { inner })
    }
}

fn unattended_secrets(secrets: &Secrets) -> (Option<String>, Option<Vec<u8>>) {
    unattended(
        secrets.get(secrets::PERMANENT_PASSWORD),
        secrets.read(secrets::SECOND_FACTOR),
    )
}

/// A stored authenticator secret that can't be read (keychain access denied, damaged entry) keeps the permanent
/// password from working on its own: unattended access stays off until the secret is readable again.
fn unattended(
    password: Option<String>,
    second_factor: Result<Option<String>, String>,
) -> (Option<String>, Option<Vec<u8>>) {
    match second_factor {
        Ok(None) => (password, None),
        Ok(Some(stored)) => match crate::second_factor::decode(&stored) {
            Some(key) => (password, Some(key)),
            None => {
                tracing::warn!(
                    "authenticator secret is damaged; the permanent password is disabled"
                );
                (None, None)
            }
        },
        Err(e) => {
            tracing::warn!(
                "authenticator secret unreadable ({e}); the permanent password is disabled"
            );
            (None, None)
        }
    }
}

fn host_config(
    settings: &Settings,
    permanent_password: Option<String>,
    second_factor: Option<Vec<u8>>,
) -> engine::HostConfig {
    engine::HostConfig {
        relay_url: settings
            .relay_url
            .clone()
            .unwrap_or_else(|| rc_proto::DEFAULT_RELAY.to_string()),
        device_name: settings.device_name.clone(),
        accept_mode: match settings.accept_incoming {
            AcceptIncoming::Ask => engine::AcceptMode::Ask,
            AcceptIncoming::PasswordOnly => engine::AcceptMode::PasswordOnly,
            AcceptIncoming::Off => engine::AcceptMode::Off,
        },
        one_time_password: settings.one_time_password,
        permanent_password,
        default_permissions: engine_permissions(settings.default_permissions),
        direct: engine::DirectConfig {
            enabled: settings.direct_connections,
            ..Default::default()
        },
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        lock_on_session_end: settings.lock_on_session_end,
        autostart: settings.launch_at_login || login_screen::is_on(),
        second_factor,
        approved_only: settings.approved_devices_only,
        ..Default::default()
    }
}

fn keep_awake_state(status: rc_service::awake::Status) -> crate::types::KeepAwake {
    use rc_service::awake::State;
    crate::types::KeepAwake {
        state: match status.state {
            State::Off => KeepAwakeState::Off,
            State::On => KeepAwakeState::On,
            State::LowBattery => KeepAwakeState::LowBattery,
            State::LidSleeps => KeepAwakeState::LidSleeps,
            State::Failed => KeepAwakeState::Failed,
        },
        has_lid: status.has_lid,
        error: status.error,
    }
}

async fn event_loop(inner: std::sync::Weak<Inner>, mut rx: mpsc::UnboundedReceiver<Internal>) {
    while let Some(ev) = rx.recv().await {
        let Some(inner) = inner.upgrade() else { return };
        inner.handle(ev);
    }
}

impl Inner {
    fn relay_url(&self) -> String {
        self.st
            .lock()
            .settings
            .relay_url
            .clone()
            .unwrap_or_else(|| rc_proto::DEFAULT_RELAY.to_string())
    }

    fn save_settings(&self) {
        let settings = self.st.lock().settings.clone();
        write_json(&self.data_dir.join(SETTINGS_FILE), &settings);
    }

    fn save_devices(&self) {
        let devices = self.st.lock().devices.clone();
        write_json(&self.data_dir.join(DEVICES_FILE), &devices);
    }

    fn app_state(&self) -> AppState {
        let hs = self.host.state();
        let st = self.st.lock();
        let relay = RelayInfo {
            url: hs.relay.url.clone(),
            custom: hs.relay.custom,
            status: match hs.relay.status {
                engine::RelayState::Connecting => RelayStatus::Connecting,
                engine::RelayState::Online => RelayStatus::Online,
                engine::RelayState::Offline => RelayStatus::Offline,
                engine::RelayState::Error => RelayStatus::Error,
            },
            error: hs.relay.error.clone(),
        };
        let host_sessions = hs
            .sessions
            .iter()
            .filter_map(|s| convert::<_, HostSession>(s).ok())
            .map(|mut s| {
                s.viewer_name = safe_display_name(&s.viewer_name);
                s
            })
            .collect();
        let viewer_sessions = st
            .viewers
            .iter()
            .filter(|(_, v)| !v.session.is_ended())
            .map(|(id, v)| ViewerSessionInfo {
                session_id: id.clone(),
                device_id: v.device_id.clone(),
                name: v.name.clone(),
            })
            .collect();
        AppState {
            device_id: hs.device_id,
            device_name: st.settings.device_name.clone(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            os: Os::current(),
            relay,
            one_time_password: hs.one_time_password,
            permanent_password_set: hs.permanent_password_set,
            permissions: SystemPermissions {
                screen_recording: permission_state(rc_media::PermissionKind::ScreenRecording),
                accessibility: permission_state(rc_media::PermissionKind::Accessibility),
                accessibility_pane: accessibility_pane(),
            },
            host_sessions,
            viewer_sessions,
            host_error: None,
            second_factor: hs.second_factor,
            trusted_devices: hs.trusted_devices,
            login_screen: self.login_screen.state(),
            keep_awake: keep_awake_state(self.keep_awake.status()),
        }
    }

    fn emit_state(&self) {
        let sessions = &self.host.state().sessions;
        self.keep_awake.set_in_use(!sessions.is_empty());
        self.shell
            .emit(AppEvent::AppState(Box::new(self.app_state())));
    }

    /// Runs `f` on the history and tells the windows when it changed.
    fn history(&self, f: impl FnOnce(&mut History) -> bool) {
        if f(&mut self.history.lock()) {
            self.shell.emit(AppEvent::HistoryChanged);
        }
    }

    fn handle(&self, ev: Internal) {
        match ev {
            Internal::State => self.emit_state(),
            Internal::Host(e) => self.handle_host(e),
            Internal::Viewer { session_id, event } => self.handle_viewer(&session_id, event),
        }
    }

    fn handle_host(&self, e: engine::HostEvent) {
        use engine::HostEvent as H;
        match e {
            H::SessionStarted(s) => {
                self.history(|h| {
                    h.incoming_started(IncomingSession {
                        id: s.session_id.clone(),
                        name: safe_display_name(&s.viewer_name),
                        os: convert(&s.viewer_os).ok(),
                        device_id: s.viewer_device_id.clone(),
                        known_device: s.known_device,
                        fingerprint: s.viewer_fingerprint.clone(),
                        auth_mode: convert(&s.auth_mode).unwrap_or(AuthMode::Approved),
                        started_at: s.started_at,
                    });
                    true
                });
                self.emit_state();
            }
            H::SessionEnded { session_id, reason } => {
                self.history(|h| h.incoming_ended(&session_id, &reason, now_ms()));
                self.emit_state();
            }
            H::StateChanged | H::IdChanged { .. } | H::SessionChanged(_) => self.emit_state(),
            H::IncomingRequest { request_id } => {
                self.shell.emit(AppEvent::IncomingRequest { request_id })
            }
            H::IncomingCancelled { request_id } => {
                self.shell.emit(AppEvent::IncomingCancelled { request_id })
            }
            H::SessionError {
                session_id,
                message,
            } => self.shell.emit(AppEvent::HostError(HostErrorEvent {
                session_id: Some(session_id),
                message,
            })),
            H::Chat {
                session_id,
                from,
                text,
                ts,
            } => {
                let from = match from {
                    engine::ChatFrom::Me => ChatFrom::Me,
                    engine::ChatFrom::Peer => ChatFrom::Peer,
                };
                self.shell.emit(AppEvent::HostChat(HostChatEvent {
                    session_id,
                    from,
                    text,
                    ts,
                }))
            }
            H::File {
                session_id,
                transfer,
            } => {
                if let Ok(transfer) = convert(&transfer) {
                    self.shell.emit(AppEvent::HostFile(HostFileEvent {
                        session_id,
                        transfer,
                    }));
                }
            }
        }
    }

    fn handle_viewer(&self, session_id: &str, event: engine::SessionEvent) {
        match event {
            engine::SessionEvent::Host(details) => {
                let os: Option<Os> = convert(&details.os).ok();
                let name = safe_display_name(&details.name);
                let mut st = self.st.lock();
                let mut recorded = None;
                let mut shown_name = None;
                if let Some(v) = st.viewers.get_mut(session_id) {
                    v.os = os;
                    if v.name == rc_proto::id::format_id(&v.device_id) {
                        v.name = name.clone();
                    }
                    shown_name = Some(v.name.clone());
                    if v.recorded {
                        recorded = Some(v.device_id.clone());
                    }
                }
                // The details can arrive after the address book entry was written: fill in what it lacks.
                let mut changed = false;
                if let Some(d) = recorded.and_then(|id| st.devices.iter_mut().find(|d| d.id == id))
                {
                    if d.name == rc_proto::id::format_id(&d.id) && !details.name.trim().is_empty() {
                        d.name = name;
                        changed = true;
                    }
                    if os.is_some() && d.os != os {
                        d.os = os;
                        changed = true;
                    }
                }
                drop(st);
                if changed {
                    self.save_devices();
                }
                let auth_mode = convert(&details.auth_mode).unwrap_or(AuthMode::Approved);
                self.history(|h| {
                    h.outgoing_details(
                        session_id,
                        shown_name.as_deref(),
                        os,
                        auth_mode,
                        &details.fingerprint,
                    )
                });
                self.emit_state();
            }
            engine::SessionEvent::WakeInfo { macs } if !macs.is_empty() => {
                let mut st = self.st.lock();
                let recorded = st.viewers.get_mut(session_id).and_then(|v| {
                    v.macs = macs.clone();
                    v.recorded.then(|| v.device_id.clone())
                });
                let changed =
                    match recorded.and_then(|id| st.devices.iter_mut().find(|d| d.id == id)) {
                        Some(d) if d.macs != macs => {
                            d.macs = macs;
                            true
                        }
                        _ => false,
                    };
                drop(st);
                if changed {
                    self.save_devices();
                }
            }
            engine::SessionEvent::Status { status, code, .. } => {
                if status == engine::SessionStatus::Connected {
                    self.record_connected(session_id);
                }
                if let (Ok(status), Ok(code)) = (convert(&status), convert(&code)) {
                    self.history(|h| h.outgoing_status(session_id, status, code, now_ms()));
                }
                self.emit_state();
            }
            _ => {}
        }
    }

    /// The address book learns a device when a session to it first succeeds.
    fn record_connected(&self, session_id: &str) {
        let (device_id, name, os, macs, remember) = {
            let mut st = self.st.lock();
            let Some(v) = st.viewers.get_mut(session_id) else {
                return;
            };
            v.recorded = true;
            (
                v.device_id.clone(),
                v.name.clone(),
                v.os,
                v.macs.clone(),
                v.remember.take(),
            )
        };
        let mut has_password = None;
        if let Some(pw) = remember {
            match self.secrets.set(&secrets::device_account(&device_id), &pw) {
                Ok(()) => has_password = Some(true),
                Err(e) => tracing::warn!("could not store the password of {device_id}: {e}"),
            }
        }
        let fingerprint = self.known_hosts.fingerprint(&device_id);
        {
            let mut st = self.st.lock();
            let now = now_ms();
            match st.devices.iter_mut().find(|d| d.id == device_id) {
                Some(d) => {
                    d.last_connected = Some(now);
                    if os.is_some() {
                        d.os = os;
                    }
                    if fingerprint.is_some() {
                        d.fingerprint = fingerprint;
                    }
                    if let Some(h) = has_password {
                        d.has_password = h;
                    }
                    if !macs.is_empty() {
                        d.macs = macs;
                    }
                }
                None => st.devices.push(SavedDevice {
                    id: device_id.clone(),
                    name,
                    os,
                    last_connected: Some(now),
                    has_password: has_password.unwrap_or(false),
                    fingerprint,
                    pinned: false,
                    group: None,
                    macs,
                }),
            }
        }
        self.save_devices();
    }

    fn viewer(&self, session_id: &str) -> BackendResult<engine::ViewerSession> {
        self.st
            .lock()
            .viewers
            .get(session_id)
            .map(|v| v.session.clone())
            .ok_or_else(|| BackendError::not_found("This session does not exist"))
    }

    fn attach_internal(
        self: &Arc<Self>,
        session_id: &str,
    ) -> BackendResult<engine::SessionSnapshot> {
        let (session, sink) = {
            let st = self.st.lock();
            let v = st
                .viewers
                .get(session_id)
                .ok_or_else(|| BackendError::not_found("This session does not exist"))?;
            (v.session.clone(), v.sink.clone())
        };
        let tx = self.tx.clone();
        let id = session_id.to_string();
        let event_sink = sink.clone();
        let events: engine::EventSink = Arc::new(move |e: engine::SessionEvent| {
            if matches!(
                e,
                engine::SessionEvent::Status { .. }
                    | engine::SessionEvent::Host(_)
                    | engine::SessionEvent::WakeInfo { .. }
            ) {
                let _ = tx.send(Internal::Viewer {
                    session_id: id.clone(),
                    event: e.clone(),
                });
            }
            let current = event_sink.lock().clone();
            if let Some(s) = current {
                s.event(&e);
            }
        });
        let video: engine::VideoSink = Arc::new(move |packet: Vec<u8>| {
            let current = sink.lock().clone();
            if let Some(s) = current {
                s.video(packet);
            }
        });
        Ok(session.attach(events, video))
    }

    fn apply_host_config(&self) {
        let (password, second_factor) = unattended_secrets(&self.secrets);
        let cfg = host_config(&self.st.lock().settings, password, second_factor);
        if self.host.config() != cfg {
            self.host.set_config(cfg);
        }
    }

    fn watch_permission(self: &Arc<Self>, kind: PermissionKind) {
        let inner = Arc::downgrade(self);
        tokio::spawn(async move {
            let start = tokio::time::Instant::now();
            let before = permission_state(media_kind(kind));
            while start.elapsed() < PERMISSION_WATCH {
                tokio::time::sleep(Duration::from_millis(700)).await;
                if permission_state(media_kind(kind)) != before {
                    if let Some(inner) = inner.upgrade() {
                        let _ = inner.tx.send(Internal::State);
                    }
                    return;
                }
            }
        });
    }
}

#[async_trait]
impl Backend for EngineBackend {
    async fn app_state(&self) -> BackendResult<AppState> {
        Ok(self.inner.app_state())
    }

    async fn get_settings(&self) -> BackendResult<Settings> {
        Ok(self.inner.st.lock().settings.clone())
    }

    async fn update_settings(&self, patch: SettingsPatch) -> BackendResult<Settings> {
        if let Some(name) = &patch.device_name {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > 64 {
                return Err(BackendError::invalid_argument(
                    "The device name must have 1 to 64 characters",
                ));
            }
        }
        if let Some(Some(url)) = &patch.relay_url
            && !url.trim().is_empty()
            && engine::relay::normalize_relay_url(url.trim()).is_err()
        {
            return Err(BackendError::invalid_argument(
                "This is not a valid relay address",
            ));
        }
        let settings = {
            let mut st = self.inner.st.lock();
            st.settings.apply(patch);
            st.settings.clone()
        };
        self.inner.save_settings();
        self.inner.keep_awake.set(settings.keep_awake);
        self.inner.login_screen.set_keep_awake(settings.keep_awake);
        self.inner.apply_host_config();
        self.inner.emit_state();
        Ok(settings)
    }

    async fn refresh_one_time_password(&self) -> BackendResult<String> {
        if !self.inner.st.lock().settings.one_time_password {
            return Err(BackendError::invalid_argument(
                "The one-time password is turned off",
            ));
        }
        let otp = self.inner.host.refresh_one_time_password();
        self.inner.emit_state();
        Ok(otp)
    }

    async fn set_permanent_password(&self, password: Option<String>) -> BackendResult<()> {
        let password = password.filter(|p| !p.is_empty());
        if let Some(p) = &password
            && p.chars().count() < 6
        {
            return Err(BackendError::invalid_argument("Use at least 6 characters"));
        }
        match &password {
            Some(p) => self
                .inner
                .secrets
                .set(secrets::PERMANENT_PASSWORD, p)
                .map_err(BackendError::internal)?,
            None => self.inner.secrets.delete(secrets::PERMANENT_PASSWORD),
        }
        self.inner.host.set_permanent_password(password);
        self.inner.emit_state();
        Ok(())
    }

    async fn test_relay(&self, url: String) -> BackendResult<RelayTest> {
        let check = engine::relay::check(url.trim()).await;
        Ok(RelayTest {
            ok: check.ok,
            latency_ms: check.latency_ms,
            error: check.error,
        })
    }

    async fn request_permission(&self, kind: PermissionKind) -> BackendResult<()> {
        rc_media::request_permission(media_kind(kind));
        self.inner.watch_permission(kind);
        Ok(())
    }

    async fn open_permission_settings(&self, kind: PermissionKind) -> BackendResult<()> {
        rc_media::open_permission_settings(media_kind(kind));
        self.inner.watch_permission(kind);
        Ok(())
    }

    async fn list_devices(&self) -> BackendResult<Vec<SavedDevice>> {
        Ok(self.inner.st.lock().devices.clone())
    }

    async fn save_device(&self, request: SaveDeviceRequest) -> BackendResult<SavedDevice> {
        let id = rc_proto::id::normalize_id(&request.id)
            .ok_or_else(|| BackendError::invalid_id("This ID is not valid"))?;
        let group = request
            .normalized_group()
            .map_err(BackendError::invalid_argument)?;
        let account = secrets::device_account(&id);
        let has_password = match &request.password {
            Some(Some(pw)) if !pw.is_empty() => {
                self.inner
                    .secrets
                    .set(&account, pw)
                    .map_err(BackendError::internal)?;
                Some(true)
            }
            Some(_) => {
                self.inner.secrets.delete(&account);
                Some(false)
            }
            None => None,
        };
        let device = {
            let mut st = self.inner.st.lock();
            let idx = match st.devices.iter().position(|d| d.id == id) {
                Some(i) => i,
                None => {
                    st.devices.push(SavedDevice {
                        id: id.clone(),
                        name: rc_proto::id::format_id(&id),
                        os: None,
                        last_connected: None,
                        has_password: false,
                        fingerprint: self.inner.known_hosts.fingerprint(&id),
                        pinned: false,
                        group: None,
                        macs: Vec::new(),
                    });
                    st.devices.len() - 1
                }
            };
            let d = &mut st.devices[idx];
            if let Some(name) = request
                .name
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
            {
                d.name = name.chars().take(64).collect();
            }
            if let Some(h) = has_password {
                d.has_password = h;
            }
            if let Some(p) = request.pinned {
                d.pinned = p;
            }
            if let Some(g) = group {
                d.group = g;
            }
            d.clone()
        };
        self.inner.save_devices();
        Ok(device)
    }

    async fn remove_device(&self, id: String) -> BackendResult<()> {
        let removed = {
            let mut st = self.inner.st.lock();
            let before = st.devices.len();
            st.devices.retain(|d| d.id != id);
            before != st.devices.len()
        };
        if !removed {
            return Err(BackendError::not_found("This device is not in the list"));
        }
        self.inner.secrets.delete(&secrets::device_account(&id));
        self.inner.known_hosts.forget(&id);
        self.inner.save_devices();
        Ok(())
    }

    async fn presence(&self, ids: Vec<String>) -> BackendResult<HashMap<String, Presence>> {
        let ids: Vec<String> = ids
            .into_iter()
            .filter_map(|i| rc_proto::id::normalize_id(&i))
            .collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let found = engine::relay::presence(&self.inner.relay_url(), &ids)
            .await
            .map_err(|e| BackendError::offline(e.to_string()))?;
        Ok(found
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    Presence {
                        online: v.online,
                        last_seen: v.last_seen,
                    },
                )
            })
            .collect())
    }

    async fn list_history(&self) -> BackendResult<Vec<HistoryEntry>> {
        Ok(self.inner.history.lock().entries())
    }

    async fn clear_history(&self) -> BackendResult<()> {
        self.inner.history(|h| {
            h.clear();
            true
        });
        Ok(())
    }

    async fn wake_device(&self, id: String) -> BackendResult<()> {
        let id = rc_proto::id::normalize_id(&id)
            .ok_or_else(|| BackendError::invalid_id("This ID is not valid"))?;
        let saved = self
            .inner
            .st
            .lock()
            .devices
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.macs.clone())
            .ok_or_else(|| BackendError::not_found("This device is not in the list"))?;
        let macs = wake_macs(&saved)?;
        let sent = engine::wake::send(&macs)
            .await
            .map_err(|e| BackendError::offline(format!("The wake-up could not be sent: {e}")))?;
        tracing::info!(device = %id, macs = macs.len(), packets = sent, "wake-up sent");
        Ok(())
    }

    async fn connect(
        &self,
        id: String,
        password: Option<String>,
        remember: bool,
    ) -> BackendResult<String> {
        let id = rc_proto::id::normalize_id(&id)
            .ok_or_else(|| BackendError::invalid_id("This ID is not valid"))?;
        let own = self.inner.host.device_id();
        if id == own {
            return Err(BackendError::invalid_id("This is the ID of this computer"));
        }
        if self.inner.host.relay_status().status == engine::RelayState::Offline {
            return Err(BackendError::offline("Not connected to the internet"));
        }
        let password = password.filter(|p| !p.is_empty());
        let (settings, saved) = {
            let st = self.inner.st.lock();
            (
                st.settings.clone(),
                st.devices.iter().find(|d| d.id == id).cloned(),
            )
        };
        let stored = match (&password, &saved) {
            (None, Some(d)) if d.has_password => {
                self.inner.secrets.get(&secrets::device_account(&id))
            }
            _ => None,
        };
        let mut opts = engine::ViewerOptions::new(&self.inner.relay_url(), &id);
        opts.password = password.clone().or(stored);
        opts.name = settings.device_name.clone();
        opts.own_device_id = Some(own);
        opts.known_hosts = self.inner.known_hosts.clone();
        opts.direct = settings.direct_connections;
        // The bench's host runs on this Mac and offers 127.0.0.1 (no local network permission needed).
        opts.allow_loopback = cfg!(feature = "bench");
        opts.clipboard_sync = settings.sync_clipboard;
        opts.quality = convert(&settings.default_quality)?;
        opts.max_fps = settings.max_fps;
        let session = engine::ViewerSession::connect(opts, engine::Platform::system());
        let session_id = session.session_id().to_string();
        let name = saved
            .map(|d| d.name)
            .unwrap_or_else(|| rc_proto::id::format_id(&id));
        self.inner.history(|h| {
            h.outgoing_started(&session_id, &id, &name, now_ms());
            true
        });
        self.inner.st.lock().viewers.insert(
            session_id.clone(),
            Viewer {
                session,
                device_id: id,
                name,
                sink: Arc::new(Mutex::new(None)),
                remember: if remember { password } else { None },
                os: None,
                macs: Vec::new(),
                recorded: false,
            },
        );
        self.inner.attach_internal(&session_id)?;
        self.inner.emit_state();
        Ok(session_id)
    }

    async fn session_attach(
        &self,
        session_id: String,
        sink: SessionSink,
    ) -> BackendResult<SessionSnapshot> {
        {
            let st = self.inner.st.lock();
            let v = st
                .viewers
                .get(&session_id)
                .ok_or_else(|| BackendError::not_found("This session does not exist"))?;
            *v.sink.lock() = Some(sink);
        }
        let snapshot = self.inner.attach_internal(&session_id)?;
        if snapshot.status == engine::SessionStatus::Connected {
            self.inner.record_connected(&session_id);
        }
        Ok(SessionSnapshot {
            session_id: snapshot.session_id.clone(),
            device_id: snapshot.device_id.clone(),
            status: convert(&snapshot.status)?,
            sas: snapshot.sas.clone(),
            host: snapshot.host.as_ref().map(convert).transpose()?,
            video: snapshot.video.as_ref().map(convert).transpose()?,
            code: snapshot.code.as_ref().map(convert).transpose()?,
            reason: snapshot.reason.clone(),
        })
    }

    async fn session_input(
        &self,
        session_id: String,
        events: Vec<InputEvent>,
    ) -> BackendResult<()> {
        let events: Vec<engine::InputEvent> = convert(&events)?;
        self.inner.viewer(&session_id)?.input(events);
        Ok(())
    }

    async fn save_screenshot(&self, session_id: String, png: String) -> BackendResult<String> {
        let host = self
            .inner
            .st
            .lock()
            .viewers
            .get(&session_id)
            .map(|v| v.name.clone())
            .ok_or_else(|| BackendError::not_found("This session has ended"))?;
        let png = decode_png(&png)?;
        let path = tokio::task::spawn_blocking(move || {
            engine::screenshot::save(&engine::screenshot::default_dir(), &host, &png)
        })
        .await
        .map_err(|e| BackendError::internal(e.to_string()))?
        .map_err(|e| BackendError::internal(e.to_string()))?;
        Ok(path.to_string_lossy().into_owned())
    }

    async fn session_command(
        &self,
        session_id: String,
        command: SessionCommand,
    ) -> BackendResult<()> {
        let session = self.inner.viewer(&session_id)?;
        if matches!(command, SessionCommand::Disconnect) {
            let closed =
                session.is_ended() || session.snapshot().status == engine::SessionStatus::Closed;
            if closed {
                let removed = self.inner.st.lock().viewers.remove(&session_id);
                if let Some(v) = removed {
                    v.session.detach();
                    v.session.disconnect();
                }
            } else {
                session.disconnect();
            }
            // A session that waits to reconnect ends without a closed status.
            self.inner.history(|h| {
                h.outgoing_status(
                    &session_id,
                    SessionStatus::Closed,
                    Some(CloseCode::ClosedByMe),
                    now_ms(),
                )
            });
            self.inner.emit_state();
            return Ok(());
        }
        session.command(convert(&command)?);
        Ok(())
    }

    async fn session_retry_with_password(
        &self,
        session_id: String,
        password: String,
        remember: bool,
    ) -> BackendResult<()> {
        let session = self.inner.viewer(&session_id)?;
        if let Some(v) = self.inner.st.lock().viewers.get_mut(&session_id) {
            v.remember = remember.then(|| password.clone());
            v.recorded = false;
        }
        session.retry_with_password(password);
        Ok(())
    }

    async fn accept_host_key_change(&self, session_id: String) -> BackendResult<()> {
        self.inner.viewer(&session_id)?.accept_host_key_change();
        Ok(())
    }

    async fn incoming_get(&self, request_id: String) -> BackendResult<IncomingRequest> {
        let req = self
            .inner
            .host
            .incoming(&request_id)
            .ok_or_else(|| BackendError::not_found("This request is no longer available"))?;
        let mut out: IncomingRequest = convert(&req)?;
        out.viewer_name = safe_display_name(&out.viewer_name);
        out.fingerprint = Some(req.viewer_fingerprint.clone());
        out.known = req.known_device;
        Ok(out)
    }

    async fn incoming_respond(
        &self,
        request_id: String,
        accept: bool,
        permissions: Option<Permissions>,
    ) -> BackendResult<()> {
        if self
            .inner
            .host
            .respond(&request_id, accept, permissions.map(engine_permissions))
        {
            Ok(())
        } else {
            Err(BackendError::not_found(
                "This request is no longer available",
            ))
        }
    }

    async fn host_session_update(
        &self,
        session_id: String,
        permissions: Permissions,
    ) -> BackendResult<()> {
        if self
            .inner
            .host
            .set_permissions(&session_id, engine_permissions(permissions))
        {
            Ok(())
        } else {
            Err(BackendError::not_found("This session has ended"))
        }
    }

    async fn host_session_disconnect(&self, session_id: String) -> BackendResult<()> {
        if self.inner.host.disconnect(&session_id) {
            Ok(())
        } else {
            Err(BackendError::not_found("This session has ended"))
        }
    }

    async fn host_chat(&self, session_id: String, text: String) -> BackendResult<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(BackendError::invalid_argument("The message is empty"));
        }
        if self.inner.host.chat(&session_id, text) {
            Ok(())
        } else {
            Err(BackendError::not_found("This session has ended"))
        }
    }

    async fn second_factor_setup(&self) -> BackendResult<SecondFactorSetup> {
        let account = {
            let name = self.inner.st.lock().settings.device_name.clone();
            format!(
                "{name} ({})",
                rc_proto::id::format_id(&self.inner.host.device_id())
            )
        };
        let (secret, shown) = crate::second_factor::setup(&account)?;
        *self.inner.pending_second_factor.lock() = Some(secret);
        Ok(shown)
    }

    async fn second_factor_enable(&self, code: String) -> BackendResult<()> {
        let pending = self.inner.pending_second_factor.lock().clone();
        crate::second_factor::confirm(pending.as_deref(), &code)?;
        let secret = pending.expect("confirmed above");
        self.inner
            .secrets
            .set(
                secrets::SECOND_FACTOR,
                &crate::second_factor::encode(&secret),
            )
            .map_err(BackendError::internal)?;
        *self.inner.pending_second_factor.lock() = None;
        self.inner.apply_host_config();
        self.inner.emit_state();
        Ok(())
    }

    async fn second_factor_disable(&self) -> BackendResult<()> {
        self.inner.secrets.delete(secrets::SECOND_FACTOR);
        self.inner.apply_host_config();
        self.inner.emit_state();
        Ok(())
    }

    async fn forget_trusted_devices(&self) -> BackendResult<()> {
        self.inner.host.forget_trusted_devices();
        self.inner.emit_state();
        Ok(())
    }

    async fn list_approved_devices(&self) -> BackendResult<Vec<ApprovedDevice>> {
        convert(&self.inner.host.approved_devices())
    }

    async fn forget_approved_device(&self, fingerprint: String) -> BackendResult<()> {
        if self.inner.host.forget_approved_device(&fingerprint) {
            self.inner.emit_state();
            Ok(())
        } else {
            Err(BackendError::not_found("This device is not in the list"))
        }
    }

    async fn allow_keep_awake(&self, on: bool, language: Language) -> BackendResult<()> {
        let inner = self.inner.clone();
        let prompt = match language {
            Language::De => {
                "RemoteControl möchte verhindern, dass dieser Mac beim Zuklappen in den Ruhezustand geht."
            }
            _ => "RemoteControl wants to keep this Mac awake while its lid is closed.",
        };
        tokio::task::spawn_blocking(move || inner.keep_awake.allow(on, prompt))
            .await
            .map_err(|e| BackendError::internal(e.to_string()))?
            .map_err(login_screen::to_backend)
    }

    async fn set_login_screen(&self, on: bool, language: Language) -> BackendResult<()> {
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || match on {
            true => inner.login_screen.enable(&inner.host, language),
            false => inner.login_screen.disable(language),
        })
        .await
        .map_err(|e| BackendError::internal(e.to_string()))??;
        self.inner.apply_host_config();
        self.inner.emit_state();
        Ok(())
    }

    async fn shutdown(&self) {
        let viewers: Vec<engine::ViewerSession> = self
            .inner
            .st
            .lock()
            .viewers
            .drain()
            .map(|(_, v)| v.session)
            .collect();
        for v in &viewers {
            v.disconnect();
        }
        // Viewer sessions end quickly; waiting for them lets a running recording write its last file.
        let viewers_ended = async {
            for v in &viewers {
                v.wait_ended().await;
            }
        };
        let is =
            |flag: &std::sync::atomic::AtomicBool| flag.load(std::sync::atomic::Ordering::Relaxed);
        let hands_over = login_screen::is_on() && !is(&crate::QUIT);
        // With the lid closed, the computer would be asleep before the next host is there.
        let stay = hands_over || is(&crate::RESTARTING);
        let _ = tokio::time::timeout(Duration::from_secs(4), async {
            let host = async {
                if hands_over {
                    self.inner.host.hand_over().await;
                } else {
                    self.inner.host.shutdown().await;
                }
            };
            let inner = self.inner.clone();
            let awake = tokio::task::spawn_blocking(move || inner.keep_awake.stop(stay));
            let _ = tokio::join!(host, viewers_ended, awake);
        })
        .await;
        if !stay && login_screen::is_on() {
            self.inner.login_screen.app_quit(&self.inner.host);
        }
        self.inner.history.lock().finish_open(now_ms());
    }
}

/// A screenshot from the session window: base64 of a PNG.
pub(crate) fn decode_png(png: &str) -> BackendResult<Vec<u8>> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png)
        .map_err(|_| BackendError::invalid_argument("Not a PNG image"))?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.len() > engine::screenshot::MAX_BYTES {
        return Err(BackendError::invalid_argument("Not a PNG image"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_authenticator_secret_disables_the_permanent_password() {
        let pw = || Some("hunter2-long".to_string());
        let key = vec![7u8; 20];
        let stored = crate::second_factor::encode(&key);
        assert_eq!(unattended(pw(), Ok(None)), (pw(), None));
        assert_eq!(unattended(pw(), Ok(Some(stored))), (pw(), Some(key)));
        assert_eq!(unattended(pw(), Ok(Some("!!".into()))), (None, None));
        assert_eq!(unattended(pw(), Err("denied".into())), (None, None));
    }

    #[test]
    fn screenshots_must_be_png() {
        assert_eq!(decode_png("iVBORw0KGgoAAA==").unwrap().len(), 10);
        for bad in ["R0lGODlh", "not base64!", ""] {
            assert_eq!(
                decode_png(bad).unwrap_err().code,
                BackendError::INVALID_ARGUMENT
            );
        }
    }

    #[test]
    fn saved_devices_keep_their_macs_and_old_files_still_load() {
        let dir = std::env::temp_dir().join(format!("rc-devices-{}", std::process::id()));
        let path = dir.join(DEVICES_FILE);
        let device = SavedDevice {
            id: "482913675".into(),
            name: "Studio".into(),
            os: Some(Os::Macos),
            last_connected: Some(1),
            has_password: false,
            fingerprint: None,
            pinned: true,
            group: Some("Office".into()),
            macs: vec!["00:00:5e:00:53:01".into(), "00:00:5e:00:53:02".into()],
        };
        write_json(&path, &vec![device.clone()]);
        assert_eq!(read_json::<Vec<SavedDevice>>(&path), Some(vec![device]));

        let before_wake_on_lan = r#"[{"id":"482913675","name":"Studio","os":"macos","lastConnected":1,
            "hasPassword":false,"fingerprint":null,"pinned":false}]"#;
        std::fs::write(&path, before_wake_on_lan).unwrap();
        let old: Vec<SavedDevice> = read_json(&path).unwrap();
        assert_eq!(old[0].name, "Studio");
        assert!(old[0].macs.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn waking_needs_a_known_address() {
        let macs = wake_macs(&[
            "00:00:5E:00:53:01".into(),
            "not a mac".into(),
            "00:00:00:00:00:00".into(),
        ])
        .unwrap();
        assert_eq!(macs, vec![[0x00, 0x00, 0x5e, 0x00, 0x53, 0x01]]);
        let err = wake_macs(&[]).unwrap_err();
        assert_eq!(err.code, BackendError::UNSUPPORTED);
        assert!(err.message.contains("awake"));
    }
}
