use tauri::{AppHandle, Emitter, EventTarget};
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
    pub const HISTORY_CHANGED: &str = "history-changed";
}

/// Forwards backend events to every window and keeps the tray and the helper windows in sync.
pub struct TauriShell {
    app: AppHandle,
}

impl TauriShell {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    /// Events go only to the windows that use them (main, the overlay or one prompt).
    fn send_to<S: serde::Serialize + Clone>(&self, labels: &[&str], name: &str, payload: S) {
        for label in labels {
            if let Err(e) =
                self.app
                    .emit_to(EventTarget::webview_window(*label), name, payload.clone())
            {
                tracing::warn!("could not emit {name} to {label}: {e}");
            }
        }
    }
}

impl Shell for TauriShell {
    fn emit(&self, event: AppEvent) {
        match event {
            AppEvent::AppState(mut state) => {
                state.host_error = windows::current_host_error();
                self.send_to(
                    &[windows::MAIN, windows::HOST_OVERLAY],
                    events::APP_STATE,
                    &*state,
                );
                tray::update_state(&self.app, &state);
                windows::sync_host_overlay(&self.app, !state.host_sessions.is_empty());
            }
            AppEvent::IncomingRequest { request_id } => {
                self.send_to(
                    &[windows::MAIN],
                    events::INCOMING_REQUEST,
                    RequestIdPayload {
                        request_id: request_id.clone(),
                    },
                );
                windows::open_incoming(&self.app, &request_id);
            }
            AppEvent::IncomingCancelled { request_id } => {
                let prompt = windows::incoming_label(&request_id);
                self.send_to(
                    &[windows::MAIN, &prompt],
                    events::INCOMING_CANCELLED,
                    RequestIdPayload {
                        request_id: request_id.clone(),
                    },
                );
                windows::close_incoming_later(&self.app, request_id);
            }
            AppEvent::HostChat(chat) => self.send_to(
                &[windows::MAIN, windows::HOST_OVERLAY],
                events::HOST_CHAT,
                chat,
            ),
            AppEvent::HostFile(file) => self.send_to(
                &[windows::MAIN, windows::HOST_OVERLAY],
                events::HOST_FILE,
                file,
            ),
            AppEvent::HostError(error) => {
                windows::show_host_error(&self.app, &error);
                notify(&self.app, &error.message);
                self.send_to(
                    &[windows::MAIN, windows::HOST_OVERLAY],
                    events::HOST_ERROR,
                    error,
                );
            }
            AppEvent::HistoryChanged => self.send_to(&[windows::MAIN], events::HISTORY_CHANGED, ()),
        }
    }
}

fn notify(app: &AppHandle, message: &str) {
    let title = match tray::current_language(app) {
        crate::types::Language::De => "Bildschirm kann nicht geteilt werden",
        _ => "This screen can't be shared",
    };
    if let Err(e) = app
        .notification()
        .builder()
        .title(title)
        .body(message)
        .show()
    {
        tracing::warn!("could not show a notification: {e}");
    }
}
