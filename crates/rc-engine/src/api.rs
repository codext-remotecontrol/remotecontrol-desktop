//! Types the desktop app exchanges with the UI (docs/APP_API.md). They serialize to exactly the JSON shapes the
//! UI expects, so the Tauri layer can pass them through unchanged.

use serde::{Deserialize, Serialize};

pub use rc_proto::msg::{DisplayInfo, Permissions};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Macos,
    Windows,
    Linux,
    Web,
    Other,
}

impl From<rc_proto::handshake::Os> for Os {
    fn from(o: rc_proto::handshake::Os) -> Self {
        use rc_proto::handshake::Os as P;
        match o {
            P::Macos => Os::Macos,
            P::Windows => Os::Windows,
            P::Linux => Os::Linux,
            P::Web => Os::Web,
            P::Other => Os::Other,
        }
    }
}

impl Os {
    pub fn current() -> Self {
        rc_proto::handshake::Os::current().into()
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "macos" => Os::Macos,
            "windows" => Os::Windows,
            "linux" => Os::Linux,
            "web" => Os::Web,
            _ => Os::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Os::Macos => "macos",
            Os::Windows => "windows",
            Os::Linux => "linux",
            Os::Web => "web",
            Os::Other => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Speed,
    Balanced,
    Quality,
}

impl From<Quality> for rc_proto::msg::Quality {
    fn from(q: Quality) -> Self {
        match q {
            Quality::Speed => rc_proto::msg::Quality::Speed,
            Quality::Balanced => rc_proto::msg::Quality::Balanced,
            Quality::Quality => rc_proto::msg::Quality::Quality,
        }
    }
}

impl From<rc_proto::msg::Quality> for Quality {
    fn from(q: rc_proto::msg::Quality) -> Self {
        match q {
            rc_proto::msg::Quality::Speed => Quality::Speed,
            rc_proto::msg::Quality::Balanced => Quality::Balanced,
            rc_proto::msg::Quality::Quality => Quality::Quality,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    Relay,
    Lan,
    Tailscale,
    Direct,
}

impl PathKind {
    pub(crate) fn to_proto(self) -> Option<rc_proto::msg::PathKind> {
        match self {
            PathKind::Relay => None,
            PathKind::Lan => Some(rc_proto::msg::PathKind::Lan),
            PathKind::Tailscale => Some(rc_proto::msg::PathKind::Tailscale),
            PathKind::Direct => Some(rc_proto::msg::PathKind::Direct),
        }
    }

    pub(crate) fn code(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMode {
    OneTimePassword,
    PermanentPassword,
    Approved,
}

impl From<rc_proto::AuthMode> for AuthMode {
    fn from(m: rc_proto::AuthMode) -> Self {
        use rc_proto::PasswordSlot;
        match m {
            rc_proto::AuthMode::Password(PasswordSlot::OneTime) => AuthMode::OneTimePassword,
            rc_proto::AuthMode::Password(PasswordSlot::Permanent) => AuthMode::PermanentPassword,
            rc_proto::AuthMode::Approved => AuthMode::Approved,
        }
    }
}

/// Relay connection of the host service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelayState {
    Connecting,
    Online,
    Offline,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayStatus {
    pub url: String,
    pub custom: bool,
    pub status: RelayState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AcceptMode {
    Ask,
    PasswordOnly,
    Off,
}

/// A viewer connected to this computer (`HostSession` in the UI).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSession {
    pub session_id: String,
    pub viewer_name: String,
    pub viewer_os: Os,
    /// Claimed by the viewer; trust it only when `known_device` is true.
    pub viewer_device_id: Option<String>,
    /// Fingerprint of the key the viewer proved it holds.
    pub viewer_fingerprint: String,
    /// This device (id + key) was approved on this computer before.
    pub known_device: bool,
    pub started_at: u64,
    pub auth_mode: AuthMode,
    pub permissions: Permissions,
    pub path: PathKind,
}

/// A viewer waiting for the local user's approval (`incoming_get`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRequest {
    pub request_id: String,
    pub viewer_name: String,
    pub viewer_os: Os,
    /// Claimed by the viewer; show it as unverified unless `known_device`.
    pub viewer_device_id: Option<String>,
    pub viewer_fingerprint: String,
    pub known_device: bool,
    pub sas: String,
    pub permissions: Permissions,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
}

impl From<rc_proto::msg::DirEntry> for DirEntry {
    fn from(e: rc_proto::msg::DirEntry) -> Self {
        Self {
            name: e.name,
            is_dir: e.is_dir,
            size: e.size,
            modified: e.modified,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    Waiting,
    Active,
    Done,
    Failed,
    Cancelled,
}

impl TransferStatus {
    pub fn is_final(self) -> bool {
        matches!(
            self,
            TransferStatus::Done | TransferStatus::Failed | TransferStatus::Cancelled
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransfer {
    pub id: u32,
    pub name: String,
    pub size: u64,
    pub transferred: u64,
    pub direction: TransferDirection,
    pub status: TransferStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl From<MouseButton> for rc_proto::msg::MouseButton {
    fn from(b: MouseButton) -> Self {
        match b {
            MouseButton::Left => rc_proto::msg::MouseButton::Left,
            MouseButton::Right => rc_proto::msg::MouseButton::Right,
            MouseButton::Middle => rc_proto::msg::MouseButton::Middle,
            MouseButton::Back => rc_proto::msg::MouseButton::Back,
            MouseButton::Forward => rc_proto::msg::MouseButton::Forward,
        }
    }
}

/// Viewer input, batched by the UI once per animation frame (`session_input`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum InputEvent {
    Move { x: f32, y: f32 },
    Button { button: MouseButton, down: bool },
    Wheel { dx: f32, dy: f32 },
    Key { code: String, down: bool },
    Text { text: String },
    ReleaseAll,
    SecureAttention,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecodeMode {
    Webcodecs,
    Native,
}

/// Commands of a viewer window (`session_command`).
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
        #[serde(default)]
        save_dir: Option<String>,
    },
    SendFiles {
        paths: Vec<String>,
        #[serde(default)]
        dest_dir: Option<String>,
    },
    CancelFile {
        id: u32,
    },
    /// Restart the remote computer; the session waits for it and reconnects (host feature "restart").
    Restart,
    /// Lock the remote computer's screen (host feature "lock").
    LockScreen,
    /// The code from the authenticator app while the status is `awaiting-code`. `trust` = skip the code on this
    /// device for 30 days.
    SecondFactor {
        code: String,
        #[serde(default)]
        trust: bool,
    },
    /// Lock the remote computer when this side ends the session (host feature "lock"); kept across reconnects.
    LockOnDisconnect {
        enabled: bool,
    },
    /// Start or stop recording the session to MP4 (video only). `dir` = folder for the files; default: Movies
    /// (macOS) or Videos, in a "RemoteControl" folder.
    Record {
        enabled: bool,
        #[serde(default)]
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
    /// The host wants the code from its owner's authenticator app (`reason: "wrong-code"` after a wrong one).
    AwaitingCode,
    Connected,
    Reconnecting,
    /// The remote computer restarts at our request; the session reconnects when it is back online.
    Restarting,
    /// The remote computer moves between its login screen and a desktop; the session reconnects in a moment.
    Switching,
    Closed,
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
#[serde(rename_all = "lowercase")]
pub enum ChatFrom {
    Me,
    Peer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardDirection {
    Sent,
    Received,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardKind {
    Text,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    H264,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    Opus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostDetails {
    pub name: String,
    pub os: Os,
    pub hostname: String,
    pub displays: Vec<DisplayInfo>,
    pub active_display: u32,
    pub permissions: Permissions,
    pub auth_mode: AuthMode,
    pub fingerprint: String,
    /// Optional features of the host (`rc_proto::msg::feature`); empty for hosts before v2.0.2.
    pub features: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoConfig {
    pub display: u32,
    pub width: u32,
    pub height: u32,
    pub codec: Codec,
}

/// Events of one viewer session, delivered to the window's event channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
    Status {
        status: SessionStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        sas: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<CloseCode>,
    },
    Host(HostDetails),
    VideoConfig(VideoConfig),
    /// The host sends sound; packets arrive on the video channel (flag bit2).
    AudioConfig {
        sample_rate: u32,
        channels: u8,
        codec: AudioCodec,
    },
    CursorPos {
        x: f32,
        y: f32,
        visible: bool,
    },
    CursorShape {
        id: u64,
        width: u16,
        height: u16,
        hot_x: u16,
        hot_y: u16,
        png: String,
    },
    CursorRef {
        id: u64,
    },
    Stats {
        fps: f32,
        kbps: u32,
        /// Round trip time in ms (0.01 ms resolution); 0 until measured.
        rtt_ms: f32,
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
    /// Outcome of `restart` / `lock-screen`; `error` is null when the host did it.
    Action {
        action: String,
        error: Option<String>,
    },
    /// MAC addresses of the host's wired and wireless adapters ("aa:bb:cc:dd:ee:ff"), to wake it later
    /// ([`crate::wake`]); sent once per connection by hosts with the feature "wake-info".
    WakeInfo {
        macs: Vec<String>,
    },
    /// Recording state (`record`): on start and stop, when a file is created and about once a second while
    /// frames are written.
    Recording {
        active: bool,
        /// The file being written; once stopped, the last file written. Null until the first frame was written.
        path: Option<String>,
        /// When recording was started (unix ms).
        started_at: u64,
        /// Video written so far, over all files of this recording.
        duration_ms: u64,
        bytes: u64,
        /// Why the recording ended by itself (disk full, folder not writable, ...).
        error: Option<String>,
    },
}

/// Current state of a viewer session, so a reloaded window catches up (`session_attach`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub session_id: String,
    pub device_id: String,
    pub status: SessionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sas: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<HostDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoConfig>,
    /// Set once the session is closed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<CloseCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Events of the host side, for the app-wide Tauri events (`app-state`, `incoming-request`, ...).
#[derive(Clone, Debug, PartialEq)]
pub enum HostEvent {
    /// Something in [`crate::HostService::state`] changed (relay status, id, password, sessions).
    StateChanged,
    /// The relay assigned this device a new id (the old one was taken by another key).
    IdChanged {
        id: String,
    },
    IncomingRequest {
        request_id: String,
    },
    IncomingCancelled {
        request_id: String,
    },
    SessionStarted(HostSession),
    SessionChanged(HostSession),
    SessionEnded {
        session_id: String,
        reason: String,
    },
    /// A session could not work (e.g. no screen recording permission, Wayland); it ends right after.
    SessionError {
        session_id: String,
        message: String,
    },
    Chat {
        session_id: String,
        from: ChatFrom,
        text: String,
        ts: u64,
    },
    File {
        session_id: String,
        transfer: FileTransfer,
    },
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_shapes_match_app_api() {
        let e = SessionEvent::Status {
            status: SessionStatus::AwaitingApproval,
            sas: Some("123456".into()),
            reason: None,
            code: None,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"status","status":"awaiting-approval","sas":"123456"})
        );
        let e = SessionEvent::Stats {
            fps: 60.0,
            kbps: 1000,
            rtt_ms: 5.5,
            path: PathKind::Lan,
            encoder: "x".into(),
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"stats","fps":60.0,"kbps":1000,"rttMs":5.5,"path":"lan","encoder":"x"})
        );
        let e = SessionEvent::CursorShape {
            id: 1,
            width: 2,
            height: 3,
            hot_x: 4,
            hot_y: 5,
            png: "data:".into(),
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"cursor-shape","id":1,"width":2,"height":3,"hotX":4,"hotY":5,"png":"data:"})
        );
        let e = SessionEvent::VideoConfig(VideoConfig {
            display: 1,
            width: 2,
            height: 3,
            codec: Codec::H264,
        });
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"video-config","display":1,"width":2,"height":3,"codec":"h264"})
        );
        let e = SessionEvent::DirListing {
            req: 1,
            path: "/".into(),
            entries: vec![DirEntry {
                name: "a".into(),
                is_dir: true,
                size: 0,
                modified: 1,
            }],
            error: None,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"dir-listing","req":1,"path":"/","entries":[{"name":"a","isDir":true,"size":0,"modified":1}],"error":null})
        );
        let e = SessionEvent::Status {
            status: SessionStatus::Closed,
            sas: None,
            reason: Some("x".into()),
            code: Some(CloseCode::HostKeyChanged),
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"status","status":"closed","reason":"x","code":"host-key-changed"})
        );
    }

    #[test]
    fn recording_shape() {
        let e = SessionEvent::Recording {
            active: true,
            path: Some("/m/a.mp4".into()),
            started_at: 1,
            duration_ms: 2,
            bytes: 3,
            error: None,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"recording","active":true,"path":"/m/a.mp4","startedAt":1,"durationMs":2,"bytes":3,"error":null})
        );
    }

    #[test]
    fn audio_config_shape() {
        let e = SessionEvent::AudioConfig {
            sample_rate: 48_000,
            channels: 2,
            codec: AudioCodec::Opus,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"audio-config","sampleRate":48000,"channels":2,"codec":"opus"})
        );
    }

    #[test]
    fn commands_and_input_parse() {
        let c: SessionCommand =
            serde_json::from_value(json!({"t":"quality","quality":"speed","maxFps":30})).unwrap();
        assert_eq!(
            c,
            SessionCommand::Quality {
                quality: Quality::Speed,
                max_fps: 30
            }
        );
        let c: SessionCommand =
            serde_json::from_value(json!({"t":"fetch-file","path":"/a"})).unwrap();
        assert_eq!(
            c,
            SessionCommand::FetchFile {
                path: "/a".into(),
                save_dir: None
            }
        );
        let c: SessionCommand =
            serde_json::from_value(json!({"t":"send-files","paths":["/a"],"destDir":"/tmp"}))
                .unwrap();
        assert_eq!(
            c,
            SessionCommand::SendFiles {
                paths: vec!["/a".into()],
                dest_dir: Some("/tmp".into())
            }
        );
        let c: SessionCommand =
            serde_json::from_value(json!({"t":"decode-mode","mode":"native"})).unwrap();
        assert_eq!(
            c,
            SessionCommand::DecodeMode {
                mode: DecodeMode::Native
            }
        );
        let c: SessionCommand =
            serde_json::from_value(json!({"t":"record","enabled":true})).unwrap();
        assert_eq!(
            c,
            SessionCommand::Record {
                enabled: true,
                dir: None
            }
        );
        let c: SessionCommand =
            serde_json::from_value(json!({"t":"record","enabled":false,"dir":"/tmp"})).unwrap();
        assert_eq!(
            c,
            SessionCommand::Record {
                enabled: false,
                dir: Some("/tmp".into())
            }
        );
        let c: SessionCommand = serde_json::from_value(json!({"t":"disconnect"})).unwrap();
        assert_eq!(c, SessionCommand::Disconnect);
        let i: Vec<InputEvent> = serde_json::from_value(json!([
            {"t":"move","x":0.5,"y":0.25},
            {"t":"button","button":"left","down":true},
            {"t":"release-all"},
            {"t":"secure-attention"},
            {"t":"key","code":"KeyA","down":false}
        ]))
        .unwrap();
        assert_eq!(i.len(), 5);
        assert_eq!(i[2], InputEvent::ReleaseAll);
        let h = HostSession {
            session_id: "s".into(),
            viewer_name: "v".into(),
            viewer_os: Os::Linux,
            viewer_device_id: None,
            viewer_fingerprint: "AB".into(),
            known_device: false,
            started_at: 1,
            auth_mode: AuthMode::OneTimePassword,
            permissions: Permissions::default(),
            path: PathKind::Tailscale,
        };
        assert_eq!(
            serde_json::to_value(&h).unwrap(),
            json!({"sessionId":"s","viewerName":"v","viewerOs":"linux","viewerDeviceId":null,"viewerFingerprint":"AB","knownDevice":false,"startedAt":1,
                   "authMode":"one-time-password","permissions":{"control":true,"clipboard":true,"files":true,"audio":true},
                   "path":"tailscale"})
        );
    }
}
