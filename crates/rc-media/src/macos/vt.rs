//! Hardware H.264 encoder with VideoToolbox.
//!
//! Low-latency rate control (`EnableLowLatencyRateControl`), real time, no frame reordering, Constrained High
//! profile (High / Main as fallbacks) at an automatic level, key frames only on demand, live bitrate changes. Output
//! is converted from AVCC to Annex B with SPS/PPS in front of every key frame. BT.601 limited range, like OpenH264.

use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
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
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferPool, CVPixelBufferUnlockBaseAddress,
    kCVImageBufferColorPrimaries_ITU_R_709_2, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_32BGRA,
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
            self.session.complete_frames(kCMTimeInvalid);
            self.session.invalidate();
        }
    }
}

pub struct VtEncoder {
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
    zero_copy: bool,
}

// SAFETY: VTCompressionSession and CVPixelBufferPool are thread-safe CF objects; access goes through `&mut self`.
unsafe impl Send for VtEncoder {}

impl VtEncoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self> {
        let mut enc = Self {
            shared: Arc::default(),
            session: None,
            width: cfg.width & !1,
            height: cfg.height & !1,
            fps: cfg.fps.clamp(1, 240),
            bitrate: cfg.bitrate_bps.max(100_000),
            start: Instant::now(),
            last_pts: -1,
            pending: 0,
            zero_copy: true,
        };
        enc.session = Some(enc.create_session()?);
        Ok(enc)
    }

    /// The H.264 profile the session runs with ("ConstrainedHigh", "High" or "Main").
    pub fn profile(&self) -> &'static str {
        self.session.as_ref().map_or("", |s| s.profile)
    }

    /// Whether frames from the ScreenCaptureKit capturer are encoded straight from their IOSurface (default on).
    pub fn set_zero_copy(&mut self, on: bool) {
        self.zero_copy = on;
    }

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
            number(kCVPixelFormatType_32BGRA as i64),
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
                &number(self.fps as i64),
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
                kVTH264EntropyMode_CABAC,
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
        Ok(s)
    }

    /// Copies a BGRA frame into a pixel buffer from the session's pool.
    fn copy_to_pool(
        &self,
        frame: &FrameRef<'_>,
        w: u32,
        h: u32,
    ) -> Result<CFRetained<CVPixelBuffer>> {
        let pool = self
            .session
            .as_ref()
            .and_then(|s| s.pool.as_ref())
            .ok_or_else(|| os_err("pixel buffer pool", 0))?;
        let mut raw: *mut CVPixelBuffer = null_mut();
        let status =
            unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut raw)) };
        let pb = NonNull::new(raw)
            .filter(|_| status == 0)
            .ok_or_else(|| os_err("pixel buffer", status))?;
        let pb = unsafe { CFRetained::from_raw(pb) };
        if unsafe { CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags::empty()) } != 0 {
            return Err(os_err("lock pixel buffer", 0));
        }
        let dst = CVPixelBufferGetBaseAddress(&pb) as *mut u8;
        let dst_stride = CVPixelBufferGetBytesPerRow(&pb);
        let rows = (h as usize).min(CVPixelBufferGetHeight(&pb));
        let row_bytes = (w as usize * 4)
            .min(dst_stride)
            .min(CVPixelBufferGetWidth(&pb) * 4);
        if dst_stride == frame.stride
            && row_bytes == w as usize * 4
            && frame.bgra.len() >= frame.stride * rows
        {
            unsafe { std::ptr::copy_nonoverlapping(frame.bgra.as_ptr(), dst, frame.stride * rows) };
        } else {
            for y in 0..rows {
                let src = &frame.bgra[y * frame.stride..y * frame.stride + row_bytes];
                unsafe {
                    std::ptr::copy_nonoverlapping(src.as_ptr(), dst.add(y * dst_stride), row_bytes)
                };
            }
        }
        unsafe { CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags::empty()) };
        Ok(pb)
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
        if (w, h) != (self.width, self.height) || self.session.is_none() {
            self.session = None;
            self.shared.out.lock().clear();
            self.pending = 0;
            (self.width, self.height) = (w, h);
            self.session = Some(self.create_session()?);
            force_key = true;
        }
        let surface = if self.zero_copy {
            capture::surface_for(frame.bgra)
        } else {
            None
        };
        let pb = match surface {
            Some(pb)
                if CVPixelBufferGetWidth(&pb) == w as usize
                    && CVPixelBufferGetHeight(&pb) == h as usize =>
            {
                pb
            }
            _ => self.copy_to_pool(frame, w, h)?,
        };
        let pts = self.next_pts(frame);
        let props = force_key.then(|| {
            CFDictionary::<CFString, CFBoolean>::from_slices(
                &[unsafe { kVTEncodeFrameOptionKey_ForceKeyFrame }],
                &[CFBoolean::new(true)],
            )
        });
        let session = &self.session.as_ref().unwrap().session;
        let mut flags = VTEncodeInfoFlags::empty();
        let status = unsafe {
            session.encode_frame(
                &pb,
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

    fn set_bitrate(&mut self, bps: u32) {
        let bps = bps.max(100_000);
        if bps == self.bitrate {
            return;
        }
        self.bitrate = bps;
        if let Some(s) = &self.session
            && let Err(e) = s.set_bitrate(bps)
        {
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

    #[test]
    fn roundtrip_through_openh264_decoder() {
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
    }

    #[test]
    fn colors_survive_encoding() {
        let Some(mut enc) = encoder(320, 192, 4_000_000) else {
            return;
        };
        check_colors(&mut enc);
    }

    #[test]
    fn sps_signals_profile_color_and_no_reordering() {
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
        assert_eq!((sps.width, sps.height), (640, 360));
        let color = sps.color.expect("VUI colour description");
        assert_eq!(
            (color.full_range, color.matrix),
            (false, 6),
            "BT.601 limited range"
        );
        assert_ne!(sps.max_reorder, Some(1));
    }

    #[test]
    fn bitrate_change_takes_effect() {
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
                        captured_at: enc.start + Duration::from_millis(t as u64 * 33),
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
    }

    #[test]
    fn size_change_recreates_session() {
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
    }

    #[test]
    fn open_encoder_prefers_hardware_and_falls_back() {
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
