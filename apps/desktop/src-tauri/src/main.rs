#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Some(code) = remotecontrol_lib::run_service() {
        return code;
    }
    remotecontrol_lib::run();
    ExitCode::SUCCESS
}
