//! Platform layer of RemoteControl: everything that touches the OS.
//!
//! The session engine (`rc-engine`) only talks to the traits below, so it can run with the synthetic sources in
//! [`synthetic`] in tests and CI. Each platform lives in its own module:
//!
//! | | capture | encoder | input | cursor |
//! |---|---|---|---|---|
//! | macOS | ScreenCaptureKit | VideoToolbox (fallback OpenH264) | CGEvent | NSCursor / CGEvent |
//! | Windows | DXGI Desktop Duplication | Media Foundation (fallback OpenH264) | SendInput (scan codes) | GetCursorInfo |
//! | Linux | X11 MIT-SHM (Wayland: portal + PipeWire) | OpenH264 | XTest | XFixes |

use std::time::{Duration, Instant};

pub use rc_proto::msg::{DisplayInfo, MouseButton};

pub mod synthetic;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("permission missing: {0}")]
    Permission(&'static str),
    #[error("not supported on this system: {0}")]
    Unsupported(&'static str),
    #[error("display {0} not found")]
    NoDisplay(u32),
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

pub type Result<T> = std::result::Result<T, MediaError>;

// ------------------------------------------------------------------------------------------------- capture

#[derive(Clone, Debug)]
pub struct CaptureOptions {
    pub display: u32,
    /// Largest output width in pixels; the picture is scaled down (keeping the aspect ratio) when the display is
    /// wider. 0 = native size. Output width and height are always even.
    pub max_width: u32,
    pub fps: u32,
    /// Draw the cursor into the frames. The engine sends the cursor separately and keeps this false.
    pub show_cursor: bool,
}

/// A captured frame, BGRA 8 bit, borrowed from the capturer until the next call.
pub struct FrameRef<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes per row (>= width * 4).
    pub stride: usize,
    pub bgra: &'a [u8],
    pub captured_at: Instant,
}

pub enum Captured<'a> {
    Frame(FrameRef<'a>),
    /// The screen did not change since the last frame.
    Unchanged,
    /// Nothing arrived within the timeout.
    Timeout,
}

pub trait Capturer: Send {
    fn display(&self) -> u32;
    /// Output size of the frames (after scaling).
    fn size(&self) -> (u32, u32);
    /// Waits up to `timeout` for the next frame.
    fn next(&mut self, timeout: Duration) -> Result<Captured<'_>>;
}

// ------------------------------------------------------------------------------------------------- encoder

#[derive(Clone, Debug)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    /// Prefer a hardware encoder when one exists.
    pub hardware: bool,
}

pub struct EncodedFrame {
    /// H.264 Annex B (start codes), SPS/PPS in front of every key frame.
    pub data: Vec<u8>,
    pub key: bool,
}

pub trait VideoEncoder: Send {
    /// Encodes one frame. May return `None` when the encoder skipped it (rate control).
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>>;
    fn set_bitrate(&mut self, bps: u32);
    /// "videotoolbox", "mediafoundation", "openh264", ...
    fn name(&self) -> &'static str;
}

/// I420 picture from the software decoder (viewer fallback when the webview has no WebCodecs).
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    /// Y plane followed by U and V planes, tightly packed (no row padding).
    pub i420: Vec<u8>,
}

pub trait VideoDecoder: Send {
    fn decode(&mut self, annex_b: &[u8]) -> Result<Option<DecodedFrame>>;
}

// --------------------------------------------------------------------------------------------------- input

pub trait InputInjector: Send {
    /// Moves the pointer to (x, y), normalized to `display` (0..1).
    fn mouse_move(&mut self, display: &DisplayInfo, x: f32, y: f32) -> Result<()>;
    fn mouse_button(&mut self, button: MouseButton, down: bool) -> Result<()>;
    /// Pixels; positive dy scrolls content down.
    fn wheel(&mut self, dx: f32, dy: f32) -> Result<()>;
    /// A physical key by its DOM `KeyboardEvent.code`. Unknown codes are ignored.
    fn key(&mut self, code: &str, down: bool) -> Result<()>;
    /// Types text that has no physical key.
    fn text(&mut self, text: &str) -> Result<()>;
    /// Releases everything this injector pressed.
    fn release_all(&mut self) -> Result<()>;
    /// Ctrl+Alt+Del where possible.
    fn secure_attention(&mut self) -> Result<()> {
        Ok(())
    }
}

// -------------------------------------------------------------------------------------------------- cursor

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorState {
    /// Global position in physical pixels (same space as `DisplayInfo::x/y`).
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    /// Changes whenever the cursor image changes.
    pub shape_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorImage {
    pub id: u64,
    pub width: u16,
    pub height: u16,
    pub hot_x: u16,
    pub hot_y: u16,
    /// RGBA 8 bit, straight alpha.
    pub rgba: Vec<u8>,
}

pub trait CursorTracker: Send {
    fn poll(&mut self) -> Result<CursorState>;
    /// The image of the current cursor, if `id` is still current.
    fn image(&mut self, id: u64) -> Result<Option<CursorImage>>;
}

// --------------------------------------------------------------------------------------------------- audio

/// Captured system sound is 48 kHz stereo.
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u16 = 2;

pub trait AudioCapturer: Send {
    /// Waits up to `timeout` for captured sound and appends it to `out` as interleaved stereo f32 samples
    /// ([`AUDIO_SAMPLE_RATE`]). Returns the number of stereo frames appended (0 on timeout).
    fn read(&mut self, out: &mut Vec<f32>, timeout: Duration) -> Result<usize>;
}

// --------------------------------------------------------------------------------------------- permissions

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionState {
    Granted,
    Denied,
    /// Never asked yet.
    Unknown,
    /// This OS doesn't need it.
    NotNeeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionKind {
    ScreenRecording,
    Accessibility,
}

/// What System Settings calls the list behind [`PermissionKind::Accessibility`]: Apple renamed it twice in macOS 27,
/// and since 27.3 a separate "Accessibility" list exists that only takes assistive apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityPane {
    /// macOS 26 and older: "Accessibility".
    Accessibility,
    /// macOS 27.0 to 27.2: "Device Control and Data Access".
    DeviceControl,
    /// macOS 27.3 and newer: "System & App Protection Override".
    ProtectionOverride,
}

impl AccessibilityPane {
    pub fn for_macos(major: i64, minor: i64) -> Self {
        match (major, minor) {
            (..=26, _) => Self::Accessibility,
            (27, ..=2) => Self::DeviceControl,
            _ => Self::ProtectionOverride,
        }
    }
}

// ---------------------------------------------------------------------------------------------- functions
// Implemented per platform in `macos`, `windows`, `linux`. Each platform module provides exactly these
// functions; `synthetic` provides the test doubles.

/// macOS backend; public for platform-specific extras (e.g. `macos::VtEncoder`).
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

/// Phones only view: they have no backends of their own.
#[cfg(any(target_os = "ios", target_os = "android"))]
mod mobile;
#[cfg(any(target_os = "ios", target_os = "android"))]
use mobile as platform;

#[cfg(feature = "openh264")]
pub mod openh264_codec;

pub mod clipboard;
pub mod color;
pub mod h264;
pub mod net;
pub mod power;

/// Displays of this computer, primary first.
pub fn displays() -> Result<Vec<DisplayInfo>> {
    platform::displays()
}

pub fn open_capturer(opts: &CaptureOptions) -> Result<Box<dyn Capturer>> {
    platform::open_capturer(opts)
}

/// Refresh rate of a display in Hz (0 = the primary display), if the system reports one.
pub fn refresh_rate(display: u32) -> Option<u32> {
    platform::refresh_rate(display).filter(|hz| (1..=1000).contains(hz))
}

/// Hardware encoder when `cfg.hardware` and available, otherwise OpenH264.
pub fn open_encoder(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    platform::open_encoder(cfg)
}

pub fn open_decoder() -> Result<Box<dyn VideoDecoder>> {
    // Phones decode in the app; leaving this out keeps OpenH264 out of the app binary.
    #[cfg(all(
        feature = "openh264",
        not(any(target_os = "ios", target_os = "android"))
    ))]
    {
        Ok(Box::new(openh264_codec::OpenH264Decoder::new()?))
    }
    #[cfg(any(not(feature = "openh264"), target_os = "ios", target_os = "android"))]
    {
        Err(MediaError::Unsupported("software decoder"))
    }
}

pub fn open_injector() -> Result<Box<dyn InputInjector>> {
    platform::open_injector()
}

pub fn open_cursor_tracker() -> Result<Box<dyn CursorTracker>> {
    platform::open_cursor_tracker()
}

/// Captures the system sound (what this computer plays, without our own output). macOS only so far.
pub fn open_audio_capturer() -> Result<Box<dyn AudioCapturer>> {
    #[cfg(target_os = "macos")]
    {
        macos::open_audio_capturer()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(MediaError::Unsupported("audio capture"))
    }
}

pub fn permission(kind: PermissionKind) -> PermissionState {
    platform::permission(kind)
}

pub fn accessibility_pane() -> AccessibilityPane {
    #[cfg(target_os = "macos")]
    {
        macos::accessibility_pane()
    }
    #[cfg(not(target_os = "macos"))]
    {
        AccessibilityPane::Accessibility
    }
}

/// Shows the OS prompt for a permission (macOS) where one exists.
pub fn request_permission(kind: PermissionKind) {
    platform::request_permission(kind)
}

/// Opens the OS settings page for a permission.
pub fn open_permission_settings(kind: PermissionKind) {
    platform::open_permission_settings(kind)
}

/// Name of this computer as the user knows it ("Daniel's MacBook Pro", "DESKTOP-1234").
pub fn device_name() -> String {
    platform::device_name()
}

/// Raises the calling thread's priority for latency-critical video work (capture, encoding, decoding), so other
/// busy processes delay frames less: user-interactive QoS on macOS and iOS, above normal on Windows, display priority
/// on Android, unchanged on Linux.
pub fn prioritize_current_thread() {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos: u32, relative_priority: i32) -> i32;
        }
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    }
    #[cfg(target_os = "windows")]
    unsafe {
        use ::windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    #[cfg(target_os = "android")]
    unsafe {
        const URGENT_DISPLAY: libc::c_int = -8;
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as _, URGENT_DISPLAY);
    }
}

#[cfg(test)]
mod tests {
    use super::AccessibilityPane as P;

    #[test]
    fn accessibility_pane_follows_the_macos_version() {
        assert_eq!(P::for_macos(15, 6), P::Accessibility);
        assert_eq!(P::for_macos(26, 6), P::Accessibility);
        assert_eq!(P::for_macos(27, 2), P::DeviceControl);
        assert_eq!(P::for_macos(27, 3), P::ProtectionOverride);
        assert_eq!(P::for_macos(28, 0), P::ProtectionOverride);
    }
}
