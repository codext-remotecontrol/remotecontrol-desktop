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
    "qr_code",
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
    "login_screen_enable",
    "list_history",
    "clear_history",
    "wake_device",
    "save_screenshot",
    "second_factor_setup",
    "second_factor_enable",
    "second_factor_disable",
    "forget_trusted_devices",
    "list_approved_devices",
    "forget_approved_device",
    "login_screen_disable",
    "debug_action",
    "ui_ready",
    "log_metric",
];

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Without this section the window server refuses input before anyone has logged in (docs/SERVICE.md).
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__CGPreLoginApp,__cgpreloginapp,/dev/null"
        );
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run the Tauri build script");
}
