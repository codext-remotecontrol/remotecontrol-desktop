//! The seam between the desktop shell and the engine. The shell only talks to [`Backend`]; a backend only talks
//! back through [`Shell`] and the per-session [`SessionSink`].

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeResponseBody};

use crate::history::HistoryEntry;
use crate::types::*;

pub type BackendResult<T> = Result<T, BackendError>;

/// Serialized to the UI as `{ "code": "...", "message": "..." }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendError {
    pub code: String,
    pub message: String,
}

impl BackendError {
    pub const INVALID_ID: &'static str = "invalid-id";
    pub const OFFLINE: &'static str = "offline";
    pub const NOT_FOUND: &'static str = "not-found";
    pub const INVALID_ARGUMENT: &'static str = "invalid-argument";
    pub const UNSUPPORTED: &'static str = "unsupported";
    pub const INTERNAL: &'static str = "internal";
    pub const LOCKED: &'static str = "locked";
    /// The user closed the administrator prompt.
    pub const CANCELLED: &'static str = "cancelled";
    pub const PASSWORD_NEEDED: &'static str = "password-needed";

    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }

    pub fn invalid_id(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_ID, message)
    }

    pub fn offline(message: impl Into<String>) -> Self {
        Self::new(Self::OFFLINE, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(Self::NOT_FOUND, message)
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_ARGUMENT, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(Self::UNSUPPORTED, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(Self::INTERNAL, message)
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BackendError {}

/// App-level events a backend reports. The shell forwards them to every window and reacts (tray, windows).
#[derive(Clone, Debug, PartialEq)]
pub enum AppEvent {
    AppState(Box<AppState>),
    IncomingRequest {
        request_id: String,
    },
    IncomingCancelled {
        request_id: String,
    },
    HostChat(HostChatEvent),
    HostFile(HostFileEvent),
    /// Something prevented sharing this computer (missing permission, Wayland); shown in the overlay and as a
    /// system notification.
    HostError(HostErrorEvent),
    /// The connection history changed; windows showing it reload `list_history`.
    HistoryChanged,
}

/// Implemented by the desktop shell; handed to the backend at construction.
pub trait Shell: Send + Sync + 'static {
    fn emit(&self, event: AppEvent);
}

/// Where one viewer session delivers its events and video. Re-attaching a session (window reload) replaces it.
#[derive(Clone)]
pub struct SessionSink {
    events: Channel<InvokeResponseBody>,
    video: Channel<InvokeResponseBody>,
}

impl SessionSink {
    pub fn new(events: Channel<InvokeResponseBody>, video: Channel<InvokeResponseBody>) -> Self {
        Self { events, video }
    }

    /// Any value that serializes like an APP_API `SessionEvent`. Returns false when the window is gone.
    pub fn event<E: Serialize>(&self, event: E) -> bool {
        match serde_json::to_string(&event) {
            Ok(json) => self.events.send(InvokeResponseBody::Json(json)).is_ok(),
            Err(e) => {
                tracing::warn!("could not serialize a session event: {e}");
                true
            }
        }
    }

    /// One framed packet (see [`crate::video`]); JS receives it as an `ArrayBuffer`.
    pub fn video(&self, packet: Vec<u8>) -> bool {
        self.video.send(InvokeResponseBody::Raw(packet)).is_ok()
    }
}

impl fmt::Debug for SessionSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionSink")
            .field("events", &self.events.id())
            .field("video", &self.video.id())
            .finish()
    }
}

#[async_trait]
pub trait Backend: Send + Sync + 'static {
    async fn app_state(&self) -> BackendResult<AppState>;
    async fn get_settings(&self) -> BackendResult<Settings>;
    async fn update_settings(&self, patch: SettingsPatch) -> BackendResult<Settings>;
    async fn refresh_one_time_password(&self) -> BackendResult<String>;
    async fn set_permanent_password(&self, password: Option<String>) -> BackendResult<()>;
    async fn test_relay(&self, url: String) -> BackendResult<RelayTest>;
    async fn request_permission(&self, kind: PermissionKind) -> BackendResult<()>;
    async fn open_permission_settings(&self, kind: PermissionKind) -> BackendResult<()>;

    async fn list_devices(&self) -> BackendResult<Vec<SavedDevice>>;
    async fn save_device(&self, request: SaveDeviceRequest) -> BackendResult<SavedDevice>;
    async fn remove_device(&self, id: String) -> BackendResult<()>;
    async fn presence(&self, ids: Vec<String>) -> BackendResult<HashMap<String, Presence>>;
    /// Sends wake-on-LAN packets to a saved device's MAC addresses (only reaches it on the same local network).
    async fn wake_device(&self, id: String) -> BackendResult<()>;

    /// Sessions on and from this computer, newest first.
    async fn list_history(&self) -> BackendResult<Vec<HistoryEntry>>;
    async fn clear_history(&self) -> BackendResult<()>;

    /// Starts a viewer session and returns its id; the shell opens the session window.
    async fn connect(
        &self,
        id: String,
        password: Option<String>,
        remember: bool,
    ) -> BackendResult<String>;
    async fn session_attach(
        &self,
        session_id: String,
        sink: SessionSink,
    ) -> BackendResult<SessionSnapshot>;
    async fn session_input(&self, session_id: String, events: Vec<InputEvent>)
    -> BackendResult<()>;
    async fn session_command(
        &self,
        session_id: String,
        command: SessionCommand,
    ) -> BackendResult<()>;
    /// Saves a PNG (base64) of what a session shows; returns the file's path.
    async fn save_screenshot(&self, session_id: String, png: String) -> BackendResult<String>;
    async fn session_retry_with_password(
        &self,
        session_id: String,
        password: String,
        remember: bool,
    ) -> BackendResult<()>;
    async fn accept_host_key_change(&self, session_id: String) -> BackendResult<()>;

    async fn incoming_get(&self, request_id: String) -> BackendResult<IncomingRequest>;
    async fn incoming_respond(
        &self,
        request_id: String,
        accept: bool,
        permissions: Option<Permissions>,
    ) -> BackendResult<()>;
    async fn host_session_update(
        &self,
        session_id: String,
        permissions: Permissions,
    ) -> BackendResult<()>;
    async fn host_session_disconnect(&self, session_id: String) -> BackendResult<()>;
    async fn host_chat(&self, session_id: String, text: String) -> BackendResult<()>;

    /// Starts setting up the authenticator app; the secret only takes effect with `second_factor_enable`.
    async fn second_factor_setup(&self) -> BackendResult<SecondFactorSetup>;
    async fn second_factor_enable(&self, code: String) -> BackendResult<()>;
    async fn second_factor_disable(&self) -> BackendResult<()>;
    async fn forget_trusted_devices(&self) -> BackendResult<()>;
    async fn list_approved_devices(&self) -> BackendResult<Vec<ApprovedDevice>>;
    async fn forget_approved_device(&self, fingerprint: String) -> BackendResult<()>;

    /// Before `keep_awake` changes: asks for the administrator where that is needed.
    async fn allow_keep_awake(&self, on: bool, language: Language) -> BackendResult<()>;

    /// Installs or removes the login screen service; returns when the administrator prompt was answered.
    async fn set_login_screen(&self, on: bool, language: Language) -> BackendResult<()>;

    /// Called once when the app quits; ends sessions cleanly.
    async fn shutdown(&self) {}

    /// Developer hooks (simulations). Real backends usually leave this unsupported.
    async fn debug_action(&self, action: &str) -> BackendResult<()> {
        Err(BackendError::unsupported(format!(
            "Unknown debug action: {action}"
        )))
    }
}
