use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use tauri::webview::Color;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

use crate::commands::BackendState;
use crate::types::{HostErrorEvent, SessionCommand};

pub const MAIN: &str = "main";
pub const HOST_OVERLAY: &str = "host-overlay";
const OVERLAY_WIDTH: f64 = 600.0;
const OVERLAY_HEIGHT: f64 = 64.0;

pub fn session_label(session_id: &str) -> String {
    format!("session-{session_id}")
}

pub fn incoming_label(request_id: &str) -> String {
    format!("incoming-{request_id}")
}

fn route(path: &str) -> WebviewUrl {
    WebviewUrl::App(format!("index.html#/{path}").into())
}

fn backend(app: &AppHandle) -> Option<BackendState> {
    app.try_state::<BackendState>().map(|s| s.inner().clone())
}

static MAIN_SHOWN: AtomicBool = AtomicBool::new(false);

/// Shows the main window once at launch, as soon as the UI has rendered (or after a timeout).
pub fn show_main_if_hidden(app: &AppHandle) {
    if !MAIN_SHOWN.swap(true, Ordering::Relaxed) {
        show_main(app);
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[cfg(target_os = "macos")]
fn overlay_title_bar(
    builder: WebviewWindowBuilder<'_, tauri::Wry, AppHandle>,
) -> WebviewWindowBuilder<'_, tauri::Wry, AppHandle> {
    builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
}

/// Session windows render at the display's refresh rate (WebKit defaults to about 60 fps, see [`crate::webkit`]).
#[cfg(target_os = "macos")]
fn full_refresh_rate<'a>(
    app: &AppHandle,
    builder: WebviewWindowBuilder<'a, tauri::Wry, AppHandle>,
) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    struct Config(objc2::rc::Retained<objc2_web_kit::WKWebViewConfiguration>);
    // SAFETY: created on the main thread and only used by the window builder, which hands it back to the main thread.
    unsafe impl Send for Config {}
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let make = move || {
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            let _ = tx.send(Config(crate::webkit::full_refresh_rate_configuration(mtm)));
        }
    };
    if objc2::MainThreadMarker::new().is_some() {
        make();
    } else if app.run_on_main_thread(make).is_err() {
        return builder;
    }
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Config(config)) => builder.with_webview_configuration(config),
        Err(_) => builder,
    }
}

#[cfg(not(target_os = "macos"))]
fn full_refresh_rate<'a>(
    _app: &AppHandle,
    builder: WebviewWindowBuilder<'a, tauri::Wry, AppHandle>,
) -> WebviewWindowBuilder<'a, tauri::Wry, AppHandle> {
    builder
}

#[cfg(not(target_os = "macos"))]
fn overlay_title_bar(
    builder: WebviewWindowBuilder<'_, tauri::Wry, AppHandle>,
) -> WebviewWindowBuilder<'_, tauri::Wry, AppHandle> {
    builder
}

pub fn open_session(
    app: &AppHandle,
    session_id: &str,
    device_id: &str,
) -> tauri::Result<WebviewWindow> {
    let label = session_label(session_id);
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.set_focus();
        return Ok(window);
    }
    let title = format!("{} - RemoteControl", rc_proto::id::format_id(device_id));
    let builder = WebviewWindowBuilder::new(app, &label, route(&format!("session/{session_id}")))
        .title(title)
        .inner_size(1280.0, 800.0)
        .min_inner_size(640.0, 400.0)
        .center()
        .prevent_overflow()
        .background_color(Color(11, 11, 13, 255))
        .focused(true);
    let window = overlay_title_bar(full_refresh_rate(app, builder)).build()?;
    let handle = app.clone();
    let session_id = session_id.to_string();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            let Some(backend) = backend(&handle) else {
                return;
            };
            let session_id = session_id.clone();
            tauri::async_runtime::spawn(async move {
                let _ = backend
                    .session_command(session_id.clone(), SessionCommand::Disconnect)
                    .await;
                let _ = backend
                    .session_command(session_id, SessionCommand::Disconnect)
                    .await;
            });
        }
    });
    Ok(window)
}

pub fn open_incoming(app: &AppHandle, request_id: &str) {
    let label = incoming_label(request_id);
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
        return;
    }
    let builder = WebviewWindowBuilder::new(app, &label, route(&format!("incoming/{request_id}")))
        .title("Incoming connection - RemoteControl")
        .inner_size(420.0, 340.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .center()
        .focused(false)
        // One click on Accept is enough even though the prompt never takes focus; the arm delay still applies.
        .accept_first_mouse(true)
        .disable_drag_drop_handler();
    match overlay_title_bar(builder).build() {
        Ok(window) => {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
            let handle = app.clone();
            let request_id = request_id.to_string();
            window.on_window_event(move |event| {
                if let WindowEvent::Destroyed = event {
                    let Some(backend) = backend(&handle) else {
                        return;
                    };
                    let request_id = request_id.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = backend.incoming_respond(request_id, false, None).await;
                    });
                }
            });
        }
        Err(e) => tracing::error!("could not open the incoming request window: {e}"),
    }
}

pub fn close_incoming(app: &AppHandle, request_id: &str) {
    if let Some(window) = app.get_webview_window(&incoming_label(request_id)) {
        let _ = window.destroy();
    }
}

pub fn close_incoming_later(app: &AppHandle, request_id: String) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        close_incoming(&app, &request_id);
    });
}

static HOST_SESSIONS_VISIBLE: AtomicBool = AtomicBool::new(false);
static OVERLAY_LINGER: Mutex<Option<Instant>> = Mutex::new(None);
const ERROR_LINGER: Duration = Duration::from_secs(10);

/// Keeps the overlay visible for a while after a sharing error, even when no session is left.
static HOST_ERROR: Mutex<Option<HostErrorEvent>> = Mutex::new(None);

/// The last host session error while the overlay still shows it. The overlay may load after the error happened.
pub fn current_host_error() -> Option<HostErrorEvent> {
    let lingering = OVERLAY_LINGER
        .lock()
        .is_some_and(|until| until > Instant::now());
    if lingering {
        HOST_ERROR.lock().clone()
    } else {
        None
    }
}

pub fn show_host_error(app: &AppHandle, error: &HostErrorEvent) {
    *HOST_ERROR.lock() = Some(error.clone());
    *OVERLAY_LINGER.lock() = Some(Instant::now() + ERROR_LINGER);
    if app.get_webview_window(HOST_OVERLAY).is_none()
        && let Err(e) = open_host_overlay(app)
    {
        tracing::error!("could not open the host overlay: {e}");
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(ERROR_LINGER + Duration::from_millis(100)).await;
        sync_host_overlay(&app, HOST_SESSIONS_VISIBLE.load(Ordering::Relaxed));
    });
}

pub fn sync_host_overlay(app: &AppHandle, show: bool) {
    HOST_SESSIONS_VISIBLE.store(show, Ordering::Relaxed);
    let lingering = OVERLAY_LINGER
        .lock()
        .is_some_and(|until| until > Instant::now());
    let show = show || lingering;
    match (show, app.get_webview_window(HOST_OVERLAY)) {
        (true, None) => {
            if let Err(e) = open_host_overlay(app) {
                tracing::error!("could not open the host overlay: {e}");
            }
        }
        (false, Some(window)) => {
            let _ = window.destroy();
        }
        (true, Some(window)) if !window.is_visible().unwrap_or(true) => {
            let _ = window.show();
        }
        _ => {}
    }
}

fn overlay_position(app: &AppHandle) -> (f64, f64) {
    match app.primary_monitor() {
        Ok(Some(monitor)) => {
            let scale = monitor.scale_factor();
            let area = monitor.work_area();
            let x = area.position.x as f64 / scale
                + (area.size.width as f64 / scale - OVERLAY_WIDTH) / 2.0;
            let y = area.position.y as f64 / scale + 8.0;
            (x.max(0.0), y.max(0.0))
        }
        _ => (240.0, 40.0),
    }
}

fn open_host_overlay(app: &AppHandle) -> tauri::Result<()> {
    let (x, y) = overlay_position(app);
    WebviewWindowBuilder::new(app, HOST_OVERLAY, route("host-overlay"))
        .title("RemoteControl")
        .inner_size(OVERLAY_WIDTH, OVERLAY_HEIGHT)
        .position(x, y)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        // Stop must work with the first click while another app is in front.
        .accept_first_mouse(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .visible_on_all_workspaces(true)
        .disable_drag_drop_handler()
        .build()?;
    Ok(())
}
