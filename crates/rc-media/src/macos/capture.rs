//! Screen capture with ScreenCaptureKit.
//!
//! SCStream delivers IOSurface-backed BGRA pixel buffers (already scaled to the output size by the window server)
//! on a private dispatch queue. The newest one is parked in a slot; `next()` takes it, locks it read-only and hands
//! out the surface memory directly (no copy). Encoders convert from there in one pass; the VideoToolbox encoder can
//! also recognise such frames (`surface_for`) and convert the surface on the GPU.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQoS, DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFArray, CFRetained};
use objc2_core_graphics::{CGDisplayIsActive, kCGColorSpaceSRGB};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
    SCStreamFrameInfoDirtyRects, SCStreamFrameInfoDisplayTime, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};
use parking_lot::{Condvar, Mutex};

use super::Geometry;
use crate::*;

/// A retained pixel buffer that may cross threads (CoreVideo buffers are thread-safe).
pub(crate) struct PixelBuffer(pub CFRetained<CVPixelBuffer>);

// SAFETY: CVPixelBuffer is a reference-counted CF object without thread affinity.
unsafe impl Send for PixelBuffer {}

pub(super) struct SendBox<T>(pub T);
// SAFETY: only used to move objects out of completion handlers; the ObjC objects involved are thread-safe.
unsafe impl<T> Send for SendBox<T> {}

#[derive(Default)]
struct Slot {
    frame: Option<(PixelBuffer, Instant)>,
    idle: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    cond: Condvar,
}

/// Receives what an SCStream delivers (on the stream's dispatch queue).
pub(super) trait StreamSink: Send + Sync {
    fn on_sample(&self, sample: &CMSampleBuffer, kind: SCStreamOutputType);
    fn on_stop(&self, error: String);
}

impl StreamSink for Shared {
    fn on_sample(&self, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
        if kind != SCStreamOutputType::Screen {
            return;
        }
        let status = frame_status(sample);
        let mut slot = self.slot.lock();
        match status {
            Some((s, ..)) if s == SCFrameStatus::Idle => slot.idle = true,
            Some((s, dirty, shown)) if s == SCFrameStatus::Complete => {
                if dirty == Some(0) {
                    slot.idle = true;
                } else if let Some(img) = unsafe { sample.image_buffer() } {
                    slot.frame = Some((PixelBuffer(img), shown.and_then(host_time_instant).unwrap_or_else(Instant::now)));
                }
            }
            _ => return,
        }
        drop(slot);
        self.cond.notify_all();
    }

    fn on_stop(&self, error: String) {
        self.slot.lock().error = Some(error);
        self.cond.notify_all();
    }
}

/// Frame status, the number of dirty rects and the display time (mach host time) of a screen sample, the latter two
/// when SCK reports them.
fn frame_status(sample: &CMSampleBuffer) -> Option<(SCFrameStatus, Option<usize>, Option<u64>)> {
    autoreleasepool(|_| {
        let attachments: CFRetained<CFArray> = unsafe { sample.sample_attachments_array(false) }?;
        // SAFETY: CFArray / CFDictionary are toll-free bridged to NSArray / NSDictionary.
        let array: &NSArray<AnyObject> = unsafe { &*(&*attachments as *const CFArray).cast() };
        let info = array.firstObject()?.downcast::<NSDictionary>().ok()?;
        let info: &NSDictionary<NSString, AnyObject> = unsafe { &*(&*info as *const NSDictionary).cast() };
        let status = info.objectForKey(unsafe { SCStreamFrameInfoStatus })?.downcast::<NSNumber>().ok()?;
        let dirty = info
            .objectForKey(unsafe { SCStreamFrameInfoDirtyRects })
            .and_then(|d| d.downcast::<NSArray>().ok())
            .map(|d| d.count());
        let shown = info
            .objectForKey(unsafe { SCStreamFrameInfoDisplayTime })
            .and_then(|t| t.downcast::<NSNumber>().ok())
            .map(|t| t.unsignedLongLongValue());
        Some((SCFrameStatus(status.integerValue()), dirty, shown))
    })
}

#[repr(C)]
#[derive(Default)]
struct MachTimebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut MachTimebase) -> i32;
}

/// The `Instant` of a mach host time in the recent past (when a frame was on the glass), so the frame's age counts
/// from there rather than from its delivery.
fn host_time_instant(t: u64) -> Option<Instant> {
    static TIMEBASE: LazyLock<(u64, u64)> = LazyLock::new(|| {
        let mut tb = MachTimebase::default();
        unsafe { mach_timebase_info(&mut tb) };
        (tb.numer.max(1) as u64, tb.denom.max(1) as u64)
    });
    let (numer, denom) = *TIMEBASE;
    let now = Instant::now();
    let ago = unsafe { mach_absolute_time() }.checked_sub(t)? as u128 * numer as u128 / denom as u128;
    let ago = Duration::from_nanos(u64::try_from(ago).ok()?);
    (ago < Duration::from_secs(1)).then(|| now.checked_sub(ago)).flatten()
}

pub(super) struct OutputIvars {
    sink: Arc<dyn StreamSink>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "RCMediaStreamOutput"]
    #[ivars = OutputIvars]
    pub(super) struct StreamOutput;

    unsafe impl NSObjectProtocol for StreamOutput {}

    unsafe impl SCStreamOutput for StreamOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            self.ivars().sink.on_sample(sample, kind);
        }
    }

    unsafe impl SCStreamDelegate for StreamOutput {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            self.ivars().sink.on_stop(error.localizedDescription().to_string());
        }
    }
);

impl StreamOutput {
    pub(super) fn new(sink: Arc<dyn StreamSink>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars { sink });
        unsafe { msg_send![super(this), init] }
    }
}

const SCK_USER_DECLINED: isize = -3801;

pub(super) fn sck_error(error: *mut NSError, what: &str) -> MediaError {
    match unsafe { error.as_ref() } {
        Some(e) if e.code() == SCK_USER_DECLINED => MediaError::Permission("screen recording"),
        Some(e) => MediaError::Other(anyhow::anyhow!("{what}: {} ({})", e.localizedDescription(), e.code())),
        None => MediaError::Other(anyhow::anyhow!("{what} failed")),
    }
}

pub(super) fn shareable_content() -> Result<Retained<SCShareableContent>> {
    let (tx, rx) = mpsc::sync_channel(1);
    let handler = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        let res = match unsafe { Retained::retain(content) } {
            Some(c) => Ok(SendBox(c)),
            None => Err(sck_error(error, "SCShareableContent")),
        };
        let _ = tx.send(res);
    });
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&handler) };
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(r) => r.map(|c| c.0),
        Err(_) => Err(MediaError::Other(anyhow::anyhow!("SCShareableContent timed out"))),
    }
}

/// Runs an SCStream start/stop call and waits for its completion handler.
pub(super) fn wait_completion(what: &str, call: impl FnOnce(&block2::DynBlock<dyn Fn(*mut NSError)>)) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let what_owned = what.to_string();
    let handler = RcBlock::new(move |error: *mut NSError| {
        let res = if error.is_null() { Ok(()) } else { Err(sck_error(error, &what_owned)) };
        let _ = tx.send(res);
    });
    call(&handler);
    rx.recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|_| Err(MediaError::Other(anyhow::anyhow!("{what} timed out"))))
}

/// Output size for a display of `w` x `h` pixels: at most `max_width` wide, aspect kept, both even.
pub(crate) fn output_size(w: u32, h: u32, max_width: u32) -> (u32, u32) {
    let (w, h) = if max_width > 0 && w > max_width {
        (max_width, ((h as u64 * max_width as u64 + w as u64 / 2) / w as u64) as u32)
    } else {
        (w, h)
    };
    ((w & !1).max(2), (h & !1).max(2))
}

/// Base address -> pixel buffer of every frame currently handed out by a capturer (see module docs).
static LENT: LazyLock<Mutex<HashMap<usize, PixelBuffer>>> = LazyLock::new(Default::default);

/// The IOSurface-backed pixel buffer behind `bgra`, if it is a frame lent out by an `SckCapturer`.
pub(crate) fn surface_for(bgra: &[u8]) -> Option<CFRetained<CVPixelBuffer>> {
    LENT.lock().get(&(bgra.as_ptr() as usize)).map(|p| p.0.clone())
}

/// A pixel buffer locked for reading while its frame is borrowed.
struct Locked {
    buf: PixelBuffer,
    base: usize,
}

impl Drop for Locked {
    fn drop(&mut self) {
        LENT.lock().remove(&self.base);
        unsafe { CVPixelBufferUnlockBaseAddress(&self.buf.0, CVPixelBufferLockFlags::ReadOnly) };
    }
}

pub struct SckCapturer {
    display: u32,
    size: (u32, u32),
    stream: Retained<SCStream>,
    _output: Retained<StreamOutput>,
    _queue: DispatchRetained<DispatchQueue>,
    shared: Arc<Shared>,
    current: Option<Locked>,
}

// SAFETY: SCStream is thread-safe; the other fields are thread-safe CF/dispatch objects or our own data.
unsafe impl Send for SckCapturer {}

impl SckCapturer {
    pub fn new(opts: &CaptureOptions) -> Result<Self> {
        let geometry = Geometry::of(opts.display).ok_or(MediaError::NoDisplay(opts.display))?;
        let content = shareable_content()?;
        let display = unsafe { content.displays() }
            .iter()
            .find(|d| unsafe { d.displayID() } == opts.display)
            .ok_or(MediaError::NoDisplay(opts.display))?;
        let size = output_size(geometry.pixel_width, geometry.pixel_height, opts.max_width);
        let fps = opts.fps.clamp(1, 240);

        let filter = unsafe {
            SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::new())
        };
        let config = unsafe { SCStreamConfiguration::new() };
        unsafe {
            config.setWidth(size.0 as usize);
            config.setHeight(size.1 as usize);
            config.setMinimumFrameInterval(CMTime::new(1, fps as i32));
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setQueueDepth(3);
            config.setShowsCursor(opts.show_cursor);
            config.setScalesToFit(true);
            config.setColorSpaceName(kCGColorSpaceSRGB);
            config.setCapturesAudio(false);
        }

        let shared = Arc::new(Shared::default());
        let output = StreamOutput::new(shared.clone());
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            )
        };
        let attr = DispatchQueueAttr::with_qos_class(None, DispatchQoS::UserInteractive, 0);
        let queue = DispatchQueue::new("de.codext.remotecontrol.capture", Some(&attr));
        unsafe {
            stream.addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*output),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
        }
        .map_err(|e| MediaError::Other(anyhow::anyhow!("addStreamOutput: {}", e.localizedDescription())))?;
        wait_completion("start capture", |h| unsafe { stream.startCaptureWithCompletionHandler(Some(h)) })?;

        Ok(Self { display: opts.display, size, stream, _output: output, _queue: queue, shared, current: None })
    }
}

impl Drop for SckCapturer {
    fn drop(&mut self) {
        self.current = None;
        if self.shared.slot.lock().error.is_none() {
            let stream = &self.stream;
            if let Err(e) =
                wait_completion("stop capture", |h| unsafe { stream.stopCaptureWithCompletionHandler(Some(h)) })
            {
                tracing::debug!("{e}");
            }
        }
    }
}

impl Capturer for SckCapturer {
    fn display(&self) -> u32 {
        self.display
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn next(&mut self, timeout: Duration) -> Result<Captured<'_>> {
        self.current = None;
        let deadline = Instant::now() + timeout;
        let mut slot = self.shared.slot.lock();
        let (buf, at) = loop {
            if let Some(e) = &slot.error {
                return Err(if CGDisplayIsActive(self.display) {
                    MediaError::Other(anyhow::anyhow!("capture stopped: {e}"))
                } else {
                    MediaError::NoDisplay(self.display)
                });
            }
            if let Some(f) = slot.frame.take() {
                slot.idle = false;
                break f;
            }
            if std::mem::take(&mut slot.idle) {
                return Ok(Captured::Unchanged);
            }
            if self.shared.cond.wait_until(&mut slot, deadline).timed_out() {
                if let Some(f) = slot.frame.take() {
                    break f;
                }
                drop(slot);
                if !CGDisplayIsActive(self.display) {
                    return Err(MediaError::NoDisplay(self.display));
                }
                return Ok(Captured::Timeout);
            }
        };
        drop(slot);

        let pb = &buf.0;
        if CVPixelBufferGetPixelFormatType(pb) != kCVPixelFormatType_32BGRA {
            return Err(MediaError::Other(anyhow::anyhow!("unexpected pixel format")));
        }
        if unsafe { CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) } != 0 {
            return Err(MediaError::Other(anyhow::anyhow!("CVPixelBufferLockBaseAddress failed")));
        }
        let base = CVPixelBufferGetBaseAddress(pb) as *const u8;
        let (w, h, stride) = (CVPixelBufferGetWidth(pb), CVPixelBufferGetHeight(pb), CVPixelBufferGetBytesPerRow(pb));
        if base.is_null() || w == 0 || h == 0 {
            unsafe { CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) };
            return Ok(Captured::Unchanged);
        }
        LENT.lock().insert(base as usize, PixelBuffer(pb.clone()));
        self.current = Some(Locked { buf, base: base as usize });
        // SAFETY: the buffer stays locked and retained in `self.current` until the next call to `next` (which needs
        // `&mut self`, so the returned borrow has ended by then).
        let bgra = unsafe { std::slice::from_raw_parts(base, stride * (h - 1) + w * 4) };
        Ok(Captured::Frame(FrameRef { width: w as u32, height: h as u32, stride, bgra, captured_at: at }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_sizes() {
        assert_eq!(output_size(3024, 1964, 0), (3024, 1964));
        assert_eq!(output_size(3024, 1964, 1920), (1920, 1246));
        assert_eq!(output_size(1920, 1080, 2560), (1920, 1080));
        assert_eq!(output_size(1365, 767, 0), (1364, 766));
        assert_eq!(output_size(5120, 2880, 1280), (1280, 720));
    }

    #[test]
    fn captures_main_display_when_permitted() {
        if permission(PermissionKind::ScreenRecording) != PermissionState::Granted {
            eprintln!("skipped: no screen recording permission");
            return;
        }
        let d = displays().unwrap().remove(0);
        let opts = CaptureOptions { display: d.id, max_width: 1280, fps: 30, show_cursor: false };
        let mut cap = match SckCapturer::new(&opts) {
            Ok(c) => c,
            Err(MediaError::Permission(p)) => {
                eprintln!("skipped: {p} denied");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (w, h) = cap.size();
        assert!(w <= 1280 && w % 2 == 0 && h % 2 == 0);
        let mut frames = 0;
        let mut lent = 0usize;
        let start = Instant::now();
        while frames == 0 && start.elapsed() < Duration::from_secs(5) {
            if let Captured::Frame(f) = cap.next(Duration::from_millis(500)).unwrap() {
                assert_eq!((f.width, f.height), (w, h));
                assert!(f.stride >= w as usize * 4);
                assert!(f.bgra.len() >= f.stride * (h as usize - 1) + w as usize * 4);
                assert!(surface_for(f.bgra).is_some(), "frame is registered for zero-copy encoding");
                lent = f.bgra.as_ptr() as usize;
                frames += 1;
            }
        }
        assert!(frames > 0, "no frame within 5 s");
        assert!(LENT.lock().contains_key(&lent), "the current frame stays lent until the next call");
        drop(cap);
        assert!(!LENT.lock().contains_key(&lent), "dropping the capturer returns its frame");
    }

    #[test]
    fn unknown_display() {
        let opts = CaptureOptions { display: 0xDEAD, max_width: 0, fps: 30, show_cursor: false };
        assert!(matches!(SckCapturer::new(&opts), Err(MediaError::NoDisplay(0xDEAD))));
    }
}
