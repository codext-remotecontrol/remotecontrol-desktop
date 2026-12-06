//! Windows backend: DXGI Desktop Duplication, Media Foundation H.264 (OpenH264 fallback), SendInput with scan
//! codes, GetCursorInfo.
//!
//! Every function that deals in pixels runs with a per-monitor-v2 DPI context on its thread (see [`DpiScope`]), so
//! coordinates are physical pixels no matter how the host process was manifested.

mod capture;
mod cursor;
mod display;
mod encoder;
#[cfg(test)]
mod fake_mft;
mod input;
mod keymap;
#[path = "../scale.rs"]
mod scale;
#[cfg(test)]
mod tests;

use ::windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
use ::windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use ::windows::core::PWSTR;

use crate::*;

/// Switches the calling thread to per-monitor-v2 DPI awareness until dropped.
pub(crate) struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    pub fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

pub(crate) fn win_err(context: &str, e: ::windows::core::Error) -> MediaError {
    MediaError::Other(anyhow::anyhow!("{context}: {e}"))
}

pub(crate) fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

/// FNV-1a, used for stable ids.
pub(crate) fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

thread_local! {
    static ATTACHED_DESKTOP: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn desktop_name(h: ::windows::Win32::System::StationsAndDesktops::HDESK) -> Option<String> {
    use ::windows::Win32::System::StationsAndDesktops::{GetUserObjectInformationW, UOI_NAME};
    let mut buf = [0u16; 128];
    let mut len = 0u32;
    unsafe {
        GetUserObjectInformationW(
            ::windows::Win32::Foundation::HANDLE(h.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 2) as u32,
            Some(&mut len),
        )
        .ok()?;
    }
    Some(wide_to_string(&buf))
}

/// Moves the calling thread to the desktop that receives input (Default, Winlogon for UAC and the lock screen)
/// when it differs from the thread's current one. Only possible with enough rights (the SYSTEM service) and on
/// threads without windows; returns whether the thread switched.
pub(crate) fn attach_input_desktop() -> bool {
    use ::windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, GetThreadDesktop, HDESK,
        OpenInputDesktop, SetThreadDesktop,
    };
    use ::windows::Win32::System::Threading::GetCurrentThreadId;
    unsafe {
        let Ok(input) = OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(0x10000000),
        ) else {
            return false;
        };
        let current = GetThreadDesktop(GetCurrentThreadId()).ok();
        if current.is_some_and(|c| desktop_name(c) == desktop_name(input)) {
            let _ = CloseDesktop(input);
            return false;
        }
        if SetThreadDesktop(input).is_err() {
            let _ = CloseDesktop(input);
            return false;
        }
        let previous = ATTACHED_DESKTOP.with(|a| a.replace(input.0 as isize));
        if previous != 0 {
            let _ = CloseDesktop(HDESK(previous as *mut _));
        }
        true
    }
}

pub fn displays() -> Result<Vec<DisplayInfo>> {
    Ok(display::monitors()?.into_iter().map(|m| m.info).collect())
}

pub fn open_capturer(opts: &CaptureOptions) -> Result<Box<dyn Capturer>> {
    Ok(Box::new(capture::DxgiCapturer::new(opts)?))
}

pub fn refresh_rate(display: u32) -> Option<u32> {
    display::find(display).ok()?.refresh
}

pub fn open_encoder(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    encoder::open(cfg)
}

pub fn open_injector() -> Result<Box<dyn InputInjector>> {
    Ok(Box::new(input::SendInputInjector::new()))
}

pub fn open_cursor_tracker() -> Result<Box<dyn CursorTracker>> {
    Ok(Box::new(cursor::WinCursor::new()))
}

pub fn permission(_kind: PermissionKind) -> PermissionState {
    PermissionState::NotNeeded
}

pub fn request_permission(_kind: PermissionKind) {}

pub fn open_permission_settings(_kind: PermissionKind) {}

pub fn device_name() -> String {
    let mut len = 0u32;
    unsafe {
        let _ = GetComputerNameExW(ComputerNameDnsHostname, None, &mut len);
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            let mut n = buf.len() as u32;
            if GetComputerNameExW(
                ComputerNameDnsHostname,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut n,
            )
            .is_ok()
            {
                let name = wide_to_string(&buf[..n as usize]);
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".into())
}
