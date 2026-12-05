//! OpenH264 software encoder and decoder (built from source, same on every platform).
//!
//! Encoder: screen content real-time usage, bitrate rate control without frame skipping, constrained baseline (no
//! B-frames), IDR only at the start and on demand with SPS/PPS in front of every IDR, Annex B output, BT.601 limited
//! range signalled in the VUI, fixed slices encoded in parallel for large pictures.

use std::ffi::{c_int, c_void};
use std::ptr::{null_mut, slice_from_raw_parts};

use openh264::decoder::{Decoder, DecoderConfig};
use openh264::formats::YUVSource;
use openh264_sys2::*;

use crate::color::{self, I420};
use crate::*;

struct RawEncoder(*mut ISVCEncoder);

// SAFETY: the OpenH264 encoder has no thread affinity; we only use it through `&mut self`.
unsafe impl Send for RawEncoder {}

impl RawEncoder {
    fn new() -> Result<Self> {
        let mut ptr: *mut ISVCEncoder = null_mut();
        let rc = unsafe { source::APILoader::WelsCreateSVCEncoder(&mut ptr) };
        if rc != 0 || ptr.is_null() {
            return Err(MediaError::Other(anyhow::anyhow!(
                "WelsCreateSVCEncoder failed ({rc})"
            )));
        }
        Ok(Self(ptr))
    }

    fn vtbl(&self) -> &ISVCEncoderVtbl {
        unsafe { &**self.0 }
    }

    fn check(rc: c_int, what: &str) -> Result<()> {
        if rc != 0 {
            return Err(MediaError::Other(anyhow::anyhow!(
                "openh264 {what} failed ({rc})"
            )));
        }
        Ok(())
    }

    fn default_params(&self) -> Result<SEncParamExt> {
        let mut p = SEncParamExt::default();
        Self::check(
            unsafe { self.vtbl().GetDefaultParams.unwrap()(self.0, &mut p) },
            "GetDefaultParams",
        )?;
        Ok(p)
    }

    fn initialize(&self, p: &SEncParamExt) -> Result<()> {
        Self::check(
            unsafe { self.vtbl().InitializeExt.unwrap()(self.0, p) },
            "InitializeExt",
        )
    }

    fn set_option<T>(&self, option: ENCODER_OPTION, value: &mut T) -> Result<()> {
        let rc = unsafe {
            self.vtbl().SetOption.unwrap()(self.0, option, (value as *mut T).cast::<c_void>())
        };
        Self::check(rc, "SetOption")
    }

    fn force_idr(&self) {
        unsafe { self.vtbl().ForceIntraFrame.unwrap()(self.0, true) };
    }

    fn encode(&self, pic: &SSourcePicture, info: &mut SFrameBSInfo) -> Result<()> {
        Self::check(
            unsafe { self.vtbl().EncodeFrame.unwrap()(self.0, pic, info) },
            "EncodeFrame",
        )
    }
}

impl Drop for RawEncoder {
    fn drop(&mut self) {
        unsafe {
            self.vtbl().Uninitialize.unwrap()(self.0);
            source::APILoader::WelsDestroySVCEncoder(self.0);
        }
    }
}

struct BsInfo(Box<SFrameBSInfo>);

// SAFETY: the pointers inside only point into encoder-owned buffers and are read through `&mut OpenH264Encoder`.
unsafe impl Send for BsInfo {}

pub struct OpenH264Encoder {
    raw: RawEncoder,
    params: SEncParamExt,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    yuv: I420,
    info: BsInfo,
    frames: u64,
}

/// Threads (and slices) for a picture size: one per ~1 MP, at most 4 and at most the cores we have.
fn threads_for(width: u32, height: u32) -> u16 {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let by_size = ((width as usize * height as usize) / 900_000).max(1);
    by_size.min(cores).min(4) as u16
}

impl OpenH264Encoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self> {
        let raw = RawEncoder::new()?;
        let mut enc = Self {
            raw,
            params: SEncParamExt::default(),
            width: 0,
            height: 0,
            fps: cfg.fps.max(1),
            bitrate: cfg.bitrate_bps.max(64_000),
            yuv: I420::default(),
            info: BsInfo(Box::default()),
            frames: 0,
        };
        enc.configure(cfg.width & !1, cfg.height & !1, true)?;
        Ok(enc)
    }

    fn configure(&mut self, width: u32, height: u32, first: bool) -> Result<()> {
        if width < 16 || height < 16 {
            return Err(MediaError::Other(anyhow::anyhow!(
                "picture too small: {width}x{height}"
            )));
        }
        if width.max(height) > 3840 || width.min(height) > 2160 {
            return Err(MediaError::Unsupported("openh264 is limited to 3840x2160"));
        }
        let mut p = self.raw.default_params()?;
        let threads = threads_for(width, height);
        p.iUsageType = SCREEN_CONTENT_REAL_TIME;
        p.iPicWidth = width as c_int;
        p.iPicHeight = height as c_int;
        p.iTargetBitrate = self.bitrate as c_int;
        p.iMaxBitrate = UNSPECIFIED_BIT_RATE as c_int;
        p.iRCMode = RC_BITRATE_MODE;
        p.fMaxFrameRate = self.fps as f32;
        p.iTemporalLayerNum = 1;
        p.iSpatialLayerNum = 1;
        p.iComplexityMode = LOW_COMPLEXITY;
        p.uiIntraPeriod = 0;
        p.iNumRefFrame = 1;
        p.eSpsPpsIdStrategy = CONSTANT_ID;
        p.bPrefixNalAddingCtrl = false;
        p.bEnableSSEI = false;
        p.iEntropyCodingModeFlag = 0;
        p.bEnableFrameSkip = false;
        p.bEnableLongTermReference = false;
        p.iMultipleThreadIdc = threads;
        p.bUseLoadBalancing = false;
        p.iLoopFilterDisableIdc = 0;
        p.bEnableDenoise = false;
        p.bEnableBackgroundDetection = false;
        p.bEnableAdaptiveQuant = false;
        p.bEnableFrameCroppingFlag = true;
        p.bEnableSceneChangeDetect = true;
        let l = &mut p.sSpatialLayers[0];
        l.iVideoWidth = width as c_int;
        l.iVideoHeight = height as c_int;
        l.fFrameRate = self.fps as f32;
        l.iSpatialBitrate = self.bitrate as c_int;
        l.iMaxSpatialBitrate = UNSPECIFIED_BIT_RATE as c_int;
        l.uiProfileIdc = PRO_BASELINE;
        l.uiLevelIdc = 0;
        l.sSliceArgument.uiSliceMode = if threads > 1 {
            SM_FIXEDSLCNUM_SLICE
        } else {
            SM_SINGLE_SLICE
        };
        l.sSliceArgument.uiSliceNum = threads as _;
        l.bVideoSignalTypePresent = true;
        l.uiVideoFormat = 5;
        l.bFullRange = false;
        l.bColorDescriptionPresent = true;
        l.uiColorPrimaries = 1;
        l.uiTransferCharacteristics = 1;
        l.uiColorMatrix = 6;
        if first {
            let mut quiet: c_int = WELS_LOG_QUIET as c_int;
            self.raw
                .set_option(ENCODER_OPTION_TRACE_LEVEL, &mut quiet)?;
            self.raw.initialize(&p)?;
            let mut format: c_int = videoFormatI420 as c_int;
            self.raw
                .set_option(ENCODER_OPTION_DATAFORMAT, &mut format)?;
        } else {
            self.raw
                .set_option(ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, &mut p)?;
            self.raw.force_idr();
        }
        self.params = p;
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Encodes an I420 picture of the configured size.
    pub fn encode_i420(&mut self, yuv: &I420, force_key: bool) -> Result<Option<EncodedFrame>> {
        let (cw, _) = color::chroma_size(yuv.width, yuv.height);
        let (y, u, v) = yuv.planes();
        let pic = SSourcePicture {
            iColorFormat: videoFormatI420 as c_int,
            iStride: [yuv.width as c_int, cw as c_int, cw as c_int, 0],
            pData: [
                y.as_ptr().cast_mut(),
                u.as_ptr().cast_mut(),
                v.as_ptr().cast_mut(),
                null_mut(),
            ],
            iPicWidth: self.width as c_int,
            iPicHeight: self.height as c_int,
            uiTimeStamp: (self.frames * 1000 / self.fps as u64) as _,
            bPsnrY: false,
            bPsnrU: false,
            bPsnrV: false,
        };
        if force_key || self.frames == 0 {
            self.raw.force_idr();
        }
        self.frames += 1;
        self.raw.encode(&pic, &mut self.info.0)?;
        let info = &*self.info.0;
        if info.eFrameType == videoFrameTypeSkip || info.eFrameType == videoFrameTypeInvalid {
            return Ok(None);
        }
        let mut data = Vec::with_capacity(info.iFrameSizeInBytes.max(0) as usize);
        for layer in &info.sLayerInfo[..info.iLayerNum as usize] {
            let lens =
                unsafe { &*slice_from_raw_parts(layer.pNalLengthInByte, layer.iNalCount as usize) };
            let total: usize = lens.iter().map(|&l| l as usize).sum();
            data.extend_from_slice(unsafe { &*slice_from_raw_parts(layer.pBsBuf, total) });
        }
        Ok(Some(EncodedFrame {
            data,
            key: info.eFrameType == videoFrameTypeIDR,
        }))
    }
}

impl VideoEncoder for OpenH264Encoder {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>> {
        let (w, h) = (frame.width & !1, frame.height & !1);
        if (w, h) != (self.width, self.height) {
            self.configure(w, h, false)?;
        }
        let mut yuv = std::mem::take(&mut self.yuv);
        let res = color::bgra_to_i420(frame.bgra, frame.stride, w, h, &mut yuv)
            .and_then(|()| self.encode_i420(&yuv, force_key));
        self.yuv = yuv;
        res
    }

    fn set_bitrate(&mut self, bps: u32) {
        let bps = bps.max(64_000);
        if bps == self.bitrate {
            return;
        }
        self.bitrate = bps;
        let mut info = SBitrateInfo {
            iLayer: SPATIAL_LAYER_ALL,
            iBitrate: bps as c_int,
        };
        if let Err(e) = self.raw.set_option(ENCODER_OPTION_BITRATE, &mut info) {
            tracing::warn!("openh264 set bitrate: {e}");
        }
        self.params.iTargetBitrate = bps as c_int;
        self.params.sSpatialLayers[0].iSpatialBitrate = bps as c_int;
    }

    fn name(&self) -> &'static str {
        "openh264"
    }
}

pub struct OpenH264Decoder {
    dec: Decoder,
}

impl OpenH264Decoder {
    pub fn new() -> Result<Self> {
        let dec =
            Decoder::with_api_config(openh264::OpenH264API::from_source(), DecoderConfig::new())
                .map_err(|e| MediaError::Other(anyhow::anyhow!("openh264 decoder: {e}")))?;
        Ok(Self { dec })
    }
}

impl VideoDecoder for OpenH264Decoder {
    fn decode(&mut self, annex_b: &[u8]) -> Result<Option<DecodedFrame>> {
        let Some(yuv) = self
            .dec
            .decode(annex_b)
            .map_err(|e| MediaError::Other(anyhow::anyhow!("openh264 decode: {e}")))?
        else {
            return Ok(None);
        };
        let (w, h) = yuv.dimensions();
        let (ys, us, vs) = yuv.strides();
        let planes = color::I420Planes {
            y: yuv.y(),
            u: yuv.u(),
            v: yuv.v(),
            y_stride: ys,
            u_stride: us,
            v_stride: vs,
        };
        let mut i420 = Vec::new();
        color::pack_i420(&planes, w as u32, h as u32, &mut i420);
        Ok(Some(DecodedFrame {
            width: w as u32,
            height: h as u32,
            i420,
        }))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Instant;

    use super::*;
    use crate::h264::nal_types;

    /// Screen-like test picture: gradient, a moving block and some "text" stripes.
    pub fn screen_frame(w: u32, h: u32, t: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let (bx, by) = ((t * 7) % (w - 64), (t * 3) % (h - 48));
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let in_block = x >= bx && x < bx + 64 && y >= by && y < by + 48;
                let text = (y / 4) % 3 == 0 && (x / 3 + y / 12) % 5 != 0 && x > w / 2;
                let (r, g, b) = if in_block {
                    (230, 60, 40)
                } else if text {
                    (20, 20, 20)
                } else {
                    ((x * 200 / w + 30) as u8, (y * 200 / h + 30) as u8, 180)
                };
                buf[i..i + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        buf
    }

    /// Busy content (noise blocks that change every frame) that needs a lot of bits.
    pub fn noisy_frame(w: u32, h: u32, t: u32) -> Vec<u8> {
        let mut buf = screen_frame(w, h, t);
        let mut s = 0x9E37_79B9u32 ^ t.wrapping_mul(0x85EB_CA6B);
        for y in h / 4..h * 3 / 4 {
            let row = &mut buf[(y * w * 4) as usize..((y + 1) * w * 4) as usize];
            for p in row[(w / 4 * 4) as usize..(w * 3 / 4 * 4) as usize]
                .as_chunks_mut::<8>()
                .0
            {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                let v = (s & 0x1f) as u8;
                p[0] = p[0].wrapping_add(v);
                p[5] = p[5].wrapping_sub(v);
            }
        }
        buf
    }

    pub fn frame_ref(buf: &[u8], w: u32, h: u32) -> FrameRef<'_> {
        FrameRef {
            width: w,
            height: h,
            stride: w as usize * 4,
            bgra: buf,
            captured_at: Instant::now(),
        }
    }

    /// Encodes `n` frames, decodes them and checks keyframes, SPS/PPS placement and PSNR. Returns frame sizes.
    pub fn roundtrip(
        enc: &mut dyn VideoEncoder,
        w: u32,
        h: u32,
        n: u32,
        force_at: &[u32],
    ) -> Vec<(bool, usize)> {
        let mut dec = OpenH264Decoder::new().unwrap();
        let mut sizes = Vec::new();
        let mut yuv = I420::default();
        for t in 0..n {
            let src = screen_frame(w, h, t);
            let force = force_at.contains(&t);
            let Some(out) = enc.encode(&frame_ref(&src, w, h), force).unwrap() else {
                continue;
            };
            let types = nal_types(&out.data);
            assert!(
                out.data.starts_with(&[0, 0, 0, 1]) || out.data.starts_with(&[0, 0, 1]),
                "annex b"
            );
            if t == 0 || force {
                assert!(out.key, "frame {t} must be a key frame");
            }
            assert_eq!(
                out.key,
                types.contains(&5),
                "frame {t}: key flag vs NAL types {types:?}"
            );
            if out.key {
                let sps = types.iter().position(|&n| n == 7).expect("SPS before IDR");
                let pps = types.iter().position(|&n| n == 8).expect("PPS before IDR");
                let idr = types.iter().position(|&n| n == 5).unwrap();
                assert!(sps < idr && pps < idr, "{types:?}");
            }
            sizes.push((out.key, out.data.len()));
            let d = dec.decode(&out.data).unwrap().expect("decoded picture");
            assert_eq!((d.width, d.height), (w, h));
            color::bgra_to_i420(&src, w as usize * 4, w, h, &mut yuv).unwrap();
            let p = color::psnr(&yuv.data[..(w * h) as usize], &d.i420[..(w * h) as usize]);
            assert!(p > 35.0, "{} frame {t}: Y PSNR {p:.1} dB", enc.name());
        }
        sizes
    }

    /// Encodes saturated color bars and checks the decoded colors (BT.601 limited range on both ends).
    pub fn check_colors(enc: &mut dyn VideoEncoder) {
        let (w, h) = (320, 192);
        let bars: [[u8; 3]; 8] = [
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 255, 0],
            [0, 255, 255],
            [255, 0, 255],
            [40, 40, 40],
        ];
        let mut src = vec![0u8; (w * h * 4) as usize];
        for (i, px) in src.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [r, g, b] = bars[(i as u32 % w) as usize * bars.len() / w as usize];
            *px = [b, g, r, 255];
        }
        let mut dec = OpenH264Decoder::new().unwrap();
        let mut decoded = None;
        for _ in 0..3 {
            if let Some(f) = enc.encode(&frame_ref(&src, w, h), true).unwrap() {
                decoded = dec.decode(&f.data).unwrap();
            }
        }
        let d = decoded.expect("decoded picture");
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        color::i420_to_rgba(&d.i420, w, h, &mut rgba).unwrap();
        let bar_w = w as usize / bars.len();
        for (n, want) in bars.iter().enumerate() {
            let (x, y) = (n * bar_w + bar_w / 2, h as usize / 2);
            let got = &rgba[(y * w as usize + x) * 4..][..3];
            let err = got
                .iter()
                .zip(want)
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap();
            assert!(
                err <= 8,
                "{}: bar {n} {want:?} decoded as {got:?}",
                enc.name()
            );
        }
    }

    fn cfg(w: u32, h: u32, bitrate: u32) -> EncoderConfig {
        EncoderConfig {
            width: w,
            height: h,
            fps: 30,
            bitrate_bps: bitrate,
            hardware: false,
        }
    }

    #[test]
    fn encode_decode_psnr_and_keyframes() {
        let (w, h) = (640, 360);
        let mut enc = OpenH264Encoder::new(&cfg(w, h, 4_000_000)).unwrap();
        let sizes = roundtrip(&mut enc, w, h, 30, &[12, 13]);
        assert_eq!(sizes.len(), 30, "no frame may be skipped");
        let keys: Vec<usize> = sizes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.0)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(keys, vec![0, 12, 13]);
    }

    #[test]
    fn multi_slice_large_picture() {
        let (w, h) = (1920, 1080);
        assert!(threads_for(w, h) >= 1);
        let mut enc = OpenH264Encoder::new(&cfg(w, h, 8_000_000)).unwrap();
        let sizes = roundtrip(&mut enc, w, h, 6, &[4]);
        assert!(sizes[0].0 && sizes[4].0 && !sizes[1].0);
    }

    #[test]
    fn bitrate_change_takes_effect() {
        let (w, h) = (640, 360);
        let mut enc = OpenH264Encoder::new(&cfg(w, h, 6_000_000)).unwrap();
        let total = |enc: &mut OpenH264Encoder, from: u32| -> usize {
            (from..from + 30)
                .map(|t| {
                    let src = noisy_frame(w, h, t);
                    enc.encode(&frame_ref(&src, w, h), false)
                        .unwrap()
                        .map_or(0, |f| f.data.len())
                })
                .sum()
        };
        total(&mut enc, 0);
        let high = total(&mut enc, 30);
        enc.set_bitrate(300_000);
        total(&mut enc, 60);
        let low = total(&mut enc, 90);
        eprintln!("openh264 bytes per second: 6 Mbps {high}, 300 kbps {low}");
        assert!(
            low * 10 < high * 6,
            "bitrate change had no effect: {high} -> {low}"
        );
        enc.set_bitrate(6_000_000);
        total(&mut enc, 120);
        let back = total(&mut enc, 150);
        assert!(
            back * 10 > low * 13,
            "bitrate raise had no effect: {low} -> {back}"
        );
    }

    #[test]
    fn resolution_change_and_odd_size() {
        let mut enc = OpenH264Encoder::new(&cfg(320, 240, 2_000_000)).unwrap();
        roundtrip(&mut enc, 320, 240, 3, &[]);
        let src = screen_frame(401, 301, 0);
        let f = FrameRef {
            width: 401,
            height: 301,
            stride: 401 * 4,
            bgra: &src,
            captured_at: Instant::now(),
        };
        let out = enc.encode(&f, false).unwrap().unwrap();
        assert!(out.key, "size change starts with a key frame");
        let mut dec = OpenH264Decoder::new().unwrap();
        let d = dec.decode(&out.data).unwrap().unwrap();
        assert_eq!((d.width, d.height), (400, 300));
        assert_eq!(d.i420.len(), color::i420_len(400, 300));
    }

    #[test]
    fn decoder_ignores_garbage_and_waits_for_key() {
        let mut dec = OpenH264Decoder::new().unwrap();
        assert!(
            dec.decode(&[0, 0, 0, 1, 0x41, 1, 2, 3])
                .map(|f| f.is_none())
                .unwrap_or(true)
        );
        let (w, h) = (320, 240);
        let mut enc = OpenH264Encoder::new(&cfg(w, h, 2_000_000)).unwrap();
        let src = screen_frame(w, h, 0);
        let key = enc.encode(&frame_ref(&src, w, h), false).unwrap().unwrap();
        assert!(dec.decode(&key.data).unwrap().is_some());
    }

    #[test]
    fn colors_survive_encoding() {
        let mut enc = OpenH264Encoder::new(&cfg(320, 192, 4_000_000)).unwrap();
        check_colors(&mut enc);
    }

    #[test]
    fn vui_signals_bt601_limited() {
        let mut enc = OpenH264Encoder::new(&cfg(320, 240, 1_000_000)).unwrap();
        let src = screen_frame(320, 240, 0);
        let key = enc
            .encode(&frame_ref(&src, 320, 240), true)
            .unwrap()
            .unwrap();
        let sps = crate::h264::parse_sps(crate::h264::find_nal(&key.data, 7).unwrap()).unwrap();
        assert_eq!((sps.width, sps.height, sps.profile_idc), (320, 240, 66));
        let color = crate::h264::ColorInfo {
            full_range: false,
            primaries: 1,
            transfer: 1,
            matrix: 6,
        };
        assert_eq!(sps.color, Some(color));
    }
}
