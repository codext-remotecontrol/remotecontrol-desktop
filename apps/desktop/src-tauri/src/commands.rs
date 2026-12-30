//! Every command the UI can invoke. Each one delegates to the [`Backend`]; shell-level work (windows, clipboard,
//! login item) happens here.

use std::collections::HashMap;
use std::sync::Arc;

use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::backend::{Backend, BackendError, SessionSink};
use crate::history::HistoryEntry;
use crate::types::*;
use crate::{tray, windows};

pub type BackendState = Arc<dyn Backend>;
type Result<T> = std::result::Result<T, BackendError>;
type Backends<'a> = State<'a, BackendState>;

#[tauri::command]
pub async fn app_state(backend: Backends<'_>) -> Result<AppState> {
    let mut state = backend.app_state().await?;
    state.host_error = windows::current_host_error();
    Ok(state)
}

#[tauri::command]
pub async fn get_settings(backend: Backends<'_>) -> Result<Settings> {
    backend.get_settings().await
}

pub fn set_launch_at_login(app: &AppHandle, enabled: bool) -> std::result::Result<(), String> {
    let autostart = app.autolaunch();
    if autostart.is_enabled().unwrap_or(!enabled) == enabled {
        return Ok(());
    }
    if enabled {
        autostart.enable()
    } else {
        autostart.disable()
    }
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    backend: Backends<'_>,
    patch: SettingsPatch,
) -> Result<Settings> {
    if patch.touches_security() {
        refuse_while_shared(&**backend).await?;
    }
    if let Some(on) = patch.keep_awake {
        let language = tray::current_language(&app);
        backend.allow_keep_awake(on, language).await?;
    }
    let launch = match patch.launch_at_login {
        Some(enabled) => Some((enabled, backend.get_settings().await?.launch_at_login)),
        None => None,
    };
    let settings = backend.update_settings(patch).await?;
    if let Some((enabled, previous)) = launch
        && let Err(e) = set_launch_at_login(&app, enabled)
    {
        let revert = SettingsPatch {
            launch_at_login: Some(previous),
            ..Default::default()
        };
        let _ = backend.update_settings(revert).await;
        return Err(BackendError::internal(format!(
            "Could not change the login item: {e}"
        )));
    }
    tray::set_language(&app, settings.language);
    Ok(settings)
}

#[tauri::command]
pub async fn refresh_one_time_password(backend: Backends<'_>) -> Result<String> {
    backend.refresh_one_time_password().await
}

#[tauri::command]
pub async fn set_permanent_password(backend: Backends<'_>, password: Option<String>) -> Result<()> {
    refuse_while_shared(&**backend).await?;
    backend.set_permanent_password(password).await
}

#[tauri::command]
pub async fn test_relay(backend: Backends<'_>, url: String) -> Result<RelayTest> {
    backend.test_relay(url).await
}

#[tauri::command]
pub async fn request_permission(backend: Backends<'_>, kind: PermissionKind) -> Result<()> {
    backend.request_permission(kind).await
}

#[tauri::command]
pub async fn open_permission_settings(backend: Backends<'_>, kind: PermissionKind) -> Result<()> {
    backend.open_permission_settings(kind).await
}

#[tauri::command]
pub async fn copy_text(app: AppHandle, text: String) -> Result<()> {
    app.clipboard()
        .write_text(text)
        .map_err(|e| BackendError::internal(format!("Could not copy: {e}")))
}

#[tauri::command]
pub async fn list_devices(backend: Backends<'_>) -> Result<Vec<SavedDevice>> {
    backend.list_devices().await
}

#[tauri::command]
pub async fn save_device(
    request: Request<'_>,
    backend: Backends<'_>,
    id: String,
    name: Option<String>,
    password: Option<String>,
    pinned: Option<bool>,
    group: Option<String>,
) -> Result<SavedDevice> {
    let given =
        |key: &str| matches!(request.body(), InvokeBody::Json(args) if args.get(key).is_some());
    let request = SaveDeviceRequest {
        id,
        name,
        password: given("password").then_some(password),
        pinned,
        group: given("group").then_some(group),
    };
    backend.save_device(request).await
}

#[tauri::command]
pub async fn remove_device(backend: Backends<'_>, id: String) -> Result<()> {
    backend.remove_device(id).await
}

#[tauri::command]
pub async fn presence(
    backend: Backends<'_>,
    ids: Vec<String>,
) -> Result<HashMap<String, Presence>> {
    backend.presence(ids).await
}

#[tauri::command]
pub async fn list_history(backend: Backends<'_>) -> Result<Vec<HistoryEntry>> {
    backend.list_history().await
}

/// The history is a security log: whoever controls this computer right now can't erase it.
#[tauri::command]
pub async fn clear_history(backend: Backends<'_>) -> Result<()> {
    refuse_while_shared(&**backend).await?;
    backend.clear_history().await
}

#[tauri::command]
pub async fn save_screenshot(
    backend: Backends<'_>,
    session_id: String,
    png: String,
) -> Result<String> {
    backend.save_screenshot(session_id, png).await
}

#[tauri::command]
pub async fn wake_device(backend: Backends<'_>, id: String) -> Result<()> {
    backend.wake_device(id).await
}

#[tauri::command]
pub async fn connect(
    app: AppHandle,
    backend: Backends<'_>,
    id: String,
    password: Option<String>,
    remember: Option<bool>,
) -> Result<ConnectResult> {
    let session_id = backend
        .connect(id.clone(), password, remember.unwrap_or(false))
        .await?;
    let device_id = rc_proto::id::normalize_id(&id).unwrap_or(id);
    if let Err(e) = windows::open_session(&app, &session_id, &device_id) {
        let _ = backend
            .session_command(session_id, SessionCommand::Disconnect)
            .await;
        return Err(BackendError::internal(format!(
            "Could not open the session window: {e}"
        )));
    }
    Ok(ConnectResult { session_id })
}

#[tauri::command]
pub async fn session_attach(
    backend: Backends<'_>,
    session_id: String,
    events: Channel<InvokeResponseBody>,
    video: Channel<InvokeResponseBody>,
) -> Result<SessionSnapshot> {
    backend
        .session_attach(session_id, SessionSink::new(events, video))
        .await
}

#[tauri::command]
pub async fn session_input(
    backend: Backends<'_>,
    session_id: String,
    events: Vec<InputEvent>,
) -> Result<()> {
    backend.session_input(session_id, events).await
}

#[tauri::command]
pub async fn session_command(
    backend: Backends<'_>,
    session_id: String,
    command: SessionCommand,
) -> Result<()> {
    backend.session_command(session_id, command).await
}

#[tauri::command]
pub async fn session_retry_with_password(
    backend: Backends<'_>,
    session_id: String,
    password: String,
    remember: Option<bool>,
) -> Result<()> {
    backend
        .session_retry_with_password(session_id, password, remember.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn accept_host_key_change(backend: Backends<'_>, session_id: String) -> Result<()> {
    backend.accept_host_key_change(session_id).await
}

#[tauri::command]
pub async fn incoming_get(backend: Backends<'_>, request_id: String) -> Result<IncomingRequest> {
    backend.incoming_get(request_id).await
}

#[tauri::command]
pub async fn incoming_respond(
    app: AppHandle,
    window: tauri::WebviewWindow,
    backend: Backends<'_>,
    request_id: String,
    accept: bool,
    permissions: Option<Permissions>,
) -> Result<()> {
    if window.label() != windows::incoming_label(&request_id) {
        return Err(BackendError::new(
            BackendError::INVALID_ARGUMENT,
            "Only the request's own prompt can answer it",
        ));
    }
    let result = backend
        .incoming_respond(request_id.clone(), accept, permissions)
        .await;
    windows::close_incoming(&app, &request_id);
    result
}

#[tauri::command]
pub async fn host_session_update(
    backend: Backends<'_>,
    session_id: String,
    permissions: Permissions,
) -> Result<()> {
    backend.host_session_update(session_id, permissions).await
}

#[tauri::command]
pub async fn host_session_disconnect(backend: Backends<'_>, session_id: String) -> Result<()> {
    backend.host_session_disconnect(session_id).await
}

#[tauri::command]
pub async fn host_chat(backend: Backends<'_>, session_id: String, text: String) -> Result<()> {
    backend.host_chat(session_id, text).await
}

#[tauri::command]
pub fn qr_code(text: String) -> Result<String> {
    crate::second_factor::qr_svg(&text)
}

#[tauri::command]
pub async fn second_factor_setup(backend: Backends<'_>) -> Result<SecondFactorSetup> {
    refuse_while_shared(&**backend).await?;
    backend.second_factor_setup().await
}

#[tauri::command]
pub async fn second_factor_enable(backend: Backends<'_>, code: String) -> Result<()> {
    refuse_while_shared(&**backend).await?;
    backend.second_factor_enable(code).await
}

#[tauri::command]
pub async fn second_factor_disable(backend: Backends<'_>) -> Result<()> {
    refuse_while_shared(&**backend).await?;
    backend.second_factor_disable().await
}

#[tauri::command]
pub async fn login_screen_enable(app: AppHandle, backend: Backends<'_>) -> Result<()> {
    refuse_while_shared(&**backend).await?;
    backend
        .set_login_screen(true, tray::current_language(&app))
        .await?;
    // After the login the app has to be there to take over.
    set_launch_at_login(&app, true).map_err(BackendError::internal)?;
    let patch = SettingsPatch {
        launch_at_login: Some(true),
        ..Default::default()
    };
    backend.update_settings(patch).await?;
    Ok(())
}

#[tauri::command]
pub async fn login_screen_disable(app: AppHandle, backend: Backends<'_>) -> Result<()> {
    refuse_while_shared(&**backend).await?;
    backend
        .set_login_screen(false, tray::current_language(&app))
        .await
}

#[tauri::command]
pub async fn forget_trusted_devices(backend: Backends<'_>) -> Result<()> {
    backend.forget_trusted_devices().await
}

#[tauri::command]
pub async fn list_approved_devices(backend: Backends<'_>) -> Result<Vec<ApprovedDevice>> {
    backend.list_approved_devices().await
}

#[tauri::command]
pub async fn forget_approved_device(backend: Backends<'_>, fingerprint: String) -> Result<()> {
    backend.forget_approved_device(fingerprint).await
}

#[tauri::command]
pub async fn debug_action(backend: Backends<'_>, action: String) -> Result<()> {
    if !cfg!(debug_assertions) {
        return Err(BackendError::unsupported(
            "Developer actions are only available in development builds",
        ));
    }
    backend.debug_action(&action).await
}

/// A window finished its first render. The main window is shown only now, so it never flashes empty.
#[tauri::command]
pub fn ui_ready(app: AppHandle, window: tauri::WebviewWindow) {
    let ms = crate::uptime().as_millis() as u64;
    tracing::info!(window = window.label(), ms, "ui ready");
    if window.label() == windows::MAIN && !crate::launched_in_background() {
        windows::show_main_if_hidden(&app);
    }
}

/// Timings measured in the UI (connect to first picture, decode times), for logs and diagnostics.
#[tauri::command]
pub fn log_metric(name: String, ms: f64) {
    tracing::info!(%name, ms, "metric");
}

/// While someone controls this computer they could change how it accepts connections; those settings wait.
async fn refuse_while_shared(backend: &dyn Backend) -> Result<()> {
    if backend.app_state().await?.host_sessions.is_empty() {
        Ok(())
    } else {
        Err(BackendError::new(
            BackendError::LOCKED,
            "Security settings can't be changed while someone is connected to this computer",
        ))
    }
}
