//! Types shared with the UI. Field names, enum strings and tags follow docs/APP_API.md exactly.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Os {
    Macos,
    Windows,
    Linux,
    Web,
    Other,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else {
            Os::Other
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionState {
    Granted,
    Denied,
    Unknown,
    NotNeeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    pub control: bool,
    pub clipboard: bool,
    pub files: bool,
    pub audio: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            control: true,
            clipboard: true,
            files: true,
            audio: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quality {
    Speed,
    #[default]
    Balanced,
    Quality,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PathKind {
    Relay,
    Lan,
    Tailscale,
    Direct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMode {
    OneTimePassword,
    PermanentPassword,
    Approved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RelayStatus {
    Connecting,
    Online,
    Offline,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayInfo {
    pub url: String,
    pub custom: bool,
    pub status: RelayStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPermissions {
    pub screen_recording: PermissionState,
    pub accessibility: PermissionState,
    pub accessibility_pane: AccessibilityPane,
}

/// The list in System Settings that `accessibility` is granted in; its name depends on the macOS version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccessibilityPane {
    Accessibility,
    DeviceControl,
    ProtectionOverride,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionKind {
    ScreenRecording,
    Accessibility,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSession {
    pub session_id: String,
    pub viewer_name: String,
    pub viewer_os: Os,
    pub viewer_device_id: Option<String>,
    pub started_at: u64,
    pub auth_mode: AuthMode,
    pub permissions: Permissions,
    pub path: PathKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerSessionInfo {
    pub session_id: String,
    pub device_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub device_id: String,
    pub device_name: String,
    pub version: String,
    pub os: Os,
    pub relay: RelayInfo,
    pub one_time_password: Option<String>,
    pub permanent_password_set: bool,
    pub permissions: SystemPermissions,
    pub host_sessions: Vec<HostSession>,
    pub viewer_sessions: Vec<ViewerSessionInfo>,
    /// A host session that just failed (for example no screen recording permission), shown for a few seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_error: Option<HostErrorEvent>,
    /// The permanent password also needs a code from an authenticator app.
    #[serde(default)]
    pub second_factor: bool,
    /// Viewer devices that skip the code for now.
    #[serde(default)]
    pub trusted_devices: usize,
    #[serde(default)]
    pub login_screen: LoginScreen,
    #[serde(default)]
    pub keep_awake: KeepAwake,
}

/// What came of `Settings::keep_awake` (docs/KEEP_AWAKE.md).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepAwake {
    pub state: KeepAwakeState,
    pub has_lid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeepAwakeState {
    #[default]
    Off,
    On,
    /// Paused until the battery is charged.
    LowBattery,
    /// Awake, but closing the lid still puts it to sleep.
    LidSleeps,
    Failed,
}

/// Whether this computer can be reached before anyone logs in (docs/SERVICE.md).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginScreen {
    pub state: LoginScreenState,
    /// Why it is unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub notes: Vec<LoginScreenNote>,
    /// What went wrong at the last login screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoginScreenState {
    Unsupported,
    #[default]
    Off,
    On,
    /// Turned on by another user of this computer.
    Foreign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoginScreenNote {
    DiskEncryption,
    WaylandLogin,
}

/// A viewer device the user approved (`list_approved_devices`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedDevice {
    pub fingerprint: String,
    pub device_ids: Vec<String>,
    pub name: String,
    /// Unix ms; 0 when approved before 2.0.2.
    pub approved_at: u64,
}

/// What the UI shows to set up the authenticator app (`second_factor_setup`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondFactorSetup {
    /// Base32, in groups of four.
    pub secret: String,
    pub uri: String,
    /// The `uri` as a QR code (SVG document).
    pub qr_svg: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AcceptIncoming {
    #[default]
    Ask,
    PasswordOnly,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    #[default]
    System,
    En,
    De,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub device_name: String,
    pub relay_url: Option<String>,
    pub launch_at_login: bool,
    /// This computer doesn't go to sleep while the app runs, also with its lid closed.
    pub keep_awake: bool,
    pub accept_incoming: AcceptIncoming,
    pub one_time_password: bool,
    pub direct_connections: bool,
    pub default_quality: Quality,
    /// Highest frame rate to ask hosts for; 0 = up to their display's refresh rate.
    pub max_fps: u32,
    pub default_permissions: Permissions,
    pub sync_clipboard: bool,
    pub theme: Theme,
    pub language: Language,
    pub auto_update: bool,
    /// Lock this computer when the last remote session ends.
    pub lock_on_session_end: bool,
    /// The permanent password works only from devices approved before; others are asked for first.
    pub approved_devices_only: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: String::new(),
            relay_url: None,
            launch_at_login: false,
            keep_awake: false,
            accept_incoming: AcceptIncoming::Ask,
            one_time_password: true,
            direct_connections: true,
            default_quality: Quality::Balanced,
            max_fps: 0,
            default_permissions: Permissions::default(),
            sync_clipboard: true,
            theme: Theme::System,
            language: Language::System,
            auto_update: true,
            lock_on_session_end: false,
            approved_devices_only: false,
        }
    }
}

impl SettingsPatch {
    /// Fields that change who can connect or how; refused while a host session is active.
    pub fn touches_security(&self) -> bool {
        self.relay_url.is_some()
            || self.accept_incoming.is_some()
            || self.one_time_password.is_some()
            || self.default_permissions.is_some()
            || self.direct_connections.is_some()
            || self.launch_at_login.is_some()
            || self.auto_update.is_some()
            || self.lock_on_session_end.is_some()
            || self.approved_devices_only.is_some()
    }
}

impl Settings {
    pub fn apply(&mut self, patch: SettingsPatch) {
        if let Some(v) = patch.device_name {
            self.device_name = v.trim().to_string();
        }
        if let Some(v) = patch.relay_url {
            self.relay_url = v.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
        }
        if let Some(v) = patch.launch_at_login {
            self.launch_at_login = v;
        }
        if let Some(v) = patch.keep_awake {
            self.keep_awake = v;
        }
        if let Some(v) = patch.accept_incoming {
            self.accept_incoming = v;
        }
        if let Some(v) = patch.one_time_password {
            self.one_time_password = v;
        }
        if let Some(v) = patch.direct_connections {
            self.direct_connections = v;
        }
        if let Some(v) = patch.default_quality {
            self.default_quality = v;
        }
        if let Some(v) = patch.max_fps {
            self.max_fps = v.min(240);
        }
        if let Some(v) = patch.default_permissions {
            self.default_permissions = v;
        }
        if let Some(v) = patch.sync_clipboard {
            self.sync_clipboard = v;
        }
        if let Some(v) = patch.theme {
            self.theme = v;
        }
        if let Some(v) = patch.language {
            self.language = v;
        }
        if let Some(v) = patch.auto_update {
            self.auto_update = v;
        }
        if let Some(v) = patch.lock_on_session_end {
            self.lock_on_session_end = v;
        }
        if let Some(v) = patch.approved_devices_only {
            self.approved_devices_only = v;
        }
    }
}

/// `Partial<Settings>`: absent fields stay unchanged. `relayUrl: null` resets to the default relay.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_at_login: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_awake: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accept_incoming: Option<AcceptIncoming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one_time_password: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_connections: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_quality: Option<Quality>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_fps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_permissions: Option<Permissions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_clipboard: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_on_session_end: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_devices_only: Option<bool>,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDevice {
    pub id: String,
    pub name: String,
    pub os: Option<Os>,
    pub last_connected: Option<u64>,
    pub has_password: bool,
    pub fingerprint: Option<String>,
    pub pinned: bool,
    /// Address book group; `None` = not in a group.
    #[serde(default)]
    pub group: Option<String>,
    /// MAC addresses for wake-on-LAN ("aa:bb:cc:dd:ee:ff"), learned when a session to the device connects.
    #[serde(default)]
    pub macs: Vec<String>,
}

pub const MAX_GROUP_CHARS: usize = 40;

/// Arguments of `save_device`. `password`: `None` = unchanged, `Some(None)` = forget, `Some(Some(_))` = store.
/// `group`: `None` = unchanged, `Some(None)` or an empty name = no group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveDeviceRequest {
    pub id: String,
    pub name: Option<String>,
    pub password: Option<Option<String>>,
    pub pinned: Option<bool>,
    pub group: Option<Option<String>>,
}

impl SaveDeviceRequest {
    /// The group to store: trimmed, empty = none. `Err` when the name is too long.
    pub fn normalized_group(&self) -> Result<Option<Option<String>>, String> {
        let Some(group) = &self.group else {
            return Ok(None);
        };
        let group = group.as_deref().map(str::trim).filter(|g| !g.is_empty());
        if group.is_some_and(|g| g.chars().count() > MAX_GROUP_CHARS) {
            return Err(format!(
                "A group name has at most {MAX_GROUP_CHARS} characters"
            ));
        }
        Ok(Some(group.map(str::to_string)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub online: bool,
    pub last_seen: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayTest {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectResult {
    pub session_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransferStatus {
    Waiting,
    Active,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransfer {
    pub id: u32,
    pub name: String,
    pub size: u64,
    pub transferred: u64,
    pub direction: TransferDirection,
    pub status: TransferStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum InputEvent {
    Move { x: f64, y: f64 },
    Button { button: MouseButton, down: bool },
    Wheel { dx: f64, dy: f64 },
    Key { code: String, down: bool },
    Text { text: String },
    ReleaseAll,
    SecureAttention,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecodeMode {
    Webcodecs,
    Native,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum SessionCommand {
    SelectDisplay {
        id: u32,
    },
    Quality {
        quality: Quality,
        max_fps: u32,
    },
    Keyframe,
    DecodeMode {
        mode: DecodeMode,
    },
    Audio {
        enabled: bool,
    },
    ClipboardSync {
        enabled: bool,
    },
    Chat {
        text: String,
    },
    ListDir {
        req: u32,
        path: String,
    },
    FetchFile {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_dir: Option<String>,
    },
    SendFiles {
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dest_dir: Option<String>,
    },
    CancelFile {
        id: u32,
    },
    Restart,
    LockScreen,
    SecondFactor {
        code: String,
        #[serde(default)]
        trust: bool,
    },
    LockOnDisconnect {
        enabled: bool,
    },
    Record {
        enabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir: Option<String>,
    },
    Disconnect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionStatus {
    Connecting,
    Handshaking,
    AwaitingApproval,
    AwaitingCode,
    Connected,
    Reconnecting,
    Restarting,
    Switching,
    Closed,
}

impl SessionStatus {
    pub fn is_active(self) -> bool {
        !matches!(self, SessionStatus::Closed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloseCode {
    Offline,
    WrongPassword,
    LockedOut,
    Denied,
    PasswordRequired,
    HostKeyChanged,
    Timeout,
    Version,
    Network,
    PeerLeft,
    ClosedByHost,
    ClosedByMe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChatFrom {
    Me,
    Peer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClipboardDirection {
    Sent,
    Received,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClipboardKind {
    Text,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VideoCodec {
    H264,
}

/// Payload of the `host` session event (without its `type` tag).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEvent {
    pub name: String,
    pub os: Os,
    pub hostname: String,
    pub displays: Vec<DisplayInfo>,
    pub active_display: u32,
    pub permissions: Permissions,
    pub auth_mode: AuthMode,
    pub fingerprint: String,
    #[serde(default)]
    pub features: Vec<String>,
}

/// Payload of the `video-config` session event (without its `type` tag).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoConfig {
    pub display: u32,
    pub width: u32,
    pub height: u32,
    pub codec: VideoCodec,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
    Status {
        status: SessionStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sas: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<CloseCode>,
    },
    Host(HostEvent),
    VideoConfig(VideoConfig),
    CursorPos {
        x: f64,
        y: f64,
        visible: bool,
    },
    CursorShape {
        id: u32,
        width: u32,
        height: u32,
        hot_x: u32,
        hot_y: u32,
        png: String,
    },
    CursorRef {
        id: u32,
    },
    Stats {
        fps: f64,
        kbps: f64,
        rtt_ms: f64,
        path: PathKind,
        encoder: String,
    },
    Permissions {
        permissions: Permissions,
    },
    Chat {
        from: ChatFrom,
        text: String,
        ts: u64,
    },
    Clipboard {
        direction: ClipboardDirection,
        kind: ClipboardKind,
    },
    File {
        transfer: FileTransfer,
    },
    DirListing {
        req: u32,
        path: String,
        entries: Vec<DirEntry>,
        error: Option<String>,
    },
    Error {
        message: String,
    },
    Action {
        action: String,
        error: Option<String>,
    },
    WakeInfo {
        macs: Vec<String>,
    },
    Recording {
        active: bool,
        path: Option<String>,
        started_at: u64,
        duration_ms: u64,
        bytes: u64,
        error: Option<String>,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum TaggedRef<'a> {
    Host(&'a HostEvent),
    VideoConfig(&'a VideoConfig),
}

fn tagged_host<S: Serializer>(v: &Option<HostEvent>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(h) => TaggedRef::Host(h).serialize(s),
        None => s.serialize_none(),
    }
}

fn tagged_video<S: Serializer>(v: &Option<VideoConfig>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(c) => TaggedRef::VideoConfig(c).serialize(s),
        None => s.serialize_none(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub session_id: String,
    pub device_id: String,
    pub status: SessionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sas: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "tagged_host"
    )]
    pub host: Option<HostEvent>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "tagged_video"
    )]
    pub video: Option<VideoConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<CloseCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRequest {
    pub request_id: String,
    pub viewer_name: String,
    pub viewer_os: Os,
    pub viewer_device_id: Option<String>,
    pub sas: String,
    pub permissions: Permissions,
    /// Fingerprint of the viewer's identity key, when the engine provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// True when this viewer's key is already known (connected before); otherwise the id is unverified.
    #[serde(default)]
    pub known: bool,
}

/// A name from the other side, safe to show: no control or bidi override characters, at most 64 characters.
pub fn safe_display_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter_map(|c| {
            if c.is_whitespace() {
                Some(' ')
            } else if c.is_control()
                || matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
            {
                None
            } else {
                Some(c)
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = collapsed.chars().take(64).collect();
    if collapsed.chars().count() > 64 {
        out.push('\u{2026}');
    }
    if out.is_empty() {
        "Unknown".to_string()
    } else {
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestIdPayload {
    pub request_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostChatEvent {
    pub session_id: String,
    pub from: ChatFrom,
    pub text: String,
    pub ts: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostErrorEvent {
    pub session_id: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostFileEvent {
    pub session_id: String,
    pub transfer: FileTransfer,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn display_names_are_cleaned() {
        assert_eq!(safe_display_name("Anna\u{202E}gpj.exe"), "Annagpj.exe");
        assert_eq!(safe_display_name("  Daniel's\n\tMac  "), "Daniel's Mac");
        assert_eq!(safe_display_name("\u{2066}\u{2069}"), "Unknown");
        let long = "x".repeat(80);
        assert_eq!(safe_display_name(&long).chars().count(), 65);
    }

    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn enums_use_contract_strings() {
        assert_eq!(serde_json::to_value(Os::Macos).unwrap(), json!("macos"));
        assert_eq!(
            serde_json::to_value(PermissionState::NotNeeded).unwrap(),
            json!("not-needed")
        );
        assert_eq!(
            serde_json::to_value(AuthMode::OneTimePassword).unwrap(),
            json!("one-time-password")
        );
        assert_eq!(
            serde_json::to_value(AcceptIncoming::PasswordOnly).unwrap(),
            json!("password-only")
        );
        assert_eq!(
            serde_json::to_value(CloseCode::HostKeyChanged).unwrap(),
            json!("host-key-changed")
        );
        assert_eq!(
            serde_json::to_value(SessionStatus::AwaitingApproval).unwrap(),
            json!("awaiting-approval")
        );
        assert_eq!(
            serde_json::to_value(PermissionKind::ScreenRecording).unwrap(),
            json!("screenRecording")
        );
        assert_eq!(
            serde_json::to_value(DecodeMode::Webcodecs).unwrap(),
            json!("webcodecs")
        );
    }

    #[test]
    fn tagged_unions() {
        let input: Vec<InputEvent> = serde_json::from_value(json!([
            { "t": "move", "x": 0.5, "y": 0.25 },
            { "t": "button", "button": "left", "down": true },
            { "t": "release-all" },
            { "t": "secure-attention" },
            { "t": "key", "code": "KeyA", "down": false },
        ]))
        .unwrap();
        assert_eq!(input[2], InputEvent::ReleaseAll);
        let cmd: SessionCommand =
            serde_json::from_value(json!({ "t": "quality", "quality": "speed", "maxFps": 60 }))
                .unwrap();
        assert_eq!(
            cmd,
            SessionCommand::Quality {
                quality: Quality::Speed,
                max_fps: 60
            }
        );
        let cmd: SessionCommand =
            serde_json::from_value(json!({ "t": "fetch-file", "path": "/a", "saveDir": "/b" }))
                .unwrap();
        assert_eq!(
            cmd,
            SessionCommand::FetchFile {
                path: "/a".into(),
                save_dir: Some("/b".into())
            }
        );
        let cmd: SessionCommand =
            serde_json::from_value(json!({ "t": "send-files", "paths": ["/x"] })).unwrap();
        assert_eq!(
            cmd,
            SessionCommand::SendFiles {
                paths: vec!["/x".into()],
                dest_dir: None
            }
        );

        let ev = SessionEvent::CursorShape {
            id: 1,
            width: 2,
            height: 3,
            hot_x: 4,
            hot_y: 5,
            png: "data:".into(),
        };
        assert_eq!(
            serde_json::to_value(ev).unwrap(),
            json!({ "type": "cursor-shape", "id": 1, "width": 2, "height": 3, "hotX": 4, "hotY": 5, "png": "data:" })
        );
        let ev = SessionEvent::Status {
            status: SessionStatus::Closed,
            sas: None,
            reason: None,
            code: Some(CloseCode::ClosedByMe),
        };
        assert_eq!(
            serde_json::to_value(ev).unwrap(),
            json!({ "type": "status", "status": "closed", "code": "closed-by-me" })
        );
        let ev = SessionEvent::DirListing {
            req: 1,
            path: "/".into(),
            entries: vec![],
            error: None,
        };
        assert_eq!(serde_json::to_value(ev).unwrap()["error"], Value::Null);
        let ev = SessionEvent::Stats {
            fps: 30.0,
            kbps: 1.0,
            rtt_ms: 9.0,
            path: PathKind::Lan,
            encoder: "x".into(),
        };
        assert_eq!(serde_json::to_value(ev).unwrap()["rttMs"], json!(9.0));

        let cmd: SessionCommand =
            serde_json::from_value(json!({ "t": "record", "enabled": true })).unwrap();
        assert_eq!(
            cmd,
            SessionCommand::Record {
                enabled: true,
                dir: None
            }
        );
        let engine: rc_engine::SessionCommand =
            serde_json::from_value(serde_json::to_value(&cmd).unwrap()).unwrap();
        assert_eq!(
            engine,
            rc_engine::SessionCommand::Record {
                enabled: true,
                dir: None
            }
        );
        let ev = SessionEvent::Recording {
            active: false,
            path: Some("/Movies/a.mp4".into()),
            started_at: 1,
            duration_ms: 2,
            bytes: 3,
            error: None,
        };
        let engine = rc_engine::SessionEvent::Recording {
            active: false,
            path: Some("/Movies/a.mp4".into()),
            started_at: 1,
            duration_ms: 2,
            bytes: 3,
            error: None,
        };
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            json!({ "type": "recording", "active": false, "path": "/Movies/a.mp4", "startedAt": 1, "durationMs": 2, "bytes": 3, "error": null })
        );
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            serde_json::to_value(&engine).unwrap()
        );
    }

    #[test]
    fn snapshot_embeds_tagged_events() {
        let host = HostEvent {
            name: "Mac".into(),
            os: Os::Macos,
            hostname: "mac.local".into(),
            displays: vec![],
            active_display: 1,
            permissions: Permissions::default(),
            auth_mode: AuthMode::Approved,
            fingerprint: "AB12 CD34 EF56 7890".into(),
            features: vec!["restart".into()],
        };
        let video = VideoConfig {
            display: 1,
            width: 1920,
            height: 1080,
            codec: VideoCodec::H264,
        };
        let snap = SessionSnapshot {
            session_id: "s".into(),
            device_id: "123456789".into(),
            status: SessionStatus::Connected,
            sas: None,
            host: Some(host.clone()),
            video: Some(video.clone()),
            code: None,
            reason: None,
        };
        let v = serde_json::to_value(&snap).unwrap();
        assert_eq!(v["host"]["type"], json!("host"));
        assert_eq!(v["host"]["activeDisplay"], json!(1));
        assert_eq!(v["host"]["authMode"], json!("approved"));
        assert_eq!(
            v["video"],
            json!({ "type": "video-config", "display": 1, "width": 1920, "height": 1080, "codec": "h264" })
        );
        assert!(v.get("sas").is_none());
        assert_eq!(
            serde_json::to_value(SessionEvent::Host(host)).unwrap(),
            v["host"]
        );
        assert_eq!(
            serde_json::to_value(SessionEvent::VideoConfig(video)).unwrap(),
            v["video"]
        );
    }

    #[test]
    fn saved_devices_without_a_group_load() {
        let old = json!([{ "id": "482913675", "name": "Studio iMac", "os": "macos", "lastConnected": 1,
                           "hasPassword": false, "fingerprint": null, "pinned": true }]);
        let devices: Vec<SavedDevice> = serde_json::from_value(old).unwrap();
        assert_eq!(devices[0].group, None);
        let mut d = devices[0].clone();
        d.group = Some("Office".into());
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["group"], json!("Office"));
        assert_eq!(serde_json::from_value::<SavedDevice>(v).unwrap(), d);
    }

    #[test]
    fn group_names_are_trimmed_and_limited() {
        let req = |group: Option<Option<&str>>| SaveDeviceRequest {
            id: "482913675".into(),
            group: group.map(|g| g.map(str::to_string)),
            ..Default::default()
        };
        assert_eq!(req(None).normalized_group(), Ok(None));
        assert_eq!(req(Some(None)).normalized_group(), Ok(Some(None)));
        assert_eq!(req(Some(Some("   "))).normalized_group(), Ok(Some(None)));
        assert_eq!(
            req(Some(Some("  Office  "))).normalized_group(),
            Ok(Some(Some("Office".into())))
        );
        let max = "ä".repeat(MAX_GROUP_CHARS);
        assert_eq!(
            req(Some(Some(&max))).normalized_group(),
            Ok(Some(Some(max.clone())))
        );
        assert!(
            req(Some(Some(&format!("{max}x"))))
                .normalized_group()
                .is_err()
        );
    }

    #[test]
    fn wake_info_event_and_device_macs() {
        assert_eq!(
            serde_json::to_value(SessionEvent::WakeInfo {
                macs: vec!["00:00:5e:00:53:01".into()]
            })
            .unwrap(),
            json!({ "type": "wake-info", "macs": ["00:00:5e:00:53:01"] })
        );
        let d: SavedDevice = serde_json::from_value(json!({
            "id": "123456789", "name": "Mac", "os": null, "lastConnected": null,
            "hasPassword": false, "fingerprint": null, "pinned": false
        }))
        .unwrap();
        assert!(d.macs.is_empty());
        assert_eq!(serde_json::to_value(&d).unwrap()["macs"], json!([]));
    }

    #[test]
    fn settings_patch_distinguishes_null_and_missing() {
        let p: SettingsPatch = serde_json::from_value(json!({ "relayUrl": null })).unwrap();
        assert_eq!(p.relay_url, Some(None));
        let p: SettingsPatch = serde_json::from_value(json!({ "relayUrl": "wss://x" })).unwrap();
        assert_eq!(p.relay_url, Some(Some("wss://x".into())));
        let p: SettingsPatch = serde_json::from_value(json!({ "launchAtLogin": true })).unwrap();
        assert_eq!(p.relay_url, None);
        assert_eq!(p.launch_at_login, Some(true));
        let s: Settings = serde_json::from_value(json!({ "theme": "dark" })).unwrap();
        assert_eq!(s.theme, Theme::Dark);
        assert!(s.direct_connections);
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(v["relayUrl"], Value::Null);
        assert_eq!(v["acceptIncoming"], json!("ask"));
        assert_eq!(
            v["defaultPermissions"],
            json!({ "control": true, "clipboard": true, "files": true, "audio": true })
        );
    }

    #[test]
    fn frame_rate_setting_defaults_to_max_and_is_capped() {
        let mut s: Settings = serde_json::from_value(json!({ "theme": "dark" })).unwrap();
        assert_eq!(
            s.max_fps, 0,
            "settings from 2.0 ask for the display's refresh rate"
        );
        let p: SettingsPatch = serde_json::from_value(json!({ "maxFps": 60 })).unwrap();
        s.apply(p);
        assert_eq!(s.max_fps, 60);
        s.apply(SettingsPatch {
            max_fps: Some(1000),
            ..Default::default()
        });
        assert_eq!(s.max_fps, 240);
        assert_eq!(serde_json::to_value(&s).unwrap()["maxFps"], json!(240));
    }
}
