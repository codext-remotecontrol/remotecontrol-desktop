//! macOS backend: ScreenCaptureKit capture, VideoToolbox encoder, CGEvent input, NSCursor cursor.
//!
//! Everything here works from any thread; nothing needs the main thread or a running NSApplication.

mod audio;
mod capture;
mod cursor;
mod input;
mod keymap;
mod vt;

use std::ptr::{NonNull, null_mut};
use std::sync::LazyLock;

use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CGPoint, CGRect};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayIsBuiltin, CGDisplayIsInMirrorSet,
    CGDisplayMirrorsDisplay, CGDisplayMode, CGError, CGGetActiveDisplayList, CGGetDisplaysWithPoint, CGMainDisplayID,
    CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess,
};
use objc2_foundation::{NSDictionary, NSString};

use crate::*;

pub use audio::SckAudio;
pub use capture::SckCapturer;
pub use cursor::{MacCursor, current_cursor_image, cursor_seed};
pub use input::MacInjector;
pub use vt::VtEncoder;

/// Geometry of one display: bounds in global points (top-left origin) and its backing scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub id: CGDirectDisplayID,
    pub bounds: CGRect,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub scale: f64,
}

impl Geometry {
    pub fn of(id: CGDirectDisplayID) -> Option<Self> {
        let bounds = CGDisplayBounds(id);
        if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
            return None;
        }
        let mode = CGDisplayCopyDisplayMode(id);
        let (mut pw, mut ph) =
            (CGDisplayMode::pixel_width(mode.as_deref()), CGDisplayMode::pixel_height(mode.as_deref()));
        if pw == 0 || ph == 0 {
            (pw, ph) = (bounds.size.width as usize, bounds.size.height as usize);
        }
        if (pw > ph) != (bounds.size.width > bounds.size.height) && pw != ph {
            std::mem::swap(&mut pw, &mut ph);
        }
        let scale = pw as f64 / bounds.size.width;
        Some(Self { id, bounds, pixel_width: pw as u32, pixel_height: ph as u32, scale })
    }

    /// The display under a global point.
    pub fn at(p: CGPoint) -> Option<Self> {
        let mut id: CGDirectDisplayID = 0;
        let mut count = 0u32;
        let err = unsafe { CGGetDisplaysWithPoint(p, 1, &mut id, &mut count) };
        if err != CGError::Success || count == 0 {
            return None;
        }
        Self::of(id)
    }

    /// Global position of the display origin in physical pixels (`DisplayInfo::x/y`).
    pub fn origin_px(&self) -> (i32, i32) {
        ((self.bounds.origin.x * self.scale).round() as i32, (self.bounds.origin.y * self.scale).round() as i32)
    }

    /// Global point -> global physical pixels.
    pub fn pixel_of(&self, p: CGPoint) -> (i32, i32) {
        let (ox, oy) = self.origin_px();
        (
            ox + ((p.x - self.bounds.origin.x) * self.scale).round() as i32,
            oy + ((p.y - self.bounds.origin.y) * self.scale).round() as i32,
        )
    }

    /// Normalized display position (0..1) -> global point, kept inside the display.
    pub fn point_at(&self, x: f32, y: f32) -> CGPoint {
        let b = self.bounds;
        let px = 1.0 / self.scale.max(1.0);
        CGPoint::new(
            b.origin.x + (x.clamp(0.0, 1.0) as f64 * b.size.width).min(b.size.width - px),
            b.origin.y + (y.clamp(0.0, 1.0) as f64 * b.size.height).min(b.size.height - px),
        )
    }
}

fn active_display_ids() -> Result<Vec<CGDirectDisplayID>> {
    let mut ids = [0 as CGDirectDisplayID; 64];
    let mut count = 0u32;
    let err = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    if err != CGError::Success {
        return Err(MediaError::Other(anyhow::anyhow!("CGGetActiveDisplayList failed ({})", err.0)));
    }
    Ok(ids[..count as usize].to_vec())
}

unsafe extern "C" {
    fn dlopen(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> *mut std::ffi::c_void;
    fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
}

type InfoFn = unsafe extern "C" fn(CGDirectDisplayID) -> *mut CFDictionary;

/// `CoreDisplay_DisplayCreateInfoDictionary`: the display's EDID-derived info, readable from any thread.
static DISPLAY_INFO: LazyLock<Option<InfoFn>> = LazyLock::new(|| unsafe {
    dlopen(c"/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay".as_ptr(), 1);
    let f = dlsym(-2isize as *mut std::ffi::c_void, c"CoreDisplay_DisplayCreateInfoDictionary".as_ptr());
    (!f.is_null()).then(|| std::mem::transmute::<*mut std::ffi::c_void, InfoFn>(f))
});

/// Product name of an external display ("DELL U2720Q").
///
/// Not from NSScreen: AppKit's screen list is main-thread-only and crashes when read from several threads at once.
fn product_name(id: CGDirectDisplayID) -> Option<String> {
    let f = (*DISPLAY_INFO)?;
    let info = NonNull::new(unsafe { f(id) })?;
    let info: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(info) };
    autoreleasepool(|_| {
        // SAFETY: CFDictionary / CFString are toll-free bridged to NSDictionary / NSString.
        let info: &NSDictionary<NSString, AnyObject> = unsafe { &*(&*info as *const CFDictionary).cast() };
        let names = info.objectForKey(&NSString::from_str("DisplayProductName"))?.downcast::<NSDictionary>().ok()?;
        let names: &NSDictionary<NSString, AnyObject> = unsafe { &*(&*names as *const NSDictionary).cast() };
        let name = names.objectForKey(&NSString::from_str("en_US")).or_else(|| names.allValues().firstObject())?;
        let name = name.downcast::<NSString>().ok()?.to_string();
        (!name.trim().is_empty()).then_some(name)
    })
}

fn display_name(id: CGDirectDisplayID, scale: f64, index: usize) -> String {
    if CGDisplayIsBuiltin(id) {
        return if scale >= 2.0 { "Built-in Retina Display" } else { "Built-in Display" }.into();
    }
    product_name(id).unwrap_or_else(|| format!("Display {index}"))
}

pub fn displays() -> Result<Vec<DisplayInfo>> {
    let main = CGMainDisplayID();
    let mut out = Vec::new();
    for id in active_display_ids()? {
        if CGDisplayIsInMirrorSet(id) && CGDisplayMirrorsDisplay(id) != 0 {
            continue;
        }
        let Some(g) = Geometry::of(id) else { continue };
        let (x, y) = g.origin_px();
        let name = display_name(id, g.scale, out.len() + 1);
        out.push(DisplayInfo {
            id,
            name,
            width: g.pixel_width,
            height: g.pixel_height,
            scale: g.scale as f32,
            x,
            y,
            primary: id == main,
        });
    }
    out.sort_by_key(|d| !d.primary);
    Ok(out)
}

pub fn open_capturer(opts: &CaptureOptions) -> Result<Box<dyn Capturer>> {
    Ok(Box::new(SckCapturer::new(opts)?))
}

/// The current mode's refresh rate (120 on ProMotion displays, which adapt below that).
pub fn refresh_rate(display: u32) -> Option<u32> {
    let id = if display == 0 { CGMainDisplayID() } else { display };
    let mode = CGDisplayCopyDisplayMode(id)?;
    let hz = CGDisplayMode::refresh_rate(Some(&mode));
    (hz >= 1.0).then(|| hz.round() as u32)
}

pub fn open_encoder(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    if cfg.hardware && vt::resting() {
        tracing::debug!("VideoToolbox stalled recently, using OpenH264");
    } else if cfg.hardware {
        match VtEncoder::new(cfg) {
            Ok(e) => return Ok(Box::new(e)),
            Err(e) => tracing::warn!("VideoToolbox encoder unavailable, using OpenH264: {e}"),
        }
    }
    #[cfg(feature = "openh264")]
    {
        Ok(Box::new(crate::openh264_codec::OpenH264Encoder::new(cfg)?))
    }
    #[cfg(not(feature = "openh264"))]
    {
        Ok(Box::new(VtEncoder::new(cfg)?))
    }
}

pub fn open_audio_capturer() -> Result<Box<dyn AudioCapturer>> {
    Ok(Box::new(SckAudio::new()?))
}

pub fn open_injector() -> Result<Box<dyn InputInjector>> {
    Ok(Box::new(MacInjector::new()?))
}

pub fn open_cursor_tracker() -> Result<Box<dyn CursorTracker>> {
    Ok(Box::new(MacCursor::new()))
}

fn accessibility_trusted(prompt: bool) -> bool {
    use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
    if !prompt {
        return unsafe { AXIsProcessTrustedWithOptions(None) };
    }
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let opts = CFDictionary::<CFString, CFBoolean>::from_slices(&[key], &[CFBoolean::new(true)]);
    unsafe { AXIsProcessTrustedWithOptions(Some(opts.as_opaque())) }
}

pub fn permission(kind: PermissionKind) -> PermissionState {
    let granted = match kind {
        PermissionKind::ScreenRecording => CGPreflightScreenCaptureAccess(),
        PermissionKind::Accessibility => accessibility_trusted(false),
    };
    if granted { PermissionState::Granted } else { PermissionState::Denied }
}

pub fn request_permission(kind: PermissionKind) {
    match kind {
        PermissionKind::ScreenRecording => {
            CGRequestScreenCaptureAccess();
        }
        PermissionKind::Accessibility => {
            accessibility_trusted(true);
        }
    }
}

pub fn accessibility_pane() -> crate::AccessibilityPane {
    let v = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion();
    crate::AccessibilityPane::for_macos(v.majorVersion as i64, v.minorVersion as i64)
}

/// System Settings URL of the privacy pane for a permission.
pub fn settings_url(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::ScreenRecording => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
        PermissionKind::Accessibility => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
    }
}

pub fn open_permission_settings(kind: PermissionKind) {
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(settings_url(kind)).status() {
        tracing::warn!("open {}: {e}", settings_url(kind));
    }
}

pub fn device_name() -> String {
    use objc2_system_configuration::SCDynamicStore;
    let name: Option<CFRetained<CFString>> = unsafe { SCDynamicStore::computer_name(None, null_mut()) };
    if let Some(name) = name.map(|n| n.to_string()).filter(|n| !n.trim().is_empty()) {
        return name;
    }
    let mut buf = [0u8; 256];
    if unsafe { libc_gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let host = String::from_utf8_lossy(&buf[..end]);
        let host = host.trim_end_matches(".local");
        if !host.is_empty() {
            return host.to_string();
        }
    }
    "Mac".into()
}

unsafe extern "C" {
    #[link_name = "gethostname"]
    fn libc_gethostname(name: *mut std::ffi::c_char, len: usize) -> std::ffi::c_int;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_displays_primary_first() {
        let ds = displays().unwrap();
        assert!(!ds.is_empty(), "a Mac has at least one display");
        assert!(ds[0].primary);
        assert_eq!(ds.iter().filter(|d| d.primary).count(), 1);
        for d in &ds {
            assert!(d.width > 0 && d.height > 0 && d.scale >= 1.0, "{d:?}");
            assert!(!d.name.is_empty());
            let g = Geometry::of(d.id).unwrap();
            assert_eq!((d.x, d.y), g.origin_px());
            eprintln!("{d:?}");
        }
        let main = &ds[0];
        assert_eq!((main.x, main.y), (0, 0), "the main display is the origin of the global space");
    }

    #[test]
    fn geometry_mapping_roundtrip() {
        let d = &displays().unwrap()[0];
        let g = Geometry::of(d.id).unwrap();
        let p = g.point_at(0.5, 0.25);
        let (px, py) = g.pixel_of(p);
        assert!((px - (d.x + d.width as i32 / 2)).abs() <= 1, "{px} vs {}", d.width / 2);
        assert!((py - (d.y + d.height as i32 / 4)).abs() <= 1);
        let far = g.point_at(1.0, 1.0);
        assert_eq!(Geometry::at(far).map(|g| g.id), Some(d.id), "clamped point stays on the display");
    }

    #[test]
    fn device_name_and_permissions() {
        let name = device_name();
        assert!(!name.is_empty());
        eprintln!("device name: {name}");
        for kind in [PermissionKind::ScreenRecording, PermissionKind::Accessibility] {
            let state = permission(kind);
            assert!(matches!(state, PermissionState::Granted | PermissionState::Denied));
            eprintln!("{kind:?}: {state:?}");
            assert!(settings_url(kind).starts_with("x-apple.systempreferences:"));
        }
    }
}
