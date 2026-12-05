//! H.264 encoding: the Media Foundation hardware encoder MFT (NVENC / Quick Sync / AMF behind one API) when asked
//! for and working, OpenH264 otherwise. A hardware encoder has to pass a short self test before it is used, and a
//! runtime failure switches the session to OpenH264 with a key frame instead of ending it.

use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{E_NOTIMPL, RPC_E_CHANGED_MODE};
use ::windows::Win32::Media::MediaFoundation::*;
use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use ::windows::Win32::System::Variant::VARIANT;
use ::windows::core::{GUID, Interface};

use super::win_err;
use crate::*;

const START_CODE: [u8; 4] = [0, 0, 0, 1];

thread_local! {
    static COM_READY: Cell<bool> = const { Cell::new(false) };
}

/// COM (multithreaded apartment) on this thread and Media Foundation in this process.
fn ensure_mf() -> Result<()> {
    COM_READY.with(|ready| {
        if !ready.get() {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                return Err(MediaError::Other(anyhow::anyhow!("CoInitializeEx: {hr}")));
            }
            ready.set(true);
        }
        Ok(())
    })?;
    static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    STARTED
        .get_or_init(|| {
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.map_err(|e| e.to_string())
        })
        .clone()
        .map_err(|e| {
            tracing::debug!("MFStartup: {e}");
            MediaError::Unsupported("Media Foundation not available")
        })
}

pub fn open(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    if cfg.hardware && std::env::var_os("RC_NO_HW_ENCODER").is_none() {
        match MfEncoder::new(cfg, true) {
            Ok(enc) => {
                tracing::info!("H.264 encoder: {} (Media Foundation)", enc.friendly);
                return Ok(Box::new(WithFallback {
                    hw: Some(enc),
                    sw: None,
                    cfg: cfg.clone(),
                }));
            }
            Err(e) => tracing::info!("no usable hardware H.264 encoder, using OpenH264: {e}"),
        }
    }
    software(cfg)
}

fn software(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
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

/// Hardware encoder that hands over to OpenH264 when it fails or the picture size changes beyond what it accepts.
struct WithFallback {
    hw: Option<MfEncoder>,
    sw: Option<Box<dyn VideoEncoder>>,
    cfg: EncoderConfig,
}

impl VideoEncoder for WithFallback {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>> {
        if let Some(hw) = &mut self.hw
            && (frame.width, frame.height) != (hw.width, hw.height)
        {
            let mut cfg = self.cfg.clone();
            cfg.width = frame.width;
            cfg.height = frame.height;
            match MfEncoder::new(&cfg, true) {
                Ok(e) => *hw = e,
                Err(e) => {
                    tracing::warn!(
                        "hardware encoder rejected {}x{}: {e}",
                        frame.width,
                        frame.height
                    );
                    self.hw = None;
                }
            }
        }
        if let Some(hw) = &mut self.hw {
            match hw.encode(frame, force_key) {
                Ok(out) => return Ok(out),
                Err(e) => {
                    tracing::warn!("hardware encoder failed, switching to OpenH264: {e}");
                    self.hw = None;
                }
            }
        }
        let first = self.sw.is_none();
        if first {
            let mut cfg = self.cfg.clone();
            cfg.width = frame.width;
            cfg.height = frame.height;
            self.sw = Some(software(&cfg)?);
        }
        self.sw.as_mut().unwrap().encode(frame, force_key || first)
    }

    fn set_bitrate(&mut self, bps: u32) {
        self.cfg.bitrate_bps = bps;
        if let Some(hw) = &mut self.hw {
            hw.set_bitrate(bps);
        }
        if let Some(sw) = &mut self.sw {
            sw.set_bitrate(bps);
        }
    }

    fn name(&self) -> &'static str {
        match (&self.hw, &self.sw) {
            (Some(_), _) => "mediafoundation",
            (None, Some(sw)) => sw.name(),
            (None, None) => "none",
        }
    }
}

fn set_codec(codec: &ICodecAPI, api: &GUID, value: VARIANT) -> ::windows::core::Result<()> {
    unsafe { codec.SetValue(api, &value) }
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

/// One Media Foundation H.264 encoder MFT fed with NV12 system memory samples.
pub(super) struct MfEncoder {
    activate: IMFActivate,
    mft: IMFTransform,
    codec: Option<ICodecAPI>,
    events: Option<IMFMediaEventGenerator>,
    in_id: u32,
    out_id: u32,
    pub width: u32,
    pub height: u32,
    fps: u32,
    need_input: u32,
    have_output: u32,
    started: Instant,
    last_ts: i64,
    frames: u64,
    force_next_key: bool,
    pending: std::collections::VecDeque<(Vec<u8>, bool)>,
    /// Output of self-test frames still in the encoder: dropped until the first real key frame.
    discard: u8,
    sps_pps: Vec<u8>,
    pub friendly: String,
}

enum Pulled {
    Unit(Vec<u8>, bool),
    NeedInput,
    TypeChanged,
    Nothing,
}

// SAFETY: the MFT lives in the multithreaded apartment and is only used through `&mut self`.
unsafe impl Send for MfEncoder {}

impl Drop for MfEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
            let _ = self.activate.ShutdownObject();
        }
    }
}

fn activates(hardware: bool) -> Result<Vec<IMFActivate>> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let flags = if hardware {
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
    } else {
        MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
    };
    let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            Some(&input),
            Some(&output),
            &mut ptr,
            &mut count,
        )
        .map_err(|e| win_err("MFTEnumEx", e))?;
        let mut out = Vec::with_capacity(count as usize);
        if !ptr.is_null() {
            for i in 0..count as usize {
                if let Some(a) = std::ptr::read(ptr.add(i)) {
                    out.push(a);
                }
            }
            CoTaskMemFree(Some(ptr as *const _));
        }
        Ok(out)
    }
}

impl MfEncoder {
    /// The first hardware (or, with `hardware = false`, synchronous software) encoder that accepts the
    /// configuration and passes the self test.
    pub fn new(cfg: &EncoderConfig, hardware: bool) -> Result<Self> {
        ensure_mf()?;
        let list = activates(hardware)?;
        if list.is_empty() {
            return Err(MediaError::Unsupported("no Media Foundation H.264 encoder"));
        }
        let mut last = None;
        for a in list {
            let configured = Self::with_activate(a.clone(), cfg);
            if configured.is_err() {
                unsafe {
                    let _ = a.ShutdownObject();
                }
            }
            match configured.and_then(|mut e| e.self_test().map(|_| e)) {
                Ok(e) => return Ok(e),
                Err(e) => {
                    tracing::debug!("H.264 MFT rejected: {e}");
                    last = Some(e);
                }
            }
        }
        Err(last.unwrap())
    }

    fn with_activate(activate: IMFActivate, cfg: &EncoderConfig) -> Result<Self> {
        let e = |c: &'static str| move |e: ::windows::core::Error| win_err(c, e);
        let width = cfg.width & !1;
        let height = cfg.height & !1;
        if width < 16 || height < 16 {
            return Err(MediaError::Other(anyhow::anyhow!(
                "picture too small: {width}x{height}"
            )));
        }
        let fps = cfg.fps.clamp(1, 240);
        unsafe {
            let friendly = {
                let mut p = ::windows::core::PWSTR::null();
                let mut n = 0u32;
                if activate
                    .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut n)
                    .is_ok()
                {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const _));
                    s
                } else {
                    String::from("H.264 MFT")
                }
            };
            let mft: IMFTransform = activate.ActivateObject().map_err(e("ActivateObject"))?;
            let mut events = None;
            if let Ok(attrs) = mft.GetAttributes() {
                if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    attrs
                        .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                        .map_err(e("MF_TRANSFORM_ASYNC_UNLOCK"))?;
                    events = Some(
                        mft.cast::<IMFMediaEventGenerator>()
                            .map_err(e("IMFMediaEventGenerator"))?,
                    );
                }
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let (mut ins, mut outs) = ([0u32], [0u32]);
            let (in_id, out_id) = match mft.GetStreamIDs(&mut ins, &mut outs) {
                Ok(()) => (ins[0], outs[0]),
                Err(err) if err.code() == E_NOTIMPL => (0, 0),
                Err(err) => return Err(win_err("GetStreamIDs", err)),
            };

            let codec = mft.cast::<ICodecAPI>().ok();
            if let Some(c) = &codec {
                let _ = set_codec(c, &CODECAPI_AVLowLatencyMode, VARIANT::from(true));
                let _ = set_codec(
                    c,
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
                );
                let _ = set_codec(
                    c,
                    &CODECAPI_AVEncCommonMeanBitRate,
                    VARIANT::from(cfg.bitrate_bps.max(100_000)),
                );
                let _ = set_codec(
                    c,
                    &CODECAPI_AVEncMPVDefaultBPictureCount,
                    VARIANT::from(0u32),
                );
                let _ = set_codec(c, &CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 600));
                let _ = set_codec(c, &CODECAPI_AVEncCommonQualityVsSpeed, VARIANT::from(33u32));
            }

            let out = MFCreateMediaType().map_err(e("MFCreateMediaType"))?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(e("output type"))?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(e("output type"))?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, cfg.bitrate_bps.max(100_000))
                .map_err(e("output type"))?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))
                .map_err(e("output type"))?;
            out.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))
                .map_err(e("output type"))?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))
                .map_err(e("output type"))?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(e("output type"))?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)
                .map_err(e("output type"))?;
            let _ = out.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32);
            let _ = out.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            mft.SetOutputType(out_id, &out, 0)
                .map_err(e("SetOutputType"))?;

            let inp = MFCreateMediaType().map_err(e("MFCreateMediaType"))?;
            inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(e("input type"))?;
            inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(e("input type"))?;
            inp.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))
                .map_err(e("input type"))?;
            inp.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))
                .map_err(e("input type"))?;
            inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))
                .map_err(e("input type"))?;
            inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(e("input type"))?;
            let _ = inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, width);
            let _ = inp.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32);
            let _ = inp.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            mft.SetInputType(in_id, &inp, 0)
                .map_err(e("SetInputType"))?;

            let mut sps_pps = Vec::new();
            if let Ok(t) = mft.GetOutputCurrentType(out_id)
                && let Ok(n) = t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)
                && n > 0
            {
                let mut blob = vec![0u8; n as usize];
                if t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None)
                    .is_ok()
                {
                    for nal in h264::nal_units(&blob) {
                        if matches!(nal[0] & 0x1f, 7 | 8) {
                            h264::push_nal(&mut sps_pps, nal);
                        }
                    }
                }
            }

            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(e("begin streaming"))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(e("start of stream"))?;

            Ok(Self {
                activate,
                mft,
                codec,
                events,
                in_id,
                out_id,
                width,
                height,
                fps,
                need_input: 0,
                have_output: 0,
                started: Instant::now(),
                last_ts: -1,
                frames: 0,
                force_next_key: true,
                pending: std::collections::VecDeque::new(),
                discard: 0,
                sps_pps,
                friendly,
            })
        }
    }

    pub fn is_async(&self) -> bool {
        self.events.is_some()
    }

    /// Encodes two flat frames and expects an IDR with SPS/PPS. Catches drivers that accept the configuration but
    /// never deliver (or deliver garbage).
    fn self_test(&mut self) -> Result<()> {
        let (w, h) = (self.width, self.height);
        let buf = vec![128u8; w as usize * h as usize * 4];
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = Vec::new();
        for i in 0..8 {
            let f = FrameRef {
                width: w,
                height: h,
                stride: w as usize * 4,
                bgra: &buf,
                captured_at: Instant::now(),
            };
            if let Some(out) = self.encode_inner(&f, i == 0, Duration::from_millis(250))? {
                got.extend_from_slice(&out.data);
            }
            let types = h264::nal_types(&got);
            if types.contains(&5) && types.contains(&7) && types.contains(&8) {
                self.force_next_key = true;
                self.pending.clear();
                self.discard = 8;
                return Ok(());
            }
            if Instant::now() > deadline {
                break;
            }
        }
        Err(MediaError::Other(anyhow::anyhow!(
            "{}: no key frame in self test",
            self.friendly
        )))
    }

    fn pump(&mut self, wait_for_input: bool, deadline: Instant) -> Result<()> {
        let Some(generator) = &self.events else {
            return Ok(());
        };
        loop {
            match unsafe { generator.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => {
                    let ty = unsafe { ev.GetType() }.map_err(|e| win_err("event type", e))?;
                    if let Ok(status) = unsafe { ev.GetStatus() }
                        && status.is_err()
                    {
                        return Err(MediaError::Other(anyhow::anyhow!(
                            "encoder event {ty} failed: {status}"
                        )));
                    }
                    if ty == METransformNeedInput.0 as u32 {
                        self.need_input += 1;
                    } else if ty == METransformHaveOutput.0 as u32 {
                        self.have_output += 1;
                    }
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    let done = if wait_for_input {
                        self.need_input > 0
                    } else {
                        self.have_output > 0
                    };
                    if done || Instant::now() >= deadline {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_micros(250));
                }
                Err(e) => return Err(win_err("GetEvent", e)),
            }
        }
    }

    /// Pulls one output sample (one access unit).
    fn pull(&mut self) -> Result<Pulled> {
        unsafe {
            let info = self
                .mft
                .GetOutputStreamInfo(self.out_id)
                .map_err(|e| win_err("GetOutputStreamInfo", e))?;
            let provides = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                    as u32
                != 0;
            let sample = if provides {
                None
            } else {
                let s = MFCreateSample().map_err(|e| win_err("MFCreateSample", e))?;
                let size = info.cbSize.max(self.width * self.height * 3 / 2 + 4096);
                let b =
                    MFCreateMemoryBuffer(size).map_err(|e| win_err("MFCreateMemoryBuffer", e))?;
                s.AddBuffer(&b).map_err(|e| win_err("AddBuffer", e))?;
                Some(s)
            };
            let mut db = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: self.out_id,
                pSample: ManuallyDrop::new(sample),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut db, &mut status);
            let sample = ManuallyDrop::take(&mut db[0].pSample);
            drop(ManuallyDrop::take(&mut db[0].pEvents));
            match r {
                Ok(()) => {
                    let Some(sample) = sample else {
                        return Ok(Pulled::Nothing);
                    };
                    let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
                    let buf = sample
                        .ConvertToContiguousBuffer()
                        .map_err(|e| win_err("ConvertToContiguousBuffer", e))?;
                    let mut p = std::ptr::null_mut();
                    let mut len = 0u32;
                    buf.Lock(&mut p, None, Some(&mut len))
                        .map_err(|e| win_err("Lock", e))?;
                    let data = std::slice::from_raw_parts(p, len as usize).to_vec();
                    let _ = buf.Unlock();
                    Ok(Pulled::Unit(data, key))
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Pulled::NeedInput),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    let t = self
                        .mft
                        .GetOutputAvailableType(self.out_id, 0)
                        .map_err(|e| win_err("stream change", e))?;
                    self.mft
                        .SetOutputType(self.out_id, &t, 0)
                        .map_err(|e| win_err("stream change", e))?;
                    Ok(Pulled::TypeChanged)
                }
                Err(e) => Err(win_err("ProcessOutput", e)),
            }
        }
    }

    fn input_sample(&mut self, frame: &FrameRef<'_>) -> Result<IMFSample> {
        let (w, h) = (self.width, self.height);
        let y_len = w as usize * h as usize;
        let len = y_len + y_len / 2;
        unsafe {
            let buf =
                MFCreateMemoryBuffer(len as u32).map_err(|e| win_err("MFCreateMemoryBuffer", e))?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)
                .map_err(|e| win_err("Lock", e))?;
            let dst = std::slice::from_raw_parts_mut(p, len);
            let (y, uv) = dst.split_at_mut(y_len);
            let mut img = yuv::YuvBiPlanarImageMut {
                y_plane: yuv::BufferStoreMut::Borrowed(y),
                y_stride: w,
                uv_plane: yuv::BufferStoreMut::Borrowed(uv),
                uv_stride: w,
                width: w,
                height: h,
            };
            let conv = yuv::bgra_to_yuv_nv12(
                &mut img,
                frame.bgra,
                frame.stride as u32,
                yuv::YuvRange::Limited,
                yuv::YuvStandardMatrix::Bt601,
                yuv::YuvConversionMode::Balanced,
            );
            let _ = buf.Unlock();
            conv.map_err(|e| MediaError::Other(anyhow::anyhow!("BGRA -> NV12: {e}")))?;
            buf.SetCurrentLength(len as u32)
                .map_err(|e| win_err("SetCurrentLength", e))?;
            let sample = MFCreateSample().map_err(|e| win_err("MFCreateSample", e))?;
            sample
                .AddBuffer(&buf)
                .map_err(|e| win_err("AddBuffer", e))?;
            let ts = (frame
                .captured_at
                .saturating_duration_since(self.started)
                .as_nanos()
                / 100) as i64;
            let ts = ts.max(self.last_ts + 1);
            self.last_ts = ts;
            sample
                .SetSampleTime(ts)
                .map_err(|e| win_err("SetSampleTime", e))?;
            sample
                .SetSampleDuration(10_000_000 / self.fps as i64)
                .map_err(|e| win_err("SetSampleDuration", e))?;
            Ok(sample)
        }
    }

    fn encode_inner(
        &mut self,
        frame: &FrameRef<'_>,
        force_key: bool,
        wait: Duration,
    ) -> Result<Option<EncodedFrame>> {
        if (frame.width, frame.height) != (self.width, self.height) {
            return Err(MediaError::Other(anyhow::anyhow!(
                "frame is {}x{}, encoder {}x{}",
                frame.width,
                frame.height,
                self.width,
                self.height
            )));
        }
        let sample = self.input_sample(frame)?;
        if (force_key || self.force_next_key)
            && let Some(c) = &self.codec
        {
            let _ = set_codec(c, &CODECAPI_AVEncVideoForceKeyFrame, VARIANT::from(1u32));
        }
        self.force_next_key = false;
        if self.is_async() {
            let deadline = Instant::now() + wait.max(Duration::from_millis(100));
            self.pump(true, deadline)?;
            if self.need_input == 0 {
                return Err(MediaError::Other(anyhow::anyhow!(
                    "hardware encoder does not accept input"
                )));
            }
            unsafe { self.mft.ProcessInput(self.in_id, &sample, 0) }
                .map_err(|e| win_err("ProcessInput", e))?;
            self.need_input -= 1;
            let deadline = Instant::now() + wait;
            self.pump(false, deadline)?;
            while self.have_output > 0 {
                self.have_output -= 1;
                loop {
                    match self.pull()? {
                        Pulled::TypeChanged => continue,
                        Pulled::Unit(data, key) => self.pending.push_back((data, key)),
                        Pulled::NeedInput | Pulled::Nothing => {}
                    }
                    break;
                }
                self.pump(false, Instant::now())?;
            }
        } else {
            unsafe { self.mft.ProcessInput(self.in_id, &sample, 0) }
                .map_err(|e| win_err("ProcessInput", e))?;
            loop {
                match self.pull()? {
                    Pulled::Unit(data, key) => self.pending.push_back((data, key)),
                    Pulled::TypeChanged | Pulled::Nothing => {}
                    Pulled::NeedInput => break,
                }
            }
        }
        self.frames += 1;
        // One access unit per call; an encoder that lags hands out the rest on the next calls.
        while let Some((data, key)) = self.pending.pop_front() {
            if self.discard > 0 && !h264::nal_types(&data).contains(&5) {
                self.discard -= 1;
                continue;
            }
            self.discard = 0;
            return Ok(self.finish(&data, key));
        }
        Ok(None)
    }

    /// Drops access unit delimiters, keeps SPS/PPS and puts them in front of every IDR that lacks them.
    fn finish(&mut self, raw: &[u8], key_flag: bool) -> Option<EncodedFrame> {
        if raw.is_empty() {
            return None;
        }
        let types = h264::nal_types(raw);
        let idr = types.contains(&5);
        if let (Some(sps), Some(pps)) = (h264::find_nal(raw, 7), h264::find_nal(raw, 8)) {
            self.sps_pps.clear();
            h264::push_nal(&mut self.sps_pps, sps);
            h264::push_nal(&mut self.sps_pps, pps);
        }
        let mut data = Vec::with_capacity(raw.len() + self.sps_pps.len());
        if idr && !types.contains(&7) {
            data.extend_from_slice(&self.sps_pps);
        }
        for nal in h264::nal_units(raw) {
            if nal[0] & 0x1f != 9 {
                data.extend_from_slice(&START_CODE);
                data.extend_from_slice(nal);
            }
        }
        Some(EncodedFrame {
            data,
            key: idr || (key_flag && types.contains(&7)),
        })
    }
}

impl VideoEncoder for MfEncoder {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>> {
        ensure_mf()?;
        let wait = Duration::from_millis((2000 / self.fps as u64).clamp(20, 200));
        self.encode_inner(frame, force_key, wait)
    }

    fn set_bitrate(&mut self, bps: u32) {
        if let Some(c) = &self.codec {
            let _ = set_codec(
                c,
                &CODECAPI_AVEncCommonMeanBitRate,
                VARIANT::from(bps.max(100_000)),
            );
        }
    }

    fn name(&self) -> &'static str {
        "mediafoundation"
    }
}

#[cfg(all(test, feature = "openh264"))]
mod unit {
    use super::*;
    use crate::openh264_codec::tests::{frame_ref, screen_frame};

    /// A Media Foundation encoder in the fallback wrapper hands over to OpenH264 (with a key frame) when the picture
    /// size changes and no hardware encoder takes the new size.
    #[test]
    fn windows_encoder_hands_over_on_size_change() {
        let cfg = EncoderConfig {
            width: 640,
            height: 360,
            fps: 30,
            bitrate_bps: 2_000_000,
            hardware: true,
        };
        let mf = match MfEncoder::new(&cfg, false) {
            Ok(e) => e,
            Err(e) => {
                println!("SKIP: no Media Foundation software encoder: {e}");
                return;
            }
        };
        let mut enc = WithFallback {
            hw: Some(mf),
            sw: None,
            cfg: cfg.clone(),
        };
        for t in 0..3 {
            let px = screen_frame(640, 360, t);
            let out = enc
                .encode(&frame_ref(&px, 640, 360), false)
                .unwrap()
                .expect("output");
            assert_eq!(out.key, t == 0, "frame {t}");
        }
        assert_eq!(enc.name(), "mediafoundation");
        let px = screen_frame(800, 450, 3);
        let out = enc
            .encode(&frame_ref(&px, 800, 450), false)
            .unwrap()
            .expect("output after resize");
        assert!(out.key && h264::nal_types(&out.data).starts_with(&[7, 8]));
        println!("after resize: {}", enc.name());
        let sps = h264::parse_sps(h264::find_nal(&out.data, 7).unwrap()).unwrap();
        assert_eq!((sps.width, sps.height), (800, 450));
    }
}
