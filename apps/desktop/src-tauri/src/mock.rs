//! A self-contained simulated engine so the whole app can be used and tested without a network or a peer.

pub mod cursor;
pub mod files;
pub mod scene;
mod session;
pub mod store;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use rand::Rng;
use tauri::async_runtime::JoinHandle;

use crate::backend::{AppEvent, Backend, BackendError, BackendResult, SessionSink, Shell};
use crate::history::{self, History, HistoryEntry, IncomingSession};
use crate::types::*;
use session::{HostProfile, Session, SessionConfig};
use store::{Persisted, SEEDS, Store, fake_fingerprint, fake_macs, seed_history};

/// How long a simulated computer takes to wake up.
const WAKE_DELAY_MS: u64 = 8_000;

pub(crate) fn spawn<F: Future<Output = ()> + Send + 'static>(future: F) -> JoinHandle<()> {
    tauri::async_runtime::spawn(future)
}

pub(crate) fn cursor_image() -> &'static cursor::CursorImage {
    static CURSOR: OnceLock<cursor::CursorImage> = OnceLock::new();
    CURSOR.get_or_init(cursor::arrow)
}

fn sleep(ms: u64) -> tokio::time::Sleep {
    tokio::time::sleep(Duration::from_millis(ms))
}

fn valid_relay_url(url: &str) -> bool {
    let url = url.trim();
    ["ws://", "wss://"]
        .iter()
        .any(|p| url.len() > p.len() && url.to_ascii_lowercase().starts_with(p))
}

fn hostname() -> String {
    let name = gethostname::gethostname().to_string_lossy().into_owned();
    let name = name.trim_end_matches(".local").trim();
    if name.is_empty() {
        "This Computer".into()
    } else {
        name.to_string()
    }
}

struct PendingIncoming {
    request: IncomingRequest,
    timeout: JoinHandle<()>,
}

struct State {
    data: Persisted,
    otp: Option<String>,
    relay_status: RelayStatus,
    relay_error: Option<String>,
    relay_generation: u64,
    relay_forced_offline: bool,
    permissions: SystemPermissions,
    sessions: HashMap<String, Arc<Session>>,
    incoming: HashMap<String, PendingIncoming>,
    host_sessions: Vec<HostSession>,
    host_tasks: HashMap<String, Vec<JoinHandle<()>>>,
    accepted_host_keys: HashSet<String>,
    host_replies: usize,
    pending_second_factor: Option<Vec<u8>>,
    approved: Vec<ApprovedDevice>,
    /// Devices sent a wake-up, with when.
    woken: HashMap<String, u64>,
    login_screen: LoginScreen,
}

pub(crate) struct Inner {
    shell: Arc<dyn Shell>,
    store: Store,
    hostname: String,
    persist_lock: Mutex<()>,
    st: Mutex<State>,
    history: Mutex<History>,
}

/// The simulated backend. What a connection does depends on the last digit of the target id (see `session.rs`).
pub struct MockBackend {
    inner: Arc<Inner>,
}

impl MockBackend {
    /// `data_dir`: where settings and the address book are kept (`None` keeps everything in memory).
    pub fn new(shell: Arc<dyn Shell>, data_dir: Option<PathBuf>) -> Self {
        let history_path = data_dir.as_ref().map(|d| d.join(history::HISTORY_FILE));
        let seed = !history_path.as_ref().is_some_and(|p| p.exists());
        let mut history = History::load(history_path);
        if seed {
            for entry in seed_history(now_ms()) {
                history.insert(entry);
            }
        }
        let store = Store::new(data_dir);
        let data = store.load();
        let otp = data
            .settings
            .one_time_password
            .then(rc_proto::id::generate_one_time_password);
        let permissions = if cfg!(target_os = "macos") {
            SystemPermissions {
                screen_recording: PermissionState::Denied,
                accessibility: PermissionState::Unknown,
                accessibility_pane: AccessibilityPane::ProtectionOverride,
            }
        } else {
            SystemPermissions {
                screen_recording: PermissionState::NotNeeded,
                accessibility: PermissionState::NotNeeded,
                accessibility_pane: AccessibilityPane::ProtectionOverride,
            }
        };
        let inner = Arc::new(Inner {
            shell,
            store,
            hostname: hostname(),
            persist_lock: Mutex::new(()),
            st: Mutex::new(State {
                data,
                otp,
                relay_status: RelayStatus::Connecting,
                relay_error: None,
                relay_generation: 0,
                relay_forced_offline: false,
                permissions,
                sessions: HashMap::new(),
                incoming: HashMap::new(),
                host_sessions: Vec::new(),
                host_tasks: HashMap::new(),
                accepted_host_keys: HashSet::new(),
                host_replies: 0,
                pending_second_factor: None,
                approved: vec![ApprovedDevice {
                    fingerprint: "3B7C 19A0 E4D2 8F61".into(),
                    device_ids: vec!["204718593".into()],
                    name: "Daniel's MacBook Pro".into(),
                    approved_at: now_ms() - 3 * 24 * 3600 * 1000,
                }],
                woken: HashMap::new(),
                login_screen: LoginScreen::default(),
            }),
            history: Mutex::new(history),
        });
        inner.persist();
        inner.start_relay(false);
        Self { inner }
    }

    fn session(&self, session_id: &str) -> BackendResult<Arc<Session>> {
        self.inner
            .st
            .lock()
            .sessions
            .get(session_id)
            .cloned()
            .ok_or_else(|| BackendError::not_found("No such session"))
    }
}

impl Inner {
    fn persist(&self) {
        let _guard = self.persist_lock.lock();
        let data = self.st.lock().data.clone();
        self.store.save(&data);
    }

    fn build_app_state(&self) -> AppState {
        let (mut state, sessions, names) = {
            let st = self.st.lock();
            let settings = &st.data.settings;
            let custom = settings.relay_url.is_some();
            let state = AppState {
                device_id: st.data.device_id.clone(),
                device_name: if settings.device_name.trim().is_empty() {
                    self.hostname.clone()
                } else {
                    settings.device_name.trim().to_string()
                },
                version: env!("CARGO_PKG_VERSION").to_string(),
                os: Os::current(),
                relay: RelayInfo {
                    url: settings
                        .relay_url
                        .clone()
                        .unwrap_or_else(|| rc_proto::DEFAULT_RELAY.to_string()),
                    custom,
                    status: st.relay_status,
                    error: st.relay_error.clone(),
                },
                one_time_password: if settings.one_time_password {
                    st.otp.clone()
                } else {
                    None
                },
                permanent_password_set: st.data.permanent_password_set,
                permissions: st.permissions,
                host_sessions: st.host_sessions.clone(),
                viewer_sessions: Vec::new(),
                host_error: None,
                second_factor: st.data.second_factor.is_some(),
                trusted_devices: 0,
                login_screen: st.login_screen.clone(),
                keep_awake: KeepAwake {
                    state: match st.data.settings.keep_awake {
                        true => KeepAwakeState::On,
                        false => KeepAwakeState::Off,
                    },
                    has_lid: true,
                    error: None,
                },
            };
            let names: HashMap<String, String> = st
                .data
                .devices
                .iter()
                .map(|d| (d.id.clone(), d.name.clone()))
                .collect();
            (
                state,
                st.sessions.values().cloned().collect::<Vec<_>>(),
                names,
            )
        };
        let mut active: Vec<_> = sessions
            .into_iter()
            .filter(|s| s.status().is_active())
            .collect();
        active.sort_by_key(|s| s.created);
        state.viewer_sessions = active
            .iter()
            .map(|s| s.info(names.get(&s.device_id).cloned()))
            .collect();
        state
    }

    pub(crate) fn emit_app_state(&self) {
        let state = self.build_app_state();
        self.shell.emit(AppEvent::AppState(Box::new(state)));
    }

    pub(crate) fn history(&self, f: impl FnOnce(&mut History) -> bool) {
        if f(&mut self.history.lock()) {
            self.shell.emit(AppEvent::HistoryChanged);
        }
    }

    fn start_relay(self: &Arc<Self>, emit: bool) {
        let generation = {
            let mut st = self.st.lock();
            st.relay_generation += 1;
            st.relay_status = RelayStatus::Connecting;
            st.relay_error = None;
            st.relay_generation
        };
        if emit {
            self.emit_app_state();
        }
        let inner = self.clone();
        spawn(async move {
            sleep(1200).await;
            let resumed = {
                let mut st = inner.st.lock();
                if st.relay_generation != generation {
                    return;
                }
                let url = st.data.settings.relay_url.clone();
                if st.relay_forced_offline {
                    st.relay_status = RelayStatus::Offline;
                    st.relay_error = Some("No internet connection".into());
                    Vec::new()
                } else if url.as_deref().is_some_and(|u| !valid_relay_url(u)) {
                    st.relay_status = RelayStatus::Error;
                    st.relay_error = Some("Invalid relay URL".into());
                    Vec::new()
                } else {
                    st.relay_status = RelayStatus::Online;
                    st.relay_error = None;
                    st.sessions.values().cloned().collect()
                }
            };
            for s in resumed {
                s.resume_after_relay();
            }
            inner.emit_app_state();
        });
    }

    fn relay_offline(self: &Arc<Self>) {
        let sessions: Vec<_> = {
            let mut st = self.st.lock();
            st.relay_forced_offline = true;
            st.relay_generation += 1;
            st.relay_status = RelayStatus::Offline;
            st.relay_error = Some("No internet connection".into());
            st.sessions.values().cloned().collect()
        };
        for s in sessions {
            s.pause_for_relay();
        }
        self.emit_app_state();
    }

    pub(crate) fn host_key_accepted(&self, device_id: &str) -> bool {
        let st = self.st.lock();
        st.accepted_host_keys.contains(device_id)
            || st.data.devices.iter().any(|d| {
                d.id == device_id
                    && d.fingerprint.as_deref() == Some(fake_fingerprint(device_id, 1).as_str())
            })
    }

    pub(crate) fn record_connection(
        &self,
        device_id: &str,
        profile: &HostProfile,
        fingerprint: &str,
        remember_password: bool,
    ) {
        {
            let mut st = self.st.lock();
            let now = now_ms();
            match st.data.devices.iter_mut().find(|d| d.id == device_id) {
                Some(d) => {
                    if d.name == rc_proto::id::format_id(device_id) {
                        d.name = profile.name.clone();
                    }
                    d.os = Some(profile.os);
                    d.last_connected = Some(now);
                    d.fingerprint = Some(fingerprint.to_string());
                    d.has_password |= remember_password;
                    d.macs = fake_macs(device_id);
                }
                None => st.data.devices.push(SavedDevice {
                    id: device_id.to_string(),
                    name: profile.name.clone(),
                    os: Some(profile.os),
                    last_connected: Some(now),
                    has_password: remember_password,
                    fingerprint: Some(fingerprint.to_string()),
                    pinned: false,
                    group: None,
                    macs: fake_macs(device_id),
                }),
            }
        }
        self.persist();
    }

    fn profile_for(device_id: &str) -> HostProfile {
        if let Some(seed) = SEEDS.iter().find(|s| s.id == device_id) {
            return HostProfile {
                name: seed.name.into(),
                os: seed.os,
                hostname: seed.hostname.into(),
            };
        }
        let digit = device_id
            .bytes()
            .last()
            .map(|b| b.wrapping_sub(b'0'))
            .unwrap_or(0);
        let tail = &device_id[device_id.len().saturating_sub(4)..];
        match digit % 3 {
            0 => HostProfile {
                name: "MacBook Pro".into(),
                os: Os::Macos,
                hostname: format!("macbook-pro-{tail}.local"),
            },
            1 => HostProfile {
                name: "Windows PC".into(),
                os: Os::Windows,
                hostname: format!("DESKTOP-{tail}"),
            },
            _ => HostProfile {
                name: "Ubuntu Desktop".into(),
                os: Os::Linux,
                hostname: format!("ubuntu-{tail}"),
            },
        }
    }

    fn create_incoming(self: &Arc<Self>) -> BackendResult<()> {
        let request_id = rc_proto::id::generate_sid();
        let request = {
            let st = self.st.lock();
            if st.data.settings.accept_incoming == AcceptIncoming::Off {
                return Ok(());
            }
            IncomingRequest {
                request_id: request_id.clone(),
                viewer_name: "Daniel's MacBook Pro".into(),
                viewer_os: Os::Macos,
                viewer_device_id: Some(rc_proto::id::generate_id()),
                sas: format!("{:06}", rand::thread_rng().gen_range(0..1_000_000)),
                permissions: st.data.settings.default_permissions,
                fingerprint: None,
                known: false,
            }
        };
        let inner = self.clone();
        let id = request_id.clone();
        let timeout = spawn(async move {
            sleep(30_000).await;
            if inner.st.lock().incoming.remove(&id).is_some() {
                inner
                    .shell
                    .emit(AppEvent::IncomingCancelled { request_id: id });
            }
        });
        self.st
            .lock()
            .incoming
            .insert(request_id.clone(), PendingIncoming { request, timeout });
        self.shell.emit(AppEvent::IncomingRequest { request_id });
        Ok(())
    }

    fn add_host_session(
        self: &Arc<Self>,
        viewer_name: String,
        viewer_os: Os,
        viewer_device_id: Option<String>,
        permissions: Permissions,
    ) -> String {
        let session_id = rc_proto::id::generate_sid();
        let started_at = now_ms();
        let direct = {
            let mut st = self.st.lock();
            st.host_sessions.push(HostSession {
                session_id: session_id.clone(),
                viewer_name: viewer_name.clone(),
                viewer_os,
                viewer_device_id: viewer_device_id.clone(),
                started_at,
                auth_mode: AuthMode::Approved,
                permissions,
                path: PathKind::Relay,
            });
            st.data.settings.direct_connections
        };
        self.history(|h| {
            let fingerprint =
                fake_fingerprint(viewer_device_id.as_deref().unwrap_or(&session_id), 7);
            h.incoming_started(IncomingSession {
                id: session_id.clone(),
                name: viewer_name,
                os: Some(viewer_os),
                device_id: viewer_device_id,
                known_device: false,
                fingerprint,
                auth_mode: AuthMode::Approved,
                started_at,
            });
            true
        });
        self.emit_app_state();

        let mut tasks = Vec::new();
        let inner = self.clone();
        let sid = session_id.clone();
        tasks.push(spawn(async move {
            sleep(2000).await;
            if inner
                .st
                .lock()
                .host_sessions
                .iter()
                .any(|h| h.session_id == sid)
            {
                inner.shell.emit(AppEvent::HostChat(HostChatEvent {
                    session_id: sid,
                    from: ChatFrom::Peer,
                    text: "Hi! I'm connected now.".into(),
                    ts: now_ms(),
                }));
            }
        }));
        if direct {
            let inner = self.clone();
            let sid = session_id.clone();
            tasks.push(spawn(async move {
                sleep(3000).await;
                let changed = {
                    let mut st = inner.st.lock();
                    match st.host_sessions.iter_mut().find(|h| h.session_id == sid) {
                        Some(h) => {
                            h.path = PathKind::Lan;
                            true
                        }
                        None => false,
                    }
                };
                if changed {
                    inner.emit_app_state();
                }
            }));
        }
        self.st.lock().host_tasks.insert(session_id.clone(), tasks);
        session_id
    }

    fn simulate_host_file(self: &Arc<Self>) -> BackendResult<()> {
        let session_id = self
            .st
            .lock()
            .host_sessions
            .first()
            .map(|h| h.session_id.clone())
            .ok_or_else(|| BackendError::not_found("Nobody is connected to this computer"))?;
        let dir = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_default();
        let name = "Quarterly report.pdf".to_string();
        let mut transfer = FileTransfer {
            id: rand::thread_rng().gen_range(1000..100_000),
            name: name.clone(),
            size: 3 * 1024 * 1024 + 420 * 1024,
            transferred: 0,
            direction: TransferDirection::Download,
            status: TransferStatus::Active,
            path: Some(dir.join(name).to_string_lossy().into_owned()),
            error: None,
        };
        let inner = self.clone();
        spawn(async move {
            for step in 0..=10u64 {
                transfer.transferred = transfer.size * step / 10;
                if step == 10 {
                    transfer.status = TransferStatus::Done;
                }
                inner.shell.emit(AppEvent::HostFile(HostFileEvent {
                    session_id: session_id.clone(),
                    transfer: transfer.clone(),
                }));
                sleep(200).await;
            }
        });
        Ok(())
    }
}

#[async_trait]
impl Backend for MockBackend {
    async fn app_state(&self) -> BackendResult<AppState> {
        Ok(self.inner.build_app_state())
    }

    async fn get_settings(&self) -> BackendResult<Settings> {
        Ok(self.inner.st.lock().data.settings.clone())
    }

    async fn update_settings(&self, patch: SettingsPatch) -> BackendResult<Settings> {
        if let Some(name) = &patch.device_name
            && name.chars().count() > 64
        {
            return Err(BackendError::invalid_argument(
                "The device name is too long",
            ));
        }
        let (settings, relay_changed) = {
            let mut st = self.inner.st.lock();
            let s = &mut st.data.settings;
            let old_relay = s.relay_url.clone();
            if let Some(v) = patch.device_name {
                s.device_name = v.trim().to_string();
            }
            if let Some(v) = patch.relay_url {
                s.relay_url = v.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
            }
            if let Some(v) = patch.launch_at_login {
                s.launch_at_login = v;
            }
            if let Some(v) = patch.keep_awake {
                s.keep_awake = v;
            }
            if let Some(v) = patch.accept_incoming {
                s.accept_incoming = v;
            }
            if let Some(v) = patch.one_time_password {
                s.one_time_password = v;
            }
            if let Some(v) = patch.direct_connections {
                s.direct_connections = v;
            }
            if let Some(v) = patch.default_quality {
                s.default_quality = v;
            }
            if let Some(v) = patch.max_fps {
                s.max_fps = v.min(240);
            }
            if let Some(v) = patch.default_permissions {
                s.default_permissions = v;
            }
            if let Some(v) = patch.sync_clipboard {
                s.sync_clipboard = v;
            }
            if let Some(v) = patch.theme {
                s.theme = v;
            }
            if let Some(v) = patch.language {
                s.language = v;
            }
            if let Some(v) = patch.auto_update {
                s.auto_update = v;
            }
            let settings = s.clone();
            let relay_changed = settings.relay_url != old_relay;
            if settings.one_time_password && st.otp.is_none() {
                st.otp = Some(rc_proto::id::generate_one_time_password());
            }
            (settings, relay_changed)
        };
        self.inner.persist();
        if relay_changed && !self.inner.st.lock().relay_forced_offline {
            self.inner.start_relay(true);
        } else {
            self.inner.emit_app_state();
        }
        Ok(settings)
    }

    async fn refresh_one_time_password(&self) -> BackendResult<String> {
        let otp = {
            let mut st = self.inner.st.lock();
            if !st.data.settings.one_time_password {
                return Err(BackendError::invalid_argument(
                    "The one-time password is turned off",
                ));
            }
            let otp = rc_proto::id::generate_one_time_password();
            st.otp = Some(otp.clone());
            otp
        };
        self.inner.emit_app_state();
        Ok(otp)
    }

    async fn set_permanent_password(&self, password: Option<String>) -> BackendResult<()> {
        let password = password
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        if let Some(p) = &password
            && p.chars().count() < 6
        {
            return Err(BackendError::invalid_argument("Use at least 6 characters"));
        }
        self.inner.st.lock().data.permanent_password_set = password.is_some();
        self.inner.persist();
        self.inner.emit_app_state();
        Ok(())
    }

    async fn test_relay(&self, url: String) -> BackendResult<RelayTest> {
        sleep(300).await;
        if valid_relay_url(&url) {
            Ok(RelayTest {
                ok: true,
                latency_ms: Some(rand::thread_rng().gen_range(18..=60)),
                error: None,
            })
        } else {
            Ok(RelayTest {
                ok: false,
                latency_ms: None,
                error: Some("Invalid relay URL. Use ws:// or wss://".into()),
            })
        }
    }

    async fn request_permission(&self, kind: PermissionKind) -> BackendResult<()> {
        let current = {
            let st = self.inner.st.lock();
            match kind {
                PermissionKind::ScreenRecording => st.permissions.screen_recording,
                PermissionKind::Accessibility => st.permissions.accessibility,
            }
        };
        if matches!(
            current,
            PermissionState::Granted | PermissionState::NotNeeded
        ) {
            return Ok(());
        }
        let inner = self.inner.clone();
        spawn(async move {
            sleep(1500).await;
            {
                let mut st = inner.st.lock();
                match kind {
                    PermissionKind::ScreenRecording => {
                        st.permissions.screen_recording = PermissionState::Granted
                    }
                    PermissionKind::Accessibility => {
                        st.permissions.accessibility = PermissionState::Granted
                    }
                }
            }
            inner.emit_app_state();
        });
        Ok(())
    }

    async fn open_permission_settings(&self, kind: PermissionKind) -> BackendResult<()> {
        #[cfg(target_os = "macos")]
        {
            let pane = match kind {
                PermissionKind::ScreenRecording => "Privacy_ScreenCapture",
                PermissionKind::Accessibility => "Privacy_Accessibility",
            };
            let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
            std::process::Command::new("open")
                .arg(url)
                .spawn()
                .map(drop)
                .map_err(|e| BackendError::internal(format!("Could not open System Settings: {e}")))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = kind;
            Ok(())
        }
    }

    async fn list_devices(&self) -> BackendResult<Vec<SavedDevice>> {
        let mut devices = self.inner.st.lock().data.devices.clone();
        devices.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.last_connected.cmp(&a.last_connected))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(devices)
    }

    async fn save_device(&self, request: SaveDeviceRequest) -> BackendResult<SavedDevice> {
        let id = rc_proto::id::normalize_id(&request.id)
            .ok_or_else(|| BackendError::invalid_id("This is not a valid ID"))?;
        let group = request
            .normalized_group()
            .map_err(BackendError::invalid_argument)?;
        let name = request
            .name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        if name.as_ref().is_some_and(|n| n.chars().count() > 64) {
            return Err(BackendError::invalid_argument("The name is too long"));
        }
        let device = {
            let mut st = self.inner.st.lock();
            let index = match st.data.devices.iter().position(|d| d.id == id) {
                Some(i) => i,
                None => {
                    st.data.devices.push(SavedDevice {
                        id: id.clone(),
                        name: rc_proto::id::format_id(&id),
                        os: None,
                        last_connected: None,
                        has_password: false,
                        fingerprint: None,
                        pinned: false,
                        group: None,
                        macs: Vec::new(),
                    });
                    st.data.devices.len() - 1
                }
            };
            let d = &mut st.data.devices[index];
            if let Some(name) = name {
                d.name = name;
            }
            if let Some(password) = request.password {
                d.has_password = password.is_some_and(|p| !p.is_empty());
            }
            if let Some(pinned) = request.pinned {
                d.pinned = pinned;
            }
            if let Some(group) = group {
                d.group = group;
            }
            d.clone()
        };
        self.inner.persist();
        Ok(device)
    }

    async fn remove_device(&self, id: String) -> BackendResult<()> {
        let id = rc_proto::id::normalize_id(&id)
            .ok_or_else(|| BackendError::invalid_id("This is not a valid ID"))?;
        let removed = {
            let mut st = self.inner.st.lock();
            let before = st.data.devices.len();
            st.data.devices.retain(|d| d.id != id);
            st.data.devices.len() != before
        };
        if !removed {
            return Err(BackendError::not_found(
                "This device is not in the address book",
            ));
        }
        self.inner.persist();
        Ok(())
    }

    async fn presence(&self, ids: Vec<String>) -> BackendResult<HashMap<String, Presence>> {
        let now = now_ms();
        let woken = self.inner.st.lock().woken.clone();
        let awake = |id: &str| woken.get(id).is_some_and(|t| now >= t + WAKE_DELAY_MS);
        Ok(ids
            .into_iter()
            .map(|raw| {
                let presence = match rc_proto::id::normalize_id(&raw) {
                    Some(id) if id.ends_with('0') && !awake(&id) => {
                        let hours = 2 + id.bytes().map(|b| b as u64).sum::<u64>() % 20;
                        Presence {
                            online: false,
                            last_seen: Some(now - hours * 3_600_000),
                        }
                    }
                    Some(_) => Presence {
                        online: true,
                        last_seen: Some(now),
                    },
                    None => Presence {
                        online: false,
                        last_seen: None,
                    },
                };
                (raw, presence)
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

    /// Simulated computers whose ids end in 0 (offline) come online [`WAKE_DELAY_MS`] after a wake-up.
    async fn wake_device(&self, id: String) -> BackendResult<()> {
        let id = rc_proto::id::normalize_id(&id)
            .ok_or_else(|| BackendError::invalid_id("This is not a valid ID"))?;
        let macs = {
            let st = self.inner.st.lock();
            let device =
                st.data.devices.iter().find(|d| d.id == id).ok_or_else(|| {
                    BackendError::not_found("This device is not in the address book")
                })?;
            device.macs.clone()
        };
        crate::engine_backend::wake_macs(&macs)?;
        sleep(150).await;
        self.inner.st.lock().woken.insert(id, now_ms());
        Ok(())
    }

    async fn connect(
        &self,
        id: String,
        password: Option<String>,
        remember: bool,
    ) -> BackendResult<String> {
        let device_id = rc_proto::id::normalize_id(&id)
            .ok_or_else(|| BackendError::invalid_id("This is not a valid ID"))?;
        let password = password
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        let session_id = rc_proto::id::generate_sid();
        let (session, name) = {
            let mut st = self.inner.st.lock();
            if device_id == st.data.device_id {
                return Err(BackendError::invalid_id("This is the ID of this computer"));
            }
            if matches!(st.relay_status, RelayStatus::Offline | RelayStatus::Error) {
                return Err(BackendError::offline("Not connected to the relay server"));
            }
            let stored_password = st
                .data
                .devices
                .iter()
                .any(|d| d.id == device_id && d.has_password);
            let profile = Inner::profile_for(&device_id);
            let name = st
                .data
                .devices
                .iter()
                .find(|d| d.id == device_id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| profile.name.clone());
            let settings = &st.data.settings;
            let session = Session::new(
                session_id.clone(),
                device_id.clone(),
                profile,
                Arc::downgrade(&self.inner),
                SessionConfig {
                    password,
                    stored_password,
                    remember,
                    quality: settings.default_quality,
                    direct_connections: settings.direct_connections,
                },
            );
            st.sessions.insert(session_id.clone(), session.clone());
            (session, name)
        };
        self.inner.history(|h| {
            h.outgoing_started(&session_id, &device_id, &name, now_ms());
            true
        });
        session.start();
        Ok(session_id)
    }

    async fn session_attach(
        &self,
        session_id: String,
        sink: SessionSink,
    ) -> BackendResult<SessionSnapshot> {
        Ok(self.session(&session_id)?.attach(sink))
    }

    async fn session_input(
        &self,
        session_id: String,
        events: Vec<InputEvent>,
    ) -> BackendResult<()> {
        self.session(&session_id)?.input(events);
        Ok(())
    }

    async fn session_command(
        &self,
        session_id: String,
        command: SessionCommand,
    ) -> BackendResult<()> {
        let session = self.session(&session_id)?;
        if matches!(command, SessionCommand::Disconnect) && !session.status().is_active() {
            session.shutdown();
            self.inner.st.lock().sessions.remove(&session_id);
            self.inner.emit_app_state();
            return Ok(());
        }
        session.command(command)
    }

    /// Checks the image like the real backend but writes nothing.
    async fn save_screenshot(&self, session_id: String, png: String) -> BackendResult<String> {
        let name = self.session(&session_id)?.profile.name.clone();
        crate::engine_backend::decode_png(&png)?;
        Ok(rc_engine::screenshot::default_dir()
            .join(format!("RemoteControl - {name}.png"))
            .to_string_lossy()
            .into_owned())
    }

    async fn session_retry_with_password(
        &self,
        session_id: String,
        password: String,
        remember: bool,
    ) -> BackendResult<()> {
        if self.inner.st.lock().relay_status == RelayStatus::Offline {
            return Err(BackendError::offline("Not connected to the relay server"));
        }
        self.session(&session_id)?.retry(password, remember);
        Ok(())
    }

    async fn accept_host_key_change(&self, session_id: String) -> BackendResult<()> {
        let session = self.session(&session_id)?;
        {
            let mut st = self.inner.st.lock();
            st.accepted_host_keys.insert(session.device_id.clone());
            let new_fingerprint = fake_fingerprint(&session.device_id, 1);
            if let Some(d) = st
                .data
                .devices
                .iter_mut()
                .find(|d| d.id == session.device_id)
            {
                d.fingerprint = Some(new_fingerprint);
            }
        }
        self.inner.persist();
        session.start();
        Ok(())
    }

    async fn incoming_get(&self, request_id: String) -> BackendResult<IncomingRequest> {
        self.inner
            .st
            .lock()
            .incoming
            .get(&request_id)
            .map(|p| p.request.clone())
            .ok_or_else(|| BackendError::not_found("This request is no longer pending"))
    }

    async fn incoming_respond(
        &self,
        request_id: String,
        accept: bool,
        permissions: Option<Permissions>,
    ) -> BackendResult<()> {
        let pending = self
            .inner
            .st
            .lock()
            .incoming
            .remove(&request_id)
            .ok_or_else(|| BackendError::not_found("This request is no longer pending"))?;
        pending.timeout.abort();
        if accept {
            let r = pending.request;
            self.inner.add_host_session(
                r.viewer_name,
                r.viewer_os,
                r.viewer_device_id,
                permissions.unwrap_or(r.permissions),
            );
        }
        Ok(())
    }

    async fn host_session_update(
        &self,
        session_id: String,
        permissions: Permissions,
    ) -> BackendResult<()> {
        {
            let mut st = self.inner.st.lock();
            let session = st
                .host_sessions
                .iter_mut()
                .find(|h| h.session_id == session_id)
                .ok_or_else(|| BackendError::not_found("No such session"))?;
            session.permissions = permissions;
        }
        self.inner.emit_app_state();
        Ok(())
    }

    async fn host_session_disconnect(&self, session_id: String) -> BackendResult<()> {
        let tasks = {
            let mut st = self.inner.st.lock();
            let before = st.host_sessions.len();
            st.host_sessions.retain(|h| h.session_id != session_id);
            if st.host_sessions.len() == before {
                return Err(BackendError::not_found("No such session"));
            }
            st.host_tasks.remove(&session_id).unwrap_or_default()
        };
        for t in tasks {
            t.abort();
        }
        self.inner
            .history(|h| h.incoming_ended(&session_id, history::CLOSED_BY_HOST, now_ms()));
        self.inner.emit_app_state();
        Ok(())
    }

    async fn second_factor_setup(&self) -> BackendResult<SecondFactorSetup> {
        let (secret, shown) = crate::second_factor::setup("Mock (000 000 000)")?;
        self.inner.st.lock().pending_second_factor = Some(secret);
        Ok(shown)
    }

    async fn second_factor_enable(&self, code: String) -> BackendResult<()> {
        {
            let mut st = self.inner.st.lock();
            crate::second_factor::confirm(st.pending_second_factor.as_deref(), &code)?;
            let secret = st.pending_second_factor.take().expect("confirmed above");
            st.data.second_factor = Some(crate::second_factor::encode(&secret));
        }
        self.inner.persist();
        self.inner.emit_app_state();
        Ok(())
    }

    async fn second_factor_disable(&self) -> BackendResult<()> {
        self.inner.st.lock().data.second_factor = None;
        self.inner.persist();
        self.inner.emit_app_state();
        Ok(())
    }

    async fn allow_keep_awake(&self, _on: bool, _language: Language) -> BackendResult<()> {
        sleep(1_000).await;
        Ok(())
    }

    async fn set_login_screen(&self, on: bool, _language: Language) -> BackendResult<()> {
        if on && !self.inner.st.lock().data.permanent_password_set {
            return Err(BackendError::new(
                BackendError::PASSWORD_NEEDED,
                "Set a permanent password first",
            ));
        }
        sleep(1_000).await;
        self.inner.st.lock().login_screen.state = match on {
            true => LoginScreenState::On,
            false => LoginScreenState::Off,
        };
        self.inner.emit_app_state();
        Ok(())
    }

    async fn forget_trusted_devices(&self) -> BackendResult<()> {
        Ok(())
    }

    async fn list_approved_devices(&self) -> BackendResult<Vec<ApprovedDevice>> {
        Ok(self.inner.st.lock().approved.clone())
    }

    async fn forget_approved_device(&self, fingerprint: String) -> BackendResult<()> {
        let mut st = self.inner.st.lock();
        let before = st.approved.len();
        st.approved.retain(|d| d.fingerprint != fingerprint);
        if st.approved.len() == before {
            return Err(BackendError::not_found("This device is not in the list"));
        }
        Ok(())
    }

    async fn host_chat(&self, session_id: String, text: String) -> BackendResult<()> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err(BackendError::invalid_argument("The message is empty"));
        }
        let reply = {
            let mut st = self.inner.st.lock();
            if !st.host_sessions.iter().any(|h| h.session_id == session_id) {
                return Err(BackendError::not_found("No such session"));
            }
            st.host_replies += 1;
            [
                "Thanks!",
                "Okay, I'll take a look.",
                "Can you see my screen?",
                "Great, that's it.",
            ][(st.host_replies - 1) % 4]
        };
        self.inner.shell.emit(AppEvent::HostChat(HostChatEvent {
            session_id: session_id.clone(),
            from: ChatFrom::Me,
            text,
            ts: now_ms(),
        }));
        let inner = self.inner.clone();
        spawn(async move {
            sleep(2000).await;
            if inner
                .st
                .lock()
                .host_sessions
                .iter()
                .any(|h| h.session_id == session_id)
            {
                inner.shell.emit(AppEvent::HostChat(HostChatEvent {
                    session_id,
                    from: ChatFrom::Peer,
                    text: reply.to_string(),
                    ts: now_ms(),
                }));
            }
        });
        Ok(())
    }

    async fn shutdown(&self) {
        self.inner.history.lock().finish_open(now_ms());
    }

    async fn debug_action(&self, action: &str) -> BackendResult<()> {
        match action {
            "incoming" => self.inner.create_incoming(),
            "host-session" => {
                let permissions = self.inner.st.lock().data.settings.default_permissions;
                self.inner.add_host_session(
                    "Support Desk".into(),
                    Os::Windows,
                    Some(rc_proto::id::generate_id()),
                    permissions,
                );
                Ok(())
            }
            "host-file" => self.inner.simulate_host_file(),
            "relay-offline" => {
                self.inner.relay_offline();
                Ok(())
            }
            "relay-online" => {
                self.inner.st.lock().relay_forced_offline = false;
                self.inner.start_relay(true);
                Ok(())
            }
            "permissions-denied" => {
                self.inner.st.lock().permissions = SystemPermissions {
                    screen_recording: PermissionState::Denied,
                    accessibility: PermissionState::Denied,
                    accessibility_pane: AccessibilityPane::ProtectionOverride,
                };
                self.inner.emit_app_state();
                Ok(())
            }
            other => Err(BackendError::unsupported(format!(
                "Unknown debug action: {other}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
