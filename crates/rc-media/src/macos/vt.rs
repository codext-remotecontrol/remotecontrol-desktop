//! Hardware H.264 encoder with VideoToolbox.
//!
//! Low-latency rate control (`EnableLowLatencyRateControl`), real time, no frame reordering, Constrained High
//! profile (High / Main as fallbacks) at an automatic level, key frames only on demand, live bitrate changes. Output
//! is converted from AVCC to Annex B with SPS/PPS in front of every key frame. BT.601 limited range, like OpenH264.
//! CAVLC, not CABAC: viewers without WebCodecs decode with OpenH264, which turns VideoToolbox's CABAC P frames into
//! garbage within a few frames.
//!
//! VideoToolbox encodes in a separate service process, and its calls block, without a timeout, while that service
//! does not answer (a stopped service stalls `VTCompressionSessionEncodeFrame` for as long as it is stopped). The
//! session therefore lives on the encoder's own thread and every call has a deadline: one that is missed gives the
//! session up, the encoder fails, and `open_encoder` uses OpenH264 for a while. A service that crashes is restarted
//! by VideoToolbox within a few seconds; that counts as a stall too.

use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_media::{
    CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
    kCMSampleAttachmentKey_NotSync, kCMTimeInvalid, kCMVideoCodecType_H264,
};
use objc2_core_video::{
    CVAttachmentMode, CVBuffer, CVPixelBuffer, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, kCVImageBufferColorPrimaries_ITU_R_709_2,
    kCVImageBufferColorPrimariesKey, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferTransferFunctionKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVImageBufferYCbCrMatrixKey, kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use objc2_video_toolbox::*;
use parking_lot::{Condvar, Mutex};

use super::capture;
use crate::h264;
use crate::*;

type Output = Result<Option<EncodedFrame>>;

#[derive(Default)]
struct Shared {
    out: Mutex<VecDeque<Output>>,
    cond: Condvar,
}

/// Longest wait for a session to be created and tested, and for any other call.
const OPEN_LIMIT: Duration = Duration::from_secs(5);
const CALL_LIMIT: Duration = Duration::from_secs(2);
const LATE_OUTPUT: Duration = Duration::from_millis(500);
/// How long `open_encoder` skips VideoToolbox after a call missed its deadline.
const REST: Duration = Duration::from_secs(600);

static STALLED_AT: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);

/// VideoToolbox missed a deadline in the last [`REST`].
pub(super) fn resting() -> bool {
    STALLED_AT.lock().is_some_and(|t| t.elapsed() < REST)
}

fn stalled(what: &str, limit: Duration) -> MediaError {
    MediaError::Other(anyhow::anyhow!(
        "VideoToolbox did not answer ({what}) within {limit:?}"
    ))
}

fn os_err(what: &str, status: i32) -> MediaError {
    MediaError::Other(anyhow::anyhow!("VideoToolbox {what} failed ({status})"))
}

fn is_key_frame(sample: &CMSampleBuffer) -> bool {
    autoreleasepool(|_| {
        let Some(attachments) = (unsafe { sample.sample_attachments_array(false) }) else {
            return true;
        };
        // SAFETY: CFArray / CFDictionary / CFString are toll-free bridged to their NS counterparts.
        let array: &NSArray<AnyObject> = unsafe { &*(&*attachments as *const CFArray).cast() };
        let Some(info) = array
            .firstObject()
            .and_then(|i| i.downcast::<NSDictionary>().ok())
        else {
            return true;
        };
        let info: &NSDictionary<NSString, AnyObject> =
            unsafe { &*(&*info as *const NSDictionary).cast() };
        let key: &NSString =
            unsafe { &*(kCMSampleAttachmentKey_NotSync as *const CFString).cast() };
        !info
            .objectForKey(key)
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .is_some_and(|n| n.boolValue())
    })
}

fn to_annex_b(sample: &CMSampleBuffer) -> Result<EncodedFrame> {
    let key = is_key_frame(sample);
    let fmt =
        unsafe { sample.format_description() }.ok_or_else(|| os_err("format description", 0))?;
    let block = unsafe { sample.data_buffer() }.ok_or_else(|| os_err("data buffer", 0))?;
    let len = unsafe { block.data_length() };
    let mut avcc = vec![0u8; len];
    let status =
        unsafe { block.copy_data_bytes(0, len, NonNull::new(avcc.as_mut_ptr().cast()).unwrap()) };
    if status != 0 {
        return Err(os_err("CMBlockBufferCopyDataBytes", status));
    }
    let mut count = 0usize;
    let mut nal_len: c_int = 0;
    let status = unsafe {
        CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            &fmt,
            0,
            null_mut(),
            null_mut(),
            &mut count,
            &mut nal_len,
        )
    };
    if status != 0 {
        return Err(os_err("parameter sets", status));
    }
    let mut data = Vec::with_capacity(len + 64);
    if key {
        for i in 0..count {
            let mut ptr: *const u8 = null();
            let mut size = 0usize;
            let status = unsafe {
                CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    &fmt,
                    i,
                    &mut ptr,
                    &mut size,
                    null_mut(),
                    null_mut(),
                )
            };
            if status != 0 || ptr.is_null() {
                return Err(os_err("parameter set", status));
            }
            h264::push_nal(&mut data, unsafe { std::slice::from_raw_parts(ptr, size) });
        }
    }
    h264::avcc_to_annex_b(&avcc, nal_len as usize, &mut data)
        .map_err(|e| MediaError::Other(anyhow::anyhow!(e)))?;
    Ok(EncodedFrame { data, key })
}

unsafe extern "C-unwind" fn on_output(
    refcon: *mut c_void,
    _frame: *mut c_void,
    status: i32,
    flags: VTEncodeInfoFlags,
    sample: *mut CMSampleBuffer,
) {
    // SAFETY: `refcon` is the `Arc<Shared>` the encoder keeps alive until the session is invalidated.
    let shared = unsafe { &*(refcon as *const Shared) };
    let res = if status != 0 {
        Err(os_err("encode", status))
    } else if let Some(sample) =
        unsafe { sample.as_ref() }.filter(|_| !flags.contains(VTEncodeInfoFlags::FrameDropped))
    {
        to_annex_b(sample).map(Some)
    } else {
        Ok(None)
    };
    shared.out.lock().push_back(res);
    shared.cond.notify_all();
}

fn number(v: i64) -> CFRetained<CFNumber> {
    CFNumber::new_i64(v)
}

struct Session {
    session: CFRetained<VTCompressionSession>,
    pool: Option<CFRetained<CVPixelBufferPool>>,
    /// BGRA surface -> NV12 (BT.601 limited) on the GPU, for frames straight from ScreenCaptureKit.
    transfer: Option<CFRetained<VTPixelTransferSession>>,
    profile: &'static str,
}

impl Session {
    fn set(&self, key: &CFString, value: &CFType) -> i32 {
        unsafe { VTSessionSetProperty(&self.session, key, Some(value)) }
    }

    fn require(&self, what: &str, key: &CFString, value: &CFType) -> Result<()> {
        match self.set(key, value) {
            0 => Ok(()),
            s => Err(os_err(what, s)),
        }
    }

    fn set_bitrate(&self, bps: u32) -> Result<()> {
        self.require(
            "AverageBitRate",
            unsafe { kVTCompressionPropertyKey_AverageBitRate },
            &number(bps as i64),
        )?;
        let bytes = number(bps as i64 * 3 / 16);
        let secs = number(1);
        let limits = CFArray::<CFNumber>::from_retained_objects(&[bytes, secs]);
        let _ = self.set(unsafe { kVTCompressionPropertyKey_DataRateLimits }, &limits);
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            if let Some(t) = &self.transfer {
                t.invalidate();
            }
            self.session.complete_frames(kCMTimeInvalid);
            self.session.invalidate();
        }
    }
}

fn pixel_transfer() -> Option<CFRetained<VTPixelTransferSession>> {
    let mut raw: *mut VTPixelTransferSession = null_mut();
    let status = unsafe { VTPixelTransferSession::create(None, NonNull::from(&mut raw)) };
    let session = unsafe { CFRetained::from_raw(NonNull::new(raw).filter(|_| status == 0)?) };
    unsafe {
        VTSessionSetProperty(
            &session,
            kVTPixelTransferPropertyKey_RealTime,
            Some(CFBoolean::new(true)),
        );
        VTSessionSetProperty(
            &session,
            kVTPixelTransferPropertyKey_DestinationYCbCrMatrix,
            Some(kCVImageBufferYCbCrMatrix_ITU_R_601_4),
        );
    }
    Some(session)
}

/// Marks a pixel buffer as BT.601 matrix, BT.709 primaries and transfer (sRGB screen content).
fn tag_colors(pb: &CVPixelBuffer) {
    let mode = CVAttachmentMode::ShouldPropagate;
    unsafe {
        CVBuffer::set_attachment(
            pb,
            kCVImageBufferYCbCrMatrixKey,
            kCVImageBufferYCbCrMatrix_ITU_R_601_4,
            mode,
        );
        CVBuffer::set_attachment(
            pb,
            kCVImageBufferColorPrimariesKey,
            kCVImageBufferColorPrimaries_ITU_R_709_2,
            mode,
        );
        CVBuffer::set_attachment(
            pb,
            kCVImageBufferTransferFunctionKey,
            kCVImageBufferTransferFunction_ITU_R_709_2,
            mode,
        );
    }
}

/// Locks a bi-planar pixel buffer and hands its Y and UV planes (with strides) to `f`.
fn with_planes(
    pb: &CVPixelBuffer,
    f: impl FnOnce(&mut [u8], usize, &mut [u8], usize) -> Result<()>,
) -> Result<()> {
    if unsafe { CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::empty()) } != 0 {
        return Err(os_err("lock pixel buffer", 0));
    }
    let plane = |i: usize| {
        let base = CVPixelBufferGetBaseAddressOfPlane(pb, i) as *mut u8;
        let stride = CVPixelBufferGetBytesPerRowOfPlane(pb, i);
        let rows = CVPixelBufferGetHeightOfPlane(pb, i);
        (base, stride, rows)
    };
    let ((yb, ys, yr), (cb, cs, cr)) = (plane(0), plane(1));
    let res = if yb.is_null() || cb.is_null() {
        Err(os_err("pixel buffer planes", 0))
    } else {
        // SAFETY: the planes are locked for writing and `rows * stride` bytes long.
        let y = unsafe { std::slice::from_raw_parts_mut(yb, ys * yr) };
        let uv = unsafe { std::slice::from_raw_parts_mut(cb, cs * cr) };
        f(y, ys, uv, cs)
    };
    unsafe { CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::empty()) };
    res
}

type Job = Box<dyn FnOnce() + Send>;

/// The encoder; its calls into VideoToolbox run on its own thread (see the module docs).
pub struct VtEncoder {
    /// Here between calls; gone for good after a call missed its deadline.
    core: Option<Box<Core>>,
    jobs: mpsc::Sender<Job>,
    #[cfg(test)]
    delay: Duration,
}

/// A pixel buffer handed to the encoder thread.
struct Input(CFRetained<CVPixelBuffer>);

// SAFETY: CVPixelBuffer is a thread-safe CF object; the encoder thread only reads it.
unsafe impl Send for Input {}

struct Core {
    shared: Arc<Shared>,
    session: Option<Session>,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    start: Instant,
    last_pts: i64,
    /// Frames sent to the encoder whose output we haven't collected.
    pending: usize,
    gpu_convert: bool,
    need_key: bool,
    last_convert: Duration,
}

// SAFETY: VTCompressionSession and CVPixelBufferPool are thread-safe CF objects; access goes through `&mut self`.
unsafe impl Send for Core {}

impl Drop for VtEncoder {
    /// Tears the session down on the encoder thread and waits for that, but not longer than any other call.
    fn drop(&mut self) {
        if self.core.is_some() {
            let _ = self.call("teardown", CALL_LIMIT, |c| {
                c.session = None;
                Ok(())
            });
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // The session's output callback points at `shared`: tear the session down (it flushes pending frames)
        // while `shared` is still alive.
        self.session = None;
    }
}

impl VtEncoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self> {
        let (jobs, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("rc-videotoolbox".into())
            .spawn(move || {
                crate::prioritize_current_thread();
                rx.into_iter().for_each(|job| job())
            })
            .map_err(|e| MediaError::Other(e.into()))?;
        let core = Core {
            shared: Arc::default(),
            session: None,
            width: cfg.width & !1,
            height: cfg.height & !1,
            fps: cfg.fps.clamp(1, 240),
            bitrate: cfg.bitrate_bps.max(100_000),
            start: Instant::now(),
            last_pts: -1,
            pending: 0,
            gpu_convert: false,
            need_key: true,
            last_convert: Duration::ZERO,
        };
        let mut enc = Self {
            core: Some(Box::new(core)),
            jobs,
            #[cfg(test)]
            delay: Duration::ZERO,
        };
        enc.call("open", OPEN_LIMIT, |c| {
            c.session = Some(c.create_session()?);
            c.verify_color()?;
            c.need_key = true;
            Ok(())
        })?;
        Ok(enc)
    }

    /// Runs `f` on the encoder thread and waits at most `limit` for it.
    fn call<R: Send + 'static>(
        &mut self,
        what: &'static str,
        limit: Duration,
        f: impl FnOnce(&mut Core) -> Result<R> + Send + 'static,
    ) -> Result<R> {
        let mut core = self.core.take().ok_or_else(|| stalled(what, limit))?;
        #[cfg(test)]
        let delay = self.delay;
        let (tx, rx) = mpsc::sync_channel(1);
        let job: Job = Box::new(move || {
            #[cfg(test)]
            std::thread::sleep(delay);
            let res = f(&mut core);
            // Dropped here, on this thread, if the caller gave up.
            let _ = tx.send((core, res));
        });
        let _ = self.jobs.send(job);
        match rx.recv_timeout(limit) {
            Ok((core, res)) => {
                self.core = Some(core);
                res
            }
            Err(_) => {
                *STALLED_AT.lock() = Some(Instant::now());
                Err(stalled(what, limit))
            }
        }
    }

    /// The H.264 profile the session runs with ("ConstrainedHigh", "High" or "Main").
    pub fn profile(&self) -> &'static str {
        self.core
            .as_ref()
            .and_then(|c| c.session.as_ref())
            .map_or("", |s| s.profile)
    }

    /// Time the last `encode` spent getting the frame into the encoder's NV12 buffer (GPU or CPU conversion).
    pub fn last_convert_time(&self) -> Duration {
        self.core
            .as_ref()
            .map_or(Duration::ZERO, |c| c.last_convert)
    }

    /// Converts frames that come straight from the ScreenCaptureKit capturer on the GPU (VTPixelTransferSession)
    /// instead of the CPU. Off by default: the CPU conversion (NEON, ~1.8 ms at 3024x1986) finishes the frame
    /// ~0.7 ms sooner because the encoder waits for the GPU work; on means less CPU load.
    pub fn set_gpu_convert(&mut self, on: bool) {
        if let Some(c) = &mut self.core {
            c.gpu_convert = on;
        }
    }
}

impl Core {
    fn create_session(&self) -> Result<Session> {
        let (w, h) = (self.width, self.height);
        if w < 16 || h < 16 {
            return Err(MediaError::Other(anyhow::anyhow!(
                "picture too small: {w}x{h}"
            )));
        }
        let t = CFBoolean::new(true);
        let spec = CFDictionary::<CFString, CFType>::from_slices(
            &[
                unsafe { kVTVideoEncoderSpecification_EnableLowLatencyRateControl },
                unsafe { kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder },
            ],
            &[t, t],
        );
        let empty = CFDictionary::<CFString, CFType>::empty();
        let (fmt, wn, hn) = (
            number(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange as i64),
            number(w as i64),
            number(h as i64),
        );
        let attrs = CFDictionary::<CFString, CFType>::from_slices(
            &[
                unsafe { kCVPixelBufferPixelFormatTypeKey },
                unsafe { kCVPixelBufferWidthKey },
                unsafe { kCVPixelBufferHeightKey },
                unsafe { kCVPixelBufferIOSurfacePropertiesKey },
            ],
            &[&fmt, &wn, &hn, &empty],
        );
        let mut raw: *mut VTCompressionSession = null_mut();
        let status = unsafe {
            VTCompressionSession::create(
                None,
                w as i32,
                h as i32,
                kCMVideoCodecType_H264,
                Some(spec.as_opaque()),
                Some(attrs.as_opaque()),
                None,
                Some(on_output),
                Arc::as_ptr(&self.shared) as *mut c_void,
                NonNull::from(&mut raw),
            )
        };
        let session = NonNull::new(raw)
            .filter(|_| status == 0)
            .ok_or_else(|| os_err("session create", status))?;
        let mut s = Session {
            session: unsafe { CFRetained::from_raw(session) },
            pool: None,
            transfer: None,
            profile: "",
        };

        s.require("RealTime", unsafe { kVTCompressionPropertyKey_RealTime }, t)?;
        s.require(
            "AllowFrameReordering",
            unsafe { kVTCompressionPropertyKey_AllowFrameReordering },
            CFBoolean::new(false),
        )?;
        let profiles = unsafe {
            [
                (
                    kVTProfileLevel_H264_ConstrainedHigh_AutoLevel,
                    "ConstrainedHigh",
                ),
                (kVTProfileLevel_H264_High_AutoLevel, "High"),
                (kVTProfileLevel_H264_Main_AutoLevel, "Main"),
            ]
        };
        for (level, name) in profiles {
            if s.set(unsafe { kVTCompressionPropertyKey_ProfileLevel }, level) == 0 {
                s.profile = name;
                break;
            }
        }
        if s.profile.is_empty() {
            return Err(os_err("ProfileLevel", -1));
        }
        s.set_bitrate(self.bitrate)?;
        unsafe {
            s.set(
                kVTCompressionPropertyKey_ExpectedFrameRate,
                &number(h264::level_fps(w, h, self.fps) as i64),
            );
            s.set(
                kVTCompressionPropertyKey_MaxKeyFrameInterval,
                &number(i32::MAX as i64),
            );
            s.set(
                kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration,
                &number(0),
            );
            s.set(
                kVTCompressionPropertyKey_H264EntropyMode,
                kVTH264EntropyMode_CAVLC,
            );
            s.set(
                kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality,
                t,
            );
            s.set(
                kVTCompressionPropertyKey_ColorPrimaries,
                kCVImageBufferColorPrimaries_ITU_R_709_2,
            );
            s.set(
                kVTCompressionPropertyKey_TransferFunction,
                kCVImageBufferTransferFunction_ITU_R_709_2,
            );
            s.set(
                kVTCompressionPropertyKey_YCbCrMatrix,
                kCVImageBufferYCbCrMatrix_ITU_R_601_4,
            );
            let status = s.session.prepare_to_encode_frames();
            if status != 0 {
                return Err(os_err("prepare", status));
            }
            s.pool = s.session.pixel_buffer_pool();
        }
        s.transfer = pixel_transfer();
        Ok(s)
    }

    /// An NV12 (BT.601 limited range) pixel buffer from the session's pool holding `frame`, converted in one pass
    /// from the caller's (or the capture surface's) memory; on the GPU when enabled and the frame is a capture surface.
    fn input_buffer(
        &self,
        frame: &FrameRef<'_>,
        w: u32,
        h: u32,
    ) -> Result<CFRetained<CVPixelBuffer>> {
        let session = self.session.as_ref().ok_or_else(|| os_err("session", 0))?;
        let pool = session
            .pool
            .as_ref()
            .ok_or_else(|| os_err("pixel buffer pool", 0))?;
        let mut raw: *mut CVPixelBuffer = null_mut();
        let status =
            unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut raw)) };
        let pb = NonNull::new(raw)
            .filter(|_| status == 0)
            .ok_or_else(|| os_err("pixel buffer", status))?;
        let pb = unsafe { CFRetained::from_raw(pb) };
        tag_colors(&pb);
        if self.gpu_convert
            && let Some(transfer) = &session.transfer
            && let Some(src) = capture::surface_for(frame.bgra)
            && CVPixelBufferGetWidth(&src) == w as usize
            && CVPixelBufferGetHeight(&src) == h as usize
        {
            match unsafe { transfer.transfer_image(&src, &pb) } {
                0 => return Ok(pb),
                s => tracing::debug!("pixel transfer failed ({s}), converting on the CPU"),
            }
        }
        with_planes(&pb, |y, ys, uv, uvs| {
            color::bgra_to_nv12(frame.bgra, frame.stride, w, h, y, ys, uv, uvs)
        })?;
        Ok(pb)
    }

    /// Encodes a mid-gray key frame and checks that VideoToolbox signals BT.601 limited range, like every other
    /// encoder here. Some systems (e.g. virtual machines) encode full range no matter what we ask for.
    fn verify_color(&mut self) -> Result<()> {
        let session = self.session.as_ref().ok_or_else(|| os_err("session", 0))?;
        let pool = session
            .pool
            .as_ref()
            .ok_or_else(|| os_err("pixel buffer pool", 0))?;
        let mut raw: *mut CVPixelBuffer = null_mut();
        let status =
            unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut raw)) };
        let pb = NonNull::new(raw)
            .filter(|_| status == 0)
            .ok_or_else(|| os_err("pixel buffer", status))?;
        let pb = unsafe { CFRetained::from_raw(pb) };
        tag_colors(&pb);
        with_planes(&pb, |y, _, uv, _| {
            y.fill(128);
            uv.fill(128);
            Ok(())
        })?;
        self.last_pts += 1;
        let out = self.submit(&pb, unsafe { CMTime::new(self.last_pts, 1_000_000) }, true)?;
        let sps = out
            .as_ref()
            .and_then(|f| h264::find_nal(&f.data, 7))
            .and_then(h264::parse_sps);
        match sps.and_then(|s| s.color) {
            Some(c) if !c.full_range && c.matrix == 6 => Ok(()),
            other => Err(MediaError::Unsupported(if other.is_some() {
                "VideoToolbox ignores the requested BT.601 limited range here"
            } else {
                "VideoToolbox stream without colour description"
            })),
        }
    }

    fn submit(&mut self, pb: &CVPixelBuffer, pts: CMTime, force_key: bool) -> Output {
        let props = force_key.then(|| {
            CFDictionary::<CFString, CFBoolean>::from_slices(
                &[unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }],
                &[CFBoolean::new(true)],
            )
        });
        let session = &self
            .session
            .as_ref()
            .ok_or_else(|| os_err("session", 0))?
            .session;
        let mut flags = VTEncodeInfoFlags::empty();
        let status = unsafe {
            session.encode_frame(
                pb,
                pts,
                kCMTimeInvalid,
                props.as_deref().map(|p| p.as_opaque()),
                null_mut(),
                &mut flags,
            )
        };
        if status != 0 {
            self.session = None;
            return Err(os_err("EncodeFrame", status));
        }
        self.pending += 1;
        self.take_output(pts)
    }

    fn next_pts(&mut self, frame: &FrameRef<'_>) -> CMTime {
        let us = frame
            .captured_at
            .saturating_duration_since(self.start)
            .as_micros() as i64;
        self.last_pts = us.max(self.last_pts + 1);
        unsafe { CMTime::new(self.last_pts, 1_000_000) }
    }

    fn take_output(&mut self, pts: CMTime) -> Output {
        let mut out = self.shared.out.lock();
        let deadline = Instant::now() + Duration::from_millis(30);
        while out.len() < self.pending {
            if self.shared.cond.wait_until(&mut out, deadline).timed_out() {
                break;
            }
        }
        if out.len() < self.pending {
            drop(out);
            if let Some(s) = &self.session {
                unsafe { s.session.complete_frames(pts) };
            }
            out = self.shared.out.lock();
            // A busy Mac hands it over later still. On a still screen no other call would fetch it.
            let deadline = Instant::now() + LATE_OUTPUT;
            while out.len() < self.pending {
                if self.shared.cond.wait_until(&mut out, deadline).timed_out() {
                    break;
                }
            }
        }
        let res = out.pop_front();
        drop(out);
        match res {
            Some(r) => {
                self.pending -= 1;
                r
            }
            None => Ok(None),
        }
    }
}

impl VideoEncoder for VtEncoder {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>> {
        let (w, h) = (frame.width & !1, frame.height & !1);
        let mut force_key = force_key;
        let core = self
            .core
            .as_ref()
            .ok_or_else(|| stalled("encode", CALL_LIMIT))?;
        if (w, h) != (core.width, core.height) || core.session.is_none() {
            self.call("new session", OPEN_LIMIT, move |c| {
                c.session = None;
                c.shared.out.lock().clear();
                c.pending = 0;
                (c.width, c.height) = (w, h);
                c.session = Some(c.create_session()?);
                Ok(())
            })?;
            force_key = true;
        }
        let Some(core) = self.core.as_mut() else {
            unreachable!("present after a call that succeeded")
        };
        let t = Instant::now();
        let pb = Input(core.input_buffer(frame, w, h)?);
        core.last_convert = t.elapsed();
        let pts = core.next_pts(frame);
        let key = std::mem::take(&mut core.need_key) || force_key;
        self.call("EncodeFrame", CALL_LIMIT, move |c| {
            let pb = pb;
            c.submit(&pb.0, pts, key)
        })
    }

    fn set_bitrate(&mut self, bps: u32) {
        let bps = bps.max(100_000);
        let Some(core) = self.core.as_mut() else {
            return;
        };
        if bps == core.bitrate {
            return;
        }
        core.bitrate = bps;
        let res = self.call("AverageBitRate", CALL_LIMIT, move |c| match &c.session {
            Some(s) => s.set_bitrate(bps),
            None => Ok(()),
        });
        if let Err(e) = res {
            tracing::warn!("{e}");
        }
    }

    fn name(&self) -> &'static str {
        "videotoolbox"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openh264_codec::tests::{
        check_colors, frame_ref, noisy_frame, roundtrip, screen_frame,
    };

    fn cfg(w: u32, h: u32, bitrate: u32) -> EncoderConfig {
        EncoderConfig {
            width: w,
            height: h,
            fps: 30,
            bitrate_bps: bitrate,
            hardware: true,
        }
    }

    /// VideoToolbox on shared CI runners sometimes fails a session that worked a moment ago with -12912
    /// (kVTVideoEncoderMalfunctionErr) or stops answering. On CI such a test runs once more and is skipped with a
    /// notice if the encoder malfunctions again; any other failure (and every failure off CI) still fails the test.
    ///
    /// Found by running these tests hundreds of times on macos-15 runners: the runner's encoder service
    /// (VTEncoderXPCService, VCPRealtimeEncoder) segfaults now and then, on some runner VMs in most runs and on
    /// others never, most often while `roundtrip_through_openh264_decoder` runs. All sessions of the process share
    /// that service, so the crash hits whichever tests encode at that moment: a call that never returns (before
    /// the deadlines this hung the whole job), an unrequested key frame, a lost bitrate change, and rarely an abort
    /// in VideoProcessing's rate control or a test process that does not exit even on SIGKILL. Never seen on a Mac.
    fn hardware_test(body: impl Fn()) {
        let run = || std::panic::catch_unwind(std::panic::AssertUnwindSafe(&body));
        let message = |e: &Box<dyn std::any::Any + Send>| {
            e.downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
        };
        let malfunction = |e: &Box<dyn std::any::Any + Send>| {
            message(e).is_some_and(|m| {
                m.contains("-12912") || m.contains("did not answer") || m.contains(RESTARTED)
            })
        };
        let Err(e) = run() else { return };
        if std::env::var_os("CI").is_none() || !malfunction(&e) {
            std::panic::resume_unwind(e);
        }
        eprintln!("VideoToolbox malfunction (-12912) on the CI runner, retrying once");
        if let Err(e) = run() {
            if !malfunction(&e) {
                std::panic::resume_unwind(e);
            }
            use std::io::Write;
            let _ = writeln!(
                std::io::stdout(),
                "::notice title=rc-media encoder::VideoToolbox malfunctioned twice (-12912 or no answer) on this runner; test skipped"
            );
        }
    }

    /// In a test's panic message: the encoder service was replaced mid-sequence (`hardware_test` retries, then skips).
    const RESTARTED: &str = "VideoToolbox encoder service restarted";

    fn encoder_service_pids() -> String {
        std::process::Command::new("pgrep")
            .arg("VTEncoderXPCService")
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default()
    }

    fn encoder(w: u32, h: u32, bitrate: u32) -> Option<VtEncoder> {
        match VtEncoder::new(&cfg(w, h, bitrate)) {
            Ok(e) => Some(e),
            Err(e) if std::env::var_os("CI").is_some() => {
                eprintln!("skipped, no hardware encoder on this runner: {e}");
                None
            }
            Err(e) => panic!("VideoToolbox: {e}"),
        }
    }

    /// Leaves a GitHub Actions annotation (bypasses the test output capture) saying which encoder CI really tested.
    #[test]
    fn report_encoder_on_ci() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let msg = match VtEncoder::new(&cfg(1280, 720, 4_000_000)) {
            Ok(e) => format!(
                "VideoToolbox available ({} profile), hardware tests ran",
                e.profile()
            ),
            Err(e) => {
                format!("VideoToolbox not usable on this runner ({e}); hardware tests skipped")
            }
        };
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), "::notice title=rc-media encoder::{msg}");
    }

    #[test]
    fn roundtrip_through_openh264_decoder() {
        hardware_test(|| {
            let (w, h) = (1280, 720);
            let Some(mut enc) = encoder(w, h, 8_000_000) else {
                return;
            };
            eprintln!("profile {}", enc.profile());
            let sizes = roundtrip(&mut enc, w, h, 40, &[20, 21, 33]);
            assert_eq!(sizes.len(), 40, "no frame may be dropped");
            let keys: Vec<usize> = sizes
                .iter()
                .enumerate()
                .filter(|(_, s)| s.0)
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                keys,
                vec![0, 20, 21, 33],
                "key frames only at start and on demand"
            );
        })
    }

    /// Moving content without key frames in between, decoded by OpenH264 as viewers without WebCodecs do. With
    /// CABAC the picture fell apart from the second P frame on (PSNR about 20 dB). On the CI runners the encoder
    /// service crashes now and then: a new one sends a key frame nobody asked for, and the P frames after it decode
    /// at about 20 dB (7 of 7 failures in 10 runs); that counts as a malfunction, any other bad frame fails.
    #[test]
    fn long_sequence_decodes_with_openh264() {
        hardware_test(|| {
            let (w, h) = (640, 360);
            let Some(mut enc) = encoder(w, h, 4_000_000) else {
                return;
            };
            let mut dec = crate::openh264_codec::OpenH264Decoder::new().unwrap();
            let mut cap = crate::synthetic::SyntheticCapturer::new(w, h, 1000);
            let mut yuv = crate::color::I420::default();
            let pids = encoder_service_pids();
            let (mut n, mut unasked_key) = (0, None);
            while n < 120 {
                let Captured::Frame(f) = cap.next(Duration::from_millis(100)).unwrap() else {
                    continue;
                };
                let src = f.bgra.to_vec();
                let Some(out) = enc.encode(&frame_ref(&src, w, h), false).unwrap() else {
                    continue;
                };
                if out.key && n > 0 {
                    unasked_key.get_or_insert(n);
                }
                let d = dec.decode(&out.data).unwrap().expect("decoded picture");
                crate::color::bgra_to_i420(&src, w as usize * 4, w, h, &mut yuv).unwrap();
                let luma = (w * h) as usize;
                let p = crate::color::psnr(&yuv.data[..luma], &d.i420[..luma]);
                if p <= 35.0 {
                    let now = encoder_service_pids();
                    if let Some(k) = unasked_key.filter(|_| now != pids) {
                        panic!(
                            "{RESTARTED} (pids {pids} -> {now}, unrequested key frame {k}): frame {n} at {p:.1} dB"
                        );
                    }
                    panic!("frame {n}: Y PSNR {p:.1} dB (unrequested key frame: {unasked_key:?})");
                }
                n += 1;
            }
        })
    }

    #[test]
    fn colors_survive_encoding() {
        hardware_test(|| {
            let Some(mut enc) = encoder(320, 192, 4_000_000) else {
                return;
            };
            check_colors(&mut enc);
        })
    }

    #[test]
    fn sps_signals_profile_color_and_no_reordering() {
        hardware_test(|| {
            let Some(mut enc) = encoder(640, 360, 2_000_000) else {
                return;
            };
            let src = screen_frame(640, 360, 0);
            let key = enc
                .encode(&frame_ref(&src, 640, 360), true)
                .unwrap()
                .unwrap();
            let sps = h264::parse_sps(h264::find_nal(&key.data, 7).unwrap()).unwrap();
            eprintln!("{sps:?}");
            assert!(matches!(sps.profile_idc, 77 | 100), "main or high profile");
            let pps = h264::find_nal(&key.data, 8).and_then(h264::pps_cabac);
            assert_eq!(pps, Some(false), "CAVLC");
            assert_eq!((sps.width, sps.height), (640, 360));
            let color = sps.color.expect("VUI colour description");
            assert_eq!(
                (color.full_range, color.matrix),
                (false, 6),
                "BT.601 limited range"
            );
            assert_ne!(sps.max_reorder, Some(1));
        })
    }

    #[test]
    fn bitrate_change_takes_effect() {
        hardware_test(|| {
            let (w, h) = (1280, 720);
            let Some(mut enc) = encoder(w, h, 20_000_000) else {
                return;
            };
            let total = |enc: &mut VtEncoder, from: u32| -> usize {
                (from..from + 30)
                    .map(|t| {
                        let src = noisy_frame(w, h, t);
                        let f = FrameRef {
                            width: w,
                            height: h,
                            stride: w as usize * 4,
                            bgra: &src,
                            captured_at: enc.core.as_ref().unwrap().start
                                + Duration::from_millis(t as u64 * 33),
                        };
                        enc.encode(&f, false).unwrap().map_or(0, |f| f.data.len())
                    })
                    .sum()
            };
            total(&mut enc, 0);
            let high = total(&mut enc, 30);
            enc.set_bitrate(1_000_000);
            total(&mut enc, 60);
            let low = total(&mut enc, 90);
            eprintln!("videotoolbox bytes per second: 20 Mbps {high}, 1 Mbps {low}");
            assert!(
                low * 10 < high * 6,
                "bitrate change had no effect: {high} -> {low}"
            );
            assert!(
                low < 1_000_000 / 8 * 3,
                "far above the 1 Mbps target: {low} bytes/s"
            );
        })
    }

    #[test]
    fn size_change_recreates_session() {
        hardware_test(|| {
            let Some(mut enc) = encoder(640, 360, 2_000_000) else {
                return;
            };
            roundtrip(&mut enc, 640, 360, 3, &[]);
            let src = screen_frame(800, 600, 1);
            let out = enc
                .encode(&frame_ref(&src, 800, 600), false)
                .unwrap()
                .unwrap();
            assert!(out.key);
            let sps = h264::parse_sps(h264::find_nal(&out.data, 7).unwrap()).unwrap();
            assert_eq!((sps.width, sps.height), (800, 600));
        })
    }

    /// Real screen content: capture -> VideoToolbox -> OpenH264 decoder, compared with the captured picture.
    #[test]
    fn real_screen_roundtrip() {
        hardware_test(|| {
            if permission(PermissionKind::ScreenRecording) != PermissionState::Granted {
                eprintln!("skipped: no screen recording permission");
                return;
            }
            let d = displays().unwrap().remove(0);
            let opts = CaptureOptions {
                display: d.id,
                max_width: 1920,
                fps: 30,
                show_cursor: true,
            };
            let Ok(mut cap) = capture::SckCapturer::new(&opts) else {
                return;
            };
            let (w, h) = cap.size();
            let Some(mut enc) = encoder(w, h, 20_000_000) else {
                return;
            };
            let mut dec = crate::openh264_codec::OpenH264Decoder::new().unwrap();
            let mut yuv = crate::color::I420::default();
            let (mut done, start) = (0, Instant::now());
            while done < 6 && start.elapsed() < Duration::from_secs(5) {
                let Captured::Frame(f) = cap.next(Duration::from_millis(500)).unwrap() else {
                    continue;
                };
                let out = enc.encode(&f, done == 0).unwrap().expect("encoded frame");
                let pic = dec.decode(&out.data).unwrap().expect("decoded frame");
                assert_eq!((pic.width, pic.height), (w, h));
                crate::color::bgra_to_i420(f.bgra, f.stride, w, h, &mut yuv).unwrap();
                let p = crate::color::psnr(&yuv.data, &pic.i420);
                eprintln!(
                    "{w}x{h} frame {done}: {} bytes, key {}, PSNR {p:.1} dB",
                    out.data.len(),
                    out.key
                );
                assert!(p > 30.0, "PSNR {p:.1} dB");
                if done == 0 {
                    assert!(out.key, "key frame when asked");
                }
                done += 1;
            }
            assert!(done > 0, "no frame captured");
        })
    }

    /// The GPU path (capture surface -> NV12) must produce the same picture as the CPU path.
    #[test]
    fn gpu_and_cpu_conversion_agree() {
        hardware_test(|| {
            if permission(PermissionKind::ScreenRecording) != PermissionState::Granted {
                eprintln!("skipped: no screen recording permission");
                return;
            }
            let d = displays().unwrap().remove(0);
            let opts = CaptureOptions {
                display: d.id,
                max_width: 1280,
                fps: 30,
                show_cursor: false,
            };
            let Ok(mut cap) = capture::SckCapturer::new(&opts) else {
                return;
            };
            let (w, h) = cap.size();
            let Some(mut enc) = encoder(w, h, 4_000_000) else {
                return;
            };
            let start = Instant::now();
            loop {
                assert!(start.elapsed() < Duration::from_secs(5), "no frame");
                let Captured::Frame(f) = cap.next(Duration::from_millis(500)).unwrap() else {
                    continue;
                };
                assert!(capture::surface_for(f.bgra).is_some());
                let read = |pb: &CVPixelBuffer| {
                    let mut out = Vec::new();
                    with_planes(pb, |y, ys, uv, uvs| {
                        for r in 0..h as usize {
                            out.extend_from_slice(&y[r * ys..r * ys + w as usize]);
                        }
                        for r in 0..h as usize / 2 {
                            out.extend_from_slice(&uv[r * uvs..r * uvs + w as usize]);
                        }
                        Ok(())
                    })
                    .unwrap();
                    out
                };
                enc.set_gpu_convert(true);
                let t = Instant::now();
                let gpu = read(&enc.core.as_ref().unwrap().input_buffer(&f, w, h).unwrap());
                let gpu_ms = t.elapsed().as_secs_f64() * 1000.0;
                enc.set_gpu_convert(false);
                let t = Instant::now();
                let cpu = read(&enc.core.as_ref().unwrap().input_buffer(&f, w, h).unwrap());
                let cpu_ms = t.elapsed().as_secs_f64() * 1000.0;
                let ny = (w * h) as usize;
                let y_max = gpu[..ny]
                    .iter()
                    .zip(&cpu[..ny])
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                let mean = gpu
                    .iter()
                    .zip(&cpu)
                    .map(|(a, b)| a.abs_diff(*b) as f64)
                    .sum::<f64>()
                    / gpu.len() as f64;
                eprintln!(
                    "{w}x{h}: gpu {gpu_ms:.2} ms, cpu {cpu_ms:.2} ms, luma max diff {y_max}, mean diff {mean:.3}"
                );
                // Luma may only differ by rounding; chroma differs a little at sharp edges (other downsampling filter).
                assert!(
                    y_max <= 2 && mean < 0.6,
                    "GPU and CPU conversion differ: luma max {y_max}, mean {mean}"
                );
                break;
            }
        })
    }

    /// Held by the tests that depend on whether VideoToolbox rests.
    static REST_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

    /// A call that does not come back in time fails the encoder without blocking the caller, and `open_encoder`
    /// takes OpenH264 while VideoToolbox rests.
    #[test]
    fn stalled_videotoolbox_fails_fast_and_rests() {
        let _rest = REST_LOCK.lock();
        struct Unrest;
        impl Drop for Unrest {
            fn drop(&mut self) {
                *STALLED_AT.lock() = None;
            }
        }
        let _unrest = Unrest;
        hardware_test(|| {
            let Some(mut enc) = encoder(640, 360, 2_000_000) else {
                return;
            };
            roundtrip(&mut enc, 640, 360, 3, &[]);
            enc.delay = CALL_LIMIT + Duration::from_secs(3);
            let src = screen_frame(640, 360, 9);
            let t = Instant::now();
            let err = enc
                .encode(&frame_ref(&src, 640, 360), false)
                .err()
                .expect("no answer in time");
            assert!(err.to_string().contains("EncodeFrame"), "{err}");
            assert!(t.elapsed() < enc.delay, "waited for the stalled call");
            assert!(enc.encode(&frame_ref(&src, 640, 360), false).is_err());
            enc.set_bitrate(1_000_000);
            let t = Instant::now();
            drop(enc);
            assert!(t.elapsed() < Duration::from_secs(1), "drop waited");
            assert!(resting());
            let fallback = open_encoder(&cfg(640, 360, 2_000_000)).unwrap();
            assert_eq!(fallback.name(), "openh264");
        })
    }

    #[test]
    fn open_encoder_prefers_hardware_and_falls_back() {
        let _rest = REST_LOCK.lock();
        let enc = open_encoder(&cfg(640, 360, 2_000_000)).unwrap();
        if std::env::var_os("CI").is_none() {
            assert_eq!(enc.name(), "videotoolbox");
        }
        let sw = open_encoder(&EncoderConfig {
            hardware: false,
            ..cfg(640, 360, 2_000_000)
        })
        .unwrap();
        assert_eq!(sw.name(), "openh264");
        let huge = open_encoder(&cfg(8192, 8192, 2_000_000));
        assert!(huge.is_err() || huge.unwrap().name() == "videotoolbox");
    }
}
