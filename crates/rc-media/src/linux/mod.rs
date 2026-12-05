//! Platform backend. Stub until implemented: every function reports `Unsupported`.

use crate::*;

pub fn displays() -> Result<Vec<DisplayInfo>> {
    Err(MediaError::Unsupported("displays"))
}

pub fn open_capturer(_opts: &CaptureOptions) -> Result<Box<dyn Capturer>> {
    Err(MediaError::Unsupported("capture"))
}

pub fn open_encoder(_cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    Err(MediaError::Unsupported("encoder"))
}

pub fn open_injector() -> Result<Box<dyn InputInjector>> {
    Err(MediaError::Unsupported("input"))
}

pub fn open_cursor_tracker() -> Result<Box<dyn CursorTracker>> {
    Err(MediaError::Unsupported("cursor"))
}

pub fn permission(_kind: PermissionKind) -> PermissionState {
    PermissionState::NotNeeded
}

pub fn request_permission(_kind: PermissionKind) {}

pub fn open_permission_settings(_kind: PermissionKind) {}

pub fn device_name() -> String {
    std::env::var("HOSTNAME").unwrap_or_else(|_| "Computer".into())
}
