//! iOS and Android: nothing to capture or control here. The apps decode video and play sound natively
//! (`crates/rc-mobile`, `apps/mobile`).

use crate::*;

const NO: MediaError = MediaError::Unsupported("phones only view");

pub fn displays() -> Result<Vec<DisplayInfo>> {
    Err(NO)
}

pub fn open_capturer(_: &CaptureOptions) -> Result<Box<dyn Capturer>> {
    Err(NO)
}

pub fn refresh_rate(_: u32) -> Option<u32> {
    None
}

pub fn open_encoder(_: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    Err(NO)
}

pub fn open_injector() -> Result<Box<dyn InputInjector>> {
    Err(NO)
}

pub fn open_cursor_tracker() -> Result<Box<dyn CursorTracker>> {
    Err(NO)
}

pub fn permission(_: PermissionKind) -> PermissionState {
    PermissionState::NotNeeded
}

pub fn request_permission(_: PermissionKind) {}

pub fn open_permission_settings(_: PermissionKind) {}

pub fn device_name() -> String {
    if cfg!(target_os = "ios") {
        "iPhone".into()
    } else {
        "Android".into()
    }
}

/// Phones hand their clipboard to a session themselves (reading it shows a system notice).
pub struct Clipboard(());

impl Clipboard {
    pub fn new() -> Result<Self> {
        Err(NO)
    }

    pub fn text(&mut self) -> Option<String> {
        None
    }

    pub fn set_text(&mut self, _: &str) -> Result<()> {
        Err(NO)
    }

    pub fn image_png(&mut self) -> Option<Vec<u8>> {
        None
    }

    pub fn set_image_png(&mut self, _: &[u8]) -> Result<()> {
        Err(NO)
    }

    pub fn change_token(&mut self) -> u64 {
        0
    }
}
