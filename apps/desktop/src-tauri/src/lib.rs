pub mod backend;
#[cfg(feature = "bench")]
mod bench;
pub mod commands;
pub mod engine_backend;
pub mod h264;
pub mod history;
pub mod login_host;
pub mod login_screen;
pub mod mock;
pub mod second_factor;
pub mod secrets;
pub mod shell;
pub mod tray;
pub mod types;
pub mod video;
#[cfg(target_os = "macos")]
mod webkit;
pub mod windows;

use std::sync::Arc;

use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_window_state::StateFlags;
#[cfg(target_os = "macos")]
use {
    objc2::{class, msg_send, rc::Retained, runtime::AnyObject},
    objc2_foundation::{NSNotification, NSNotificationCenter, NSString},
};

use crate::commands::BackendState;
use crate::types::SettingsPatch;

pub const BACKGROUND_ARG: &str = "--background";

static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// The user quit the app; otherwise it ends with the login session and the login screen host takes over.
pub static QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An update is installed and the app comes right back.
pub static RESTARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Time since the process started (startup measurements).
pub fn uptime() -> std::time::Duration {
    STARTED.get_or_init(std::time::Instant::now).elapsed()
}

pub fn launched_in_background() -> bool {
    std::env::args().any(|a| a == BACKGROUND_ARG)
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "warn,remotecontrol=info,remotecontrol_lib=info,rc_service=info",
        )
    });
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

fn window_state_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_window_state::Builder::new()
        .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
        .map_label(|label| {
            if label.starts_with("session-") {
                "session"
            } else {
                label
            }
        })
        .with_filter(|label| label == windows::MAIN || label == "session")
        .build()
}

#[cfg_attr(feature = "bench", allow(dead_code))]
fn sync_launch_at_login(app: &tauri::AppHandle, backend: BackendState) {
    let enabled = match app.autolaunch().is_enabled() {
        Ok(enabled) => enabled,
        Err(e) => {
            tracing::warn!("could not read the login item: {e}");
            return;
        }
    };
    tauri::async_runtime::spawn(async move {
        let Ok(settings) = backend.get_settings().await else {
            return;
        };
        if settings.launch_at_login != enabled {
            let _ = backend
                .update_settings(SettingsPatch {
                    launch_at_login: Some(enabled),
                    ..Default::default()
                })
                .await;
        }
    });
}

fn use_mock_backend() -> bool {
    cfg!(debug_assertions) && std::env::var("RC_MOCK").is_ok_and(|v| !v.is_empty() && v != "0")
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    watch_logout();
    let handle = app.handle().clone();
    let data_dir = app.path().app_data_dir().ok();
    let shell = Arc::new(shell::TauriShell::new(handle.clone()));
    let simulated_backend = use_mock_backend();
    let backend: BackendState = if simulated_backend {
        tracing::info!("using the simulated backend (RC_MOCK)");
        Arc::new(mock::MockBackend::new(
            shell,
            data_dir.map(|d| d.join("mock")),
        ))
    } else {
        let data_dir = data_dir.ok_or("no application data folder")?;
        let engine = tauri::async_runtime::block_on(async move {
            engine_backend::EngineBackend::new(shell, data_dir)
        })?;
        Arc::new(engine)
    };
    app.manage(backend.clone());

    let state = tauri::async_runtime::block_on(backend.app_state()).ok();
    let language = tauri::async_runtime::block_on(backend.get_settings())
        .map(|s| s.language)
        .unwrap_or_default();
    tray::init(
        &handle,
        state,
        language,
        simulated_backend && cfg!(debug_assertions),
    )?;
    // A bench build shares the installed app's login item; it leaves it alone.
    #[cfg(feature = "bench")]
    bench::start(&handle, backend);
    #[cfg(not(feature = "bench"))]
    sync_launch_at_login(&handle, backend);

    if !launched_in_background() {
        let handle = handle.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            windows::show_main_if_hidden(&handle);
        });
    }
    tracing::info!(ms = uptime().as_millis() as u64, "setup done");
    Ok(())
}

/// The command lines of the login screen service; `None` starts the app.
pub fn run_service() -> Option<std::process::ExitCode> {
    rc_service::handle_args(env!("CARGO_PKG_VERSION"), login_host::run)
}

pub fn run() {
    let _ = uptime();
    init_logging();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|a| a == BACKGROUND_ARG) {
                windows::show_main(app);
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![BACKGROUND_ARG]),
        ))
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
            commands::list_history,
            commands::clear_history,
            commands::wake_device,
            commands::save_screenshot,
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
            commands::qr_code,
            commands::second_factor_setup,
            commands::second_factor_enable,
            commands::second_factor_disable,
            commands::forget_trusted_devices,
            commands::list_approved_devices,
            commands::forget_approved_device,
            commands::login_screen_enable,
            commands::login_screen_disable,
            commands::debug_action,
            commands::ui_ready,
            commands::log_metric,
        ])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("error while building RemoteControl");

    app.run(on_run_event);
}

/// Every way to quit the app looks the same when it exits, so remember that the system announced a logout or shutdown.
#[cfg(target_os = "macos")]
fn watch_logout() {
    let seen = block2::RcBlock::new(|_: std::ptr::NonNull<NSNotification>| {
        QUIT.store(false, std::sync::atomic::Ordering::Relaxed);
    });
    QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
    let name = NSString::from_str("NSWorkspaceWillPowerOffNotification");
    // SAFETY: both getters take nothing and return shared objects; the observer lives as long as the app.
    unsafe {
        let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
        let center: Retained<NSNotificationCenter> = msg_send![&workspace, notificationCenter];
        let observer =
            center.addObserverForName_object_queue_usingBlock(Some(&name), None, None, &seen);
        std::mem::forget(observer);
    }
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn on_run_event(app: &tauri::AppHandle, event: RunEvent) {
    match event {
        RunEvent::ExitRequested {
            code: Some(tauri::RESTART_EXIT_CODE),
            ..
        } => RESTARTING.store(true, std::sync::atomic::Ordering::Relaxed),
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

#[cfg(test)]
mod tests {
    /// Tauri refuses a command that is missing in build.rs or in the capabilities of every window, and only at
    /// run time.
    #[test]
    fn every_command_may_be_called() {
        let source = include_str!("lib.rs");
        let handlers = source.split("generate_handler![").nth(1).unwrap();
        let handlers = handlers.split(']').next().unwrap();
        let capabilities = [
            include_str!("../capabilities/main.json"),
            include_str!("../capabilities/session.json"),
            include_str!("../capabilities/incoming.json"),
            include_str!("../capabilities/overlay.json"),
        ]
        .concat();
        let mut count = 0;
        for name in handlers
            .split(',')
            .filter_map(|c| c.trim().strip_prefix("commands::"))
        {
            assert!(
                include_str!("../build.rs").contains(&format!("\"{name}\"")),
                "{name} is missing in build.rs"
            );
            let permission = format!("\"allow-{}\"", name.replace('_', "-"));
            assert!(
                capabilities.contains(&permission),
                "no window may call {name}"
            );
            count += 1;
        }
        assert!(count > 30);
    }
}
