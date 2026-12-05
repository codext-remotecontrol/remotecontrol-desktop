pub mod backend;
pub mod commands;
pub mod engine_backend;
pub mod h264;
pub mod mock;
pub mod secrets;
pub mod shell;
pub mod tray;
pub mod types;
pub mod video;
pub mod windows;

use std::sync::Arc;

use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_window_state::StateFlags;

use crate::commands::BackendState;
use crate::types::SettingsPatch;

pub const BACKGROUND_ARG: &str = "--background";

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,remotecontrol=info,remotecontrol_lib=info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}

fn window_state_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_window_state::Builder::new()
        .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
        .map_label(|label| if label.starts_with("session-") { "session" } else { label })
        .with_filter(|label| label == windows::MAIN || label == "session")
        .build()
}

fn sync_launch_at_login(app: &tauri::AppHandle, backend: BackendState) {
    let enabled = match app.autolaunch().is_enabled() {
        Ok(enabled) => enabled,
        Err(e) => {
            tracing::warn!("could not read the login item: {e}");
            return;
        }
    };
    tauri::async_runtime::spawn(async move {
        let Ok(settings) = backend.get_settings().await else { return };
        if settings.launch_at_login != enabled {
            let _ = backend.update_settings(SettingsPatch { launch_at_login: Some(enabled), ..Default::default() }).await;
        }
    });
}

fn use_mock_backend() -> bool {
    std::env::var("RC_MOCK").is_ok_and(|v| !v.is_empty() && v != "0")
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let data_dir = app.path().app_data_dir().ok();
    let shell = Arc::new(shell::TauriShell::new(handle.clone()));
    let simulated_backend = use_mock_backend();
    let backend: BackendState = if simulated_backend {
        tracing::info!("using the simulated backend (RC_MOCK)");
        Arc::new(mock::MockBackend::new(shell, data_dir.map(|d| d.join("mock"))))
    } else {
        let data_dir = data_dir.ok_or("no application data folder")?;
        let engine = tauri::async_runtime::block_on(async move { engine_backend::EngineBackend::new(shell, data_dir) })?;
        Arc::new(engine)
    };
    app.manage(backend.clone());

    let state = tauri::async_runtime::block_on(backend.app_state()).ok();
    let language = tauri::async_runtime::block_on(backend.get_settings()).map(|s| s.language).unwrap_or_default();
    tray::init(&handle, state, language, simulated_backend)?;
    sync_launch_at_login(&handle, backend);

    if !std::env::args().any(|a| a == BACKGROUND_ARG) {
        windows::show_main(&handle);
    }
    Ok(())
}

pub fn run() {
    init_logging();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|a| a == BACKGROUND_ARG) {
                windows::show_main(app);
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![BACKGROUND_ARG])))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(window_state_plugin())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .on_window_event(|window, event| {
            if window.label() == windows::MAIN
                && let WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_state,
            commands::get_settings,
            commands::update_settings,
            commands::refresh_one_time_password,
            commands::set_permanent_password,
            commands::test_relay,
            commands::request_permission,
            commands::open_permission_settings,
            commands::copy_text,
            commands::list_devices,
            commands::save_device,
            commands::remove_device,
            commands::presence,
            commands::connect,
            commands::session_attach,
            commands::session_input,
            commands::session_command,
            commands::session_retry_with_password,
            commands::accept_host_key_change,
            commands::incoming_get,
            commands::incoming_respond,
            commands::host_session_update,
            commands::host_session_disconnect,
            commands::host_chat,
            commands::debug_action,
        ])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("error while building RemoteControl");

    app.run(on_run_event);
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn on_run_event(app: &tauri::AppHandle, event: RunEvent) {
    match event {
        RunEvent::Exit => {
            if let Some(backend) = app.try_state::<BackendState>() {
                let backend = backend.inner().clone();
                tauri::async_runtime::block_on(async move { backend.shutdown().await });
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => windows::show_main(app),
        _ => {}
    }
}
