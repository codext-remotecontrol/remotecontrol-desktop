const COMMANDS: &[&str] = &[
    "app_state",
    "get_settings",
    "update_settings",
    "refresh_one_time_password",
    "set_permanent_password",
    "test_relay",
    "request_permission",
    "open_permission_settings",
    "copy_text",
    "list_devices",
    "save_device",
    "remove_device",
    "presence",
    "connect",
    "session_attach",
    "session_input",
    "session_command",
    "session_retry_with_password",
    "accept_host_key_change",
    "incoming_get",
    "incoming_respond",
    "host_session_update",
    "host_session_disconnect",
    "host_chat",
    "debug_action",
    "ui_ready",
    "log_metric",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run the Tauri build script");
}
