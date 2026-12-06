//! Restart and lock this computer on behalf of a remote viewer.

use crate::{MediaError, Result};

/// Restarts the computer like the user would from the system menu: apps may still ask to save their work.
pub fn restart() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        // Asks for the Automation permission ("control System Events") the first time; the viewer sees and can
        // answer that prompt.
        run(
            "/usr/bin/osascript",
            &["-e", "tell application \"System Events\" to restart"],
        )
    }
    #[cfg(target_os = "windows")]
    {
        run("shutdown.exe", &["/r", "/t", "0"])
    }
    #[cfg(target_os = "linux")]
    {
        run("systemctl", &["reboot"]).or_else(|_| run("loginctl", &["reboot"]))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(MediaError::Unsupported("restart"))
    }
}

/// Locks the screen; the session keeps running.
pub fn lock_screen() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos_lock()
    }
    #[cfg(target_os = "windows")]
    {
        // SAFETY: plain Win32 call without arguments.
        unsafe { windows::Win32::System::Shutdown::LockWorkStation() }
            .map_err(|e| MediaError::Other(anyhow::anyhow!("LockWorkStation: {e}")))
    }
    #[cfg(target_os = "linux")]
    {
        run("loginctl", &["lock-session"])
            .or_else(|_| run("xdg-screensaver", &["lock"]))
            .or_else(|_| run("dm-tool", &["lock"]))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(MediaError::Unsupported("lock screen"))
    }
}

#[cfg(target_os = "macos")]
fn macos_lock() -> Result<()> {
    // The same call the Lock Screen menu item makes (login.framework); there is no public API for it.
    const LOGIN: &std::ffi::CStr = c"/System/Library/PrivateFrameworks/login.framework/login";
    const SYMBOL: &std::ffi::CStr = c"SACLockScreenImmediate";
    unsafe extern "C" {
        fn dlopen(path: *const std::ffi::c_char, mode: i32) -> *mut std::ffi::c_void;
        fn dlsym(
            handle: *mut std::ffi::c_void,
            name: *const std::ffi::c_char,
        ) -> *mut std::ffi::c_void;
    }
    const RTLD_LAZY: i32 = 1;
    // SAFETY: dlopen/dlsym with valid C strings; the symbol is a function without arguments returning int.
    unsafe {
        let handle = dlopen(LOGIN.as_ptr(), RTLD_LAZY);
        if !handle.is_null() {
            let sym = dlsym(handle, SYMBOL.as_ptr());
            if !sym.is_null() {
                let lock: extern "C" fn() -> i32 = std::mem::transmute(sym);
                lock();
                return Ok(());
            }
        }
    }
    // Sleeping the display locks it when the user requires the password right after sleep (the default).
    run("/usr/bin/pmset", &["displaysleepnow"])
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn run(program: &str, args: &[&str]) -> Result<()> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| MediaError::Other(anyhow::anyhow!("{program}: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let err = err.trim();
    Err(MediaError::Other(anyhow::anyhow!(
        "{}",
        if err.is_empty() {
            format!("{program} failed ({})", out.status)
        } else {
            format!("{program}: {}", err.chars().take(200).collect::<String>())
        }
    )))
}
