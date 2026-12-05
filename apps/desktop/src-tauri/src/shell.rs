use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

use crate::backend::{AppEvent, Shell};
use crate::types::RequestIdPayload;
use crate::{tray, windows};

pub mod events {
    pub const APP_STATE: &str = "app-state";
    pub const INCOMING_REQUEST: &str = "incoming-request";
    pub const INCOMING_CANCELLED: &str = "incoming-cancelled";
    pub const HOST_CHAT: &str = "host-chat";
    pub const HOST_FILE: &str = "host-file";
    pub const HOST_ERROR: &str = "host-error";
}

/// Forwards backend events to every window and keeps the tray and the helper windows in sync.
pub struct TauriShell {
    app: AppHandle,
}

impl TauriShell {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    fn send<S: serde::Serialize + Clone>(&self, name: &str, payload: S) {
        if let Err(e) = self.app.emit(name, payload) {
            tracing::warn!("could not emit {name}: {e}");
        }
    }
}

impl Shell for TauriShell {
    fn emit(&self, event: AppEvent) {
        match event {
            AppEvent::AppState(state) => {
                self.send(events::APP_STATE, &*state);
                tray::update_state(&self.app, &state);
                windows::sync_host_overlay(&self.app, !state.host_sessions.is_empty());
            }
            AppEvent::IncomingRequest { request_id } => {
                self.send(events::INCOMING_REQUEST, RequestIdPayload { request_id: request_id.clone() });
                windows::open_incoming(&self.app, &request_id);
            }
            AppEvent::IncomingCancelled { request_id } => {
                self.send(events::INCOMING_CANCELLED, RequestIdPayload { request_id: request_id.clone() });
                windows::close_incoming_later(&self.app, request_id);
            }
            AppEvent::HostChat(chat) => self.send(events::HOST_CHAT, chat),
            AppEvent::HostFile(file) => self.send(events::HOST_FILE, file),
            AppEvent::HostError(error) => {
                windows::show_host_error(&self.app);
                notify(&self.app, &error.message);
                self.send(events::HOST_ERROR, error);
            }
        }
    }
}

fn notify(app: &AppHandle, message: &str) {
    let title = match tray::current_language(app) {
        crate::types::Language::De => "Bildschirm kann nicht geteilt werden",
        _ => "This screen can't be shared",
    };
    if let Err(e) = app.notification().builder().title(title).body(message).show() {
        tracing::warn!("could not show a notification: {e}");
    }
}
