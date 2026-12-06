//! Linux backend for X11 sessions: MIT-SHM capture with XDamage, XTest input, XFixes cursor, OpenH264.
//!
//! Wayland sessions are detected (including X11 apps running on XWayland, which only see their own windows) and
//! reported as [`MediaError::Unsupported`] with [`WAYLAND`] so the UI can explain what to do.

mod capture;
mod cursor;
mod display;
mod input;
mod keymap;
#[path = "../scale.rs"]
mod scale;
#[cfg(test)]
mod tests;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::*;

pub const WAYLAND: &str = "Wayland session: screen sharing and remote control need an X11 session for now (log in with \"Ubuntu on Xorg\" or another X11 session)";
pub const NO_DISPLAY: &str = "no graphical session found (DISPLAY is not set)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Session {
    X11,
    Wayland,
    None,
}

/// Session type from the environment: `XDG_SESSION_TYPE`, `DISPLAY`, `WAYLAND_DISPLAY`.
pub(crate) fn session_from_env(
    session_type: Option<&str>,
    display: Option<&str>,
    wayland: Option<&str>,
) -> Session {
    let set = |v: Option<&str>| v.is_some_and(|s| !s.is_empty());
    if session_type.is_some_and(|t| t.eq_ignore_ascii_case("wayland")) {
        return Session::Wayland;
    }
    if set(display) {
        return Session::X11;
    }
    if set(wayland) {
        Session::Wayland
    } else {
        Session::None
    }
}

fn session() -> Session {
    let get = |k: &str| std::env::var(k).ok();
    session_from_env(
        get("XDG_SESSION_TYPE").as_deref(),
        get("DISPLAY").as_deref(),
        get("WAYLAND_DISPLAY").as_deref(),
    )
}

/// An X connection to a real X11 desktop, or the reason there is none.
pub(crate) fn connect() -> Result<(RustConnection, usize)> {
    match session() {
        Session::Wayland => return Err(MediaError::Unsupported(WAYLAND)),
        Session::None => return Err(MediaError::Unsupported(NO_DISPLAY)),
        Session::X11 => {}
    }
    let (conn, screen) =
        x11rb::connect(None).map_err(|e| MediaError::Other(anyhow::anyhow!("X11 connect: {e}")))?;
    if has_extension(&conn, b"XWAYLAND") {
        return Err(MediaError::Unsupported(WAYLAND));
    }
    Ok((conn, screen))
}

pub(crate) fn has_extension(conn: &RustConnection, name: &[u8]) -> bool {
    conn.query_extension(name)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some_and(|r| r.present)
}

pub(crate) fn x_err(context: &str, e: impl std::fmt::Display) -> MediaError {
    MediaError::Other(anyhow::anyhow!("{context}: {e}"))
}

pub(crate) fn root(conn: &RustConnection, screen: usize) -> u32 {
    conn.setup().roots[screen].root
}

/// FNV-1a, used for stable ids.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub fn displays() -> Result<Vec<DisplayInfo>> {
    let (conn, screen) = connect()?;
    display::monitors(&conn, screen)
}

pub fn open_capturer(opts: &CaptureOptions) -> Result<Box<dyn Capturer>> {
    Ok(Box::new(capture::X11Capturer::new(opts)?))
}

pub fn refresh_rate(display: u32) -> Option<u32> {
    let (conn, screen) = connect().ok()?;
    display::refresh_rate(&conn, screen, display)
}

pub fn open_encoder(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    #[cfg(feature = "openh264")]
    {
        Ok(Box::new(crate::openh264_codec::OpenH264Encoder::new(cfg)?))
    }
    #[cfg(not(feature = "openh264"))]
    {
        let _ = cfg;
        Err(MediaError::Unsupported("no H.264 encoder in this build"))
    }
}

pub fn open_injector() -> Result<Box<dyn InputInjector>> {
    Ok(Box::new(input::XTestInjector::new()?))
}

pub fn open_cursor_tracker() -> Result<Box<dyn CursorTracker>> {
    Ok(Box::new(cursor::X11Cursor::new()?))
}

pub fn permission(_kind: PermissionKind) -> PermissionState {
    PermissionState::NotNeeded
}

pub fn request_permission(_kind: PermissionKind) {}

pub fn open_permission_settings(_kind: PermissionKind) {}

pub fn device_name() -> String {
    if let Ok(info) = std::fs::read_to_string("/etc/machine-info")
        && let Some(name) = info
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_HOSTNAME="))
    {
        let name = name.trim().trim_matches('"').trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    if let Ok(name) = std::fs::read_to_string("/etc/hostname") {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
        if !name.is_empty() {
            return name;
        }
    }
    "Linux".into()
}
