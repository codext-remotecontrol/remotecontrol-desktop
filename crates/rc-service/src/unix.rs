//! What macOS and Linux share.

use std::fs::File;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{Error, Layout, Result, Stop, failed};

pub fn user_id() -> String {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }.to_string()
}

/// Opens a file from a folder another user controls: a plain file, never a link or a pipe.
pub fn open_untrusted(path: &Path) -> std::io::Result<File> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a file"));
    }
    Ok(file)
}

/// Runs a system tool and returns its output; its error text becomes the error.
pub fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| Error::Io(program.into(), e))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(failed(format!(
        "{program}: {}",
        err.trim().chars().take(300).collect::<String>()
    )))
}

/// The administrator prompt may leave the real user id at the caller's; tools like `ditto` go by it.
pub fn become_root() -> Result<()> {
    // SAFETY: plain system calls.
    if unsafe { libc::geteuid() } != 0 || unsafe { libc::setgid(0) | libc::setuid(0) } != 0 {
        return Err(failed("administrator rights are needed"));
    }
    Ok(())
}

pub fn folder(path: &Path, mode: u32, owner: u32) -> Result<()> {
    let io = |e| Error::Io(path.display().to_string(), e);
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(failed(format!("{} is in the way", path.display()))),
        Err(_) => std::fs::create_dir(path).map_err(io)?,
    }
    std::os::unix::fs::lchown(path, Some(owner), Some(0)).map_err(io)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(io)
}

/// The service's folders. The base belongs to root, so nobody else can put anything in the way.
pub fn folders(layout: &Layout, owner: &str) -> Result<()> {
    let owner: u32 = owner.parse().map_err(|_| failed("unknown user"))?;
    folder(&layout.base, 0o755, 0)?;
    folder(&layout.state(), 0o700, 0)?;
    // Another owner before: their settings are not for the new one.
    if std::fs::symlink_metadata(layout.inbox()).is_ok_and(|m| m.uid() != owner) {
        std::fs::remove_dir_all(layout.inbox())
            .map_err(|e| Error::Io(layout.inbox().display().to_string(), e))?;
    }
    folder(&layout.inbox(), 0o700, owner)
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

/// Ends on SIGTERM or SIGINT.
pub fn stop_on_signal() -> Stop {
    let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler only stores an atomic.
    unsafe {
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
    Stop::new(|| STOP.load(Ordering::Relaxed))
}
