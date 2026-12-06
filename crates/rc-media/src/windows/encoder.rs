//! H.264 encoding: the Media Foundation hardware encoder MFT (NVENC / Quick Sync / AMF behind one API) when asked
//! for and working, OpenH264 otherwise. A hardware encoder has to pass a short self test before it is used. Any
//! failure while encoding (an error, an error event, no output any more, key frame requests ignored) switches the
//! session to OpenH264 with a key frame instead of ending it, and new encoders skip the hardware for a while.
//!
//! No CI runner has a GPU: the asynchronous path runs in CI against an emulated hardware MFT (`fake_mft`). Verified
//! only by review, against the Media Foundation documentation and the MFT encoders of Chromium and FFmpeg:
//! * hardware MFTs are asynchronous: unlocked with `MF_TRANSFORM_ASYNC_UNLOCK`, one `ProcessInput` per
//!   `METransformNeedInput`, one `ProcessOutput` per `METransformHaveOutput`, a new `METransformHaveOutput` after
//!   `MF_E_TRANSFORM_STREAM_CHANGE`, outputs may lag inputs or be dropped, an event with a failure status or
//!   `MEError` ends the encoder;
//! * the NVIDIA, Intel and AMD encoder MFTs accept NV12 samples in system memory at any even size without a D3D
//!   device manager (Chromium falls back to that when `MFT_MESSAGE_SET_D3D_MANAGER` fails, FFmpeg's `h264_mf`
//!   always works that way), so frames never have to be GPU textures here;
//! * `CODECAPI_AVLowLatencyMode`, `CODECAPI_AVEncVideoForceKeyFrame` and the baseline profile are honoured; where a
//!   driver doesn't, the self test (profile, size, a requested IDR) or the watchdog in `encode` catches it.
//!
//! Not covered: a driver call (`ProcessInput`, `ProcessOutput`, `ICodecAPI::SetValue`) that never returns blocks the
//! encoding thread.

use std::cell::Cell;
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{E_NOTIMPL, RPC_E_CHANGED_MODE};
use ::windows::Win32::Media::MediaFoundation::*;
use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use ::windows::Win32::System::Variant::VARIANT;
use ::windows::core::{GUID, Interface};

use super::win_err;
use crate::*;

const START_CODE: [u8; 4] = [0, 0, 0, 1];
/// After a hardware encoder failed, new encoders use OpenH264 for this long instead of finding out again.
const HW_REST: Duration = Duration::from_secs(600);
/// An encoder that returned nothing for this many frames in a row, over at least `STALL_TIME`, has stalled (more
/// frames than any low latency encoder holds back).
const STALL_FRAMES: u32 = 8;
const STALL_TIME: Duration = Duration::from_secs(1);
/// Frames by which an IDR must have come out after it was asked for.
const KEY_LATE_FRAMES: u32 = 8;
const SELF_TEST_TIME: Duration = Duration::from_secs(2);

thread_local! {
    static COM_READY: Cell<bool> = const { Cell::new(false) };
}

static HW_FAILED_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn hardware_failed() {
    *HW_FAILED_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

fn hardware_resting() -> bool {
    HW_FAILED_AT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|t| t.elapsed() < HW_REST)
}

/// COM (multithreaded apartment) on this thread and Media Foundation in this process.
pub(super) fn ensure_mf() -> Result<()> {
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

/// Opens a hardware encoder for a configuration (tests put an emulated one here).
pub(super) type Opener = Box<dyn Fn(&EncoderConfig) -> Result<MfEncoder> + Send>;

pub fn open(cfg: &EncoderConfig) -> Result<Box<dyn VideoEncoder>> {
    if !cfg.hardware || std::env::var_os("RC_NO_HW_ENCODER").is_some() {
        return software(cfg);
    }
    if hardware_resting() {
        tracing::info!("the hardware H.264 encoder failed recently, using OpenH264");
        return software(cfg);
    }
    open_with(cfg, Box::new(|c| MfEncoder::new(c, true)))
}

fn open_with(cfg: &EncoderConfig, opener: Opener) -> Result<Box<dyn VideoEncoder>> {
    match opener(cfg) {
        Ok(enc) => {
            tracing::info!("H.264 encoder: {} (Media Foundation)", enc.friendly);
            Ok(Box::new(WithFallback {
                hw: Some(enc),
                sw: None,
                cfg: cfg.clone(),
                opener,
            }))
        }
        Err(e) => {
            tracing::info!("no usable hardware H.264 encoder, using OpenH264: {e}");
            software(cfg)
        }
    }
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
    opener: Opener,
}

/// Shuts an MFT down on its own thread: a driver that hangs there must not take the session with it.
fn retire(hw: MfEncoder) {
    let _ = std::thread::Builder::new()
        .name("rc-encoder-drop".into())
        .spawn(move || {
            let _ = ensure_mf();
            drop(hw);
        });
}

impl VideoEncoder for WithFallback {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>> {
        if self
            .hw
            .as_ref()
            .is_some_and(|hw| (frame.width, frame.height) != (hw.width, hw.height))
        {
            retire(self.hw.take().unwrap());
            let mut cfg = self.cfg.clone();
            cfg.width = frame.width;
            cfg.height = frame.height;
            match (self.opener)(&cfg) {
                Ok(e) => self.hw = Some(e),
                Err(e) => tracing::warn!(
                    "hardware encoder rejected {}x{}: {e}",
                    frame.width,
                    frame.height
                ),
            }
        }
        if let Some(hw) = &mut self.hw {
            match hw.encode(frame, force_key) {
                Ok(out) => return Ok(out),
                Err(e) => {
                    tracing::warn!("hardware encoder failed, switching to OpenH264: {e}");
                    hardware_failed();
                    retire(self.hw.take().unwrap());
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

/// Checks the SPS of the first IDR: the configured size, and a stream a baseline decoder (the viewer's OpenH264
/// fallback) can decode.
pub(super) fn check_sps(annex_b: &[u8], width: u32, height: u32) -> Result<()> {
    let bad = |what: String| Err(MediaError::Other(anyhow::anyhow!("encoder output: {what}")));
    let Some(sps) = h264::find_nal(annex_b, 7).and_then(h264::parse_sps) else {
        return bad("no readable SPS".into());
    };
    if (sps.width, sps.height) != (width, height) {
        return bad(format!(
            "{}x{} instead of {width}x{height}",
            sps.width, sps.height
        ));
    }
    // constraint_set0_flag: the stream keeps to the baseline profile whatever profile it names.
    if sps.profile_idc != 66 && sps.constraints & 0x80 == 0 {
        return bad(format!("profile {} is not baseline", sps.profile_idc));
    }
    Ok(())
}

/// What one `ProcessOutput` call brought.
pub(super) enum Output {
    Sample(IMFSample),
    NeedInput,
    /// The output type changed and was set again.
    TypeChanged,
    Nothing,
}

/// One `ProcessOutput` call, with a sample of at least `min_size` bytes when the MFT doesn't provide its own.
pub(super) fn process_output(mft: &IMFTransform, out_id: u32, min_size: u32) -> Result<Output> {
    unsafe {
        let info = mft
            .GetOutputStreamInfo(out_id)
            .map_err(|e| win_err("GetOutputStreamInfo", e))?;
        let provides = info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                as u32
            != 0;
        let sample = if provides {
            None
        } else {
            let s = MFCreateSample().map_err(|e| win_err("MFCreateSample", e))?;
            let b = MFCreateMemoryBuffer(info.cbSize.max(min_size))
                .map_err(|e| win_err("MFCreateMemoryBuffer", e))?;
            s.AddBuffer(&b).map_err(|e| win_err("AddBuffer", e))?;
            Some(s)
        };
        let mut db = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: out_id,
            pSample: ManuallyDrop::new(sample),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        }];
        let mut status = 0u32;
        let r = mft.ProcessOutput(0, &mut db, &mut status);
        let sample = ManuallyDrop::take(&mut db[0].pSample);
        drop(ManuallyDrop::take(&mut db[0].pEvents));
        match r {
            Ok(()) => Ok(sample.map_or(Output::Nothing, Output::Sample)),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Output::NeedInput),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let t = mft
                    .GetOutputAvailableType(out_id, 0)
                    .map_err(|e| win_err("stream change", e))?;
                mft.SetOutputType(out_id, &t, 0)
                    .map_err(|e| win_err("stream change", e))?;
                Ok(Output::TypeChanged)
            }
            Err(e) => Err(win_err("ProcessOutput", e)),
        }
    }
}

/// SPS and PPS from `MF_MT_MPEG_SEQUENCE_HEADER` of the current output type (empty if the MFT doesn't say).
fn sequence_header(mft: &IMFTransform, out_id: u32) -> Vec<u8> {
    let mut sps_pps = Vec::new();
    unsafe {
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
    }
    sps_pps
}

/// An access unit and the time stamp of its input frame (if the MFT keeps it).
struct Unit {
    data: Vec<u8>,
    key: bool,
    ts: Option<i64>,
}

/// One Media Foundation H.264 encoder MFT fed with NV12 system memory samples.
pub(super) struct MfEncoder {
    activate: Option<IMFActivate>,
    mft: IMFTransform,
    codec: ICodecAPI,
    events: Option<IMFMediaEventGenerator>,
    in_id: u32,
    out_id: u32,
    in_align: u32,
    pub width: u32,
    pub height: u32,
    fps: u32,
    need_input: u32,
    started: Instant,
    last_ts: i64,
    force_next_key: bool,
    pending: VecDeque<Unit>,
    /// Set after the self test: output is dropped until the IDR of a real frame (time stamp from here on).
    first_real_ts: Option<i64>,
    /// Frames in a row without output, and since when.
    silent: Option<(u32, Instant)>,
    /// Frames since a key frame was asked for and none came out.
    key_late: Option<u32>,
    sps_pps: Vec<u8>,
    pub friendly: String,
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
            if let Some(a) = &self.activate {
                let _ = a.ShutdownObject();
            }
        }
    }
}

pub(super) fn activates(hardware: bool) -> Result<Vec<IMFActivate>> {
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

pub(super) fn friendly_name(activate: &IMFActivate) -> String {
    unsafe {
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
    }
}

impl MfEncoder {
    /// The first hardware (or, with `hardware = false`, synchronous software) encoder that accepts the
    /// configuration and passes the self test. Hardware that only fails the self test rests like after a failure.
    pub fn new(cfg: &EncoderConfig, hardware: bool) -> Result<Self> {
        ensure_mf()?;
        let list = activates(hardware)?;
        if list.is_empty() {
            return Err(MediaError::Unsupported("no Media Foundation H.264 encoder"));
        }
        let mut last = None;
        let mut self_test_failed = false;
        for a in list {
            let friendly = friendly_name(&a);
            let mft = match unsafe { a.ActivateObject::<IMFTransform>() } {
                Ok(m) => m,
                Err(e) => {
                    unsafe {
                        let _ = a.ShutdownObject();
                    }
                    last = Some(win_err("ActivateObject", e));
                    continue;
                }
            };
            let mut e = match Self::configured(mft, Some(a), friendly, cfg) {
                Ok(e) => e,
                Err(e) => {
                    tracing::debug!("H.264 MFT rejected the configuration: {e}");
                    last = Some(e);
                    continue;
                }
            };
            match e.self_test() {
                Ok(()) => return Ok(e),
                Err(e) => {
                    tracing::debug!("H.264 MFT failed the self test: {e}");
                    self_test_failed = true;
                    last = Some(e);
                }
            }
        }
        if hardware && self_test_failed {
            hardware_failed();
        }
        Err(last.unwrap())
    }

    /// Configures `mft` and runs the self test. `activate` (if any) is shut down with the encoder.
    #[cfg(test)]
    pub(super) fn start(
        mft: IMFTransform,
        activate: Option<IMFActivate>,
        friendly: String,
        cfg: &EncoderConfig,
    ) -> Result<Self> {
        let mut e = Self::configured(mft, activate, friendly, cfg)?;
        e.self_test()?;
        Ok(e)
    }

    fn configured(
        mft: IMFTransform,
        activate: Option<IMFActivate>,
        friendly: String,
        cfg: &EncoderConfig,
    ) -> Result<Self> {
        ensure_mf()?;
        Self::configure(mft.clone(), activate.clone(), friendly, cfg).inspect_err(|_| unsafe {
            if let Ok(s) = mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
            if let Some(a) = &activate {
                let _ = a.ShutdownObject();
            }
        })
    }

    fn configure(
        mft: IMFTransform,
        activate: Option<IMFActivate>,
        friendly: String,
        cfg: &EncoderConfig,
    ) -> Result<Self> {
        let e = |c: &'static str| move |e: ::windows::core::Error| win_err(c, e);
        let (width, height) = (cfg.width, cfg.height);
        if width < 16 || height < 16 || width % 2 != 0 || height % 2 != 0 {
            return Err(MediaError::Other(anyhow::anyhow!(
                "{width}x{height} is not an even size of at least 16x16"
            )));
        }
        let fps = crate::h264::level_fps(width, height, cfg.fps.clamp(1, 240));
        unsafe {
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

            // Without it there are no key frames on request, and the session depends on them.
            let codec = mft.cast::<ICodecAPI>().map_err(e("ICodecAPI"))?;
            let _ = set_codec(&codec, &CODECAPI_AVLowLatencyMode, VARIANT::from(true));
            let _ = set_codec(
                &codec,
                &CODECAPI_AVEncCommonRateControlMode,
                VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
            let _ = set_codec(
                &codec,
                &CODECAPI_AVEncCommonMeanBitRate,
                VARIANT::from(cfg.bitrate_bps.max(100_000)),
            );
            let _ = set_codec(
                &codec,
                &CODECAPI_AVEncMPVDefaultBPictureCount,
                VARIANT::from(0u32),
            );
            let _ = set_codec(&codec, &CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 600));
            let _ = set_codec(
                &codec,
                &CODECAPI_AVEncCommonQualityVsSpeed,
                VARIANT::from(33u32),
            );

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

            let mut in_info = MFT_INPUT_STREAM_INFO::default();
            let in_align = match mft.GetInputStreamInfo(in_id, &mut in_info) {
                Ok(()) => in_info.cbAlignment,
                Err(_) => 0,
            };

            let sps_pps = sequence_header(&mft, out_id);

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
                in_align,
                width,
                height,
                fps,
                need_input: 0,
                started: Instant::now(),
                last_ts: -1,
                force_next_key: true,
                pending: VecDeque::new(),
                first_real_ts: None,
                silent: None,
                key_late: None,
                sps_pps,
                friendly,
            })
        }
    }

    pub fn is_async(&self) -> bool {
        self.events.is_some()
    }

    /// Encodes flat frames: the first IDR must carry a fitting SPS, and a second one must come on request. Catches
    /// drivers that accept the configuration but never deliver, deliver something else or ignore key frame requests.
    fn self_test(&mut self) -> Result<()> {
        let (w, h) = (self.width, self.height);
        let buf = vec![128u8; w as usize * h as usize * 4];
        let deadline = Instant::now() + SELF_TEST_TIME;
        let mut key_frames = 0;
        let mut asked_again = false;
        for i in 0..24 {
            if Instant::now() > deadline {
                break;
            }
            let ask = i == 0 || (key_frames == 1 && !asked_again);
            asked_again |= key_frames == 1;
            let f = FrameRef {
                width: w,
                height: h,
                stride: w as usize * 4,
                bgra: &buf,
                captured_at: Instant::now(),
            };
            let input_wait = deadline.saturating_duration_since(Instant::now());
            let Some(out) = self.encode_inner(&f, ask, input_wait, Duration::from_millis(250))?
            else {
                continue;
            };
            if !out.key {
                continue;
            }
            if key_frames == 0 {
                let types = h264::nal_types(&out.data);
                if !(types.contains(&7) && types.contains(&8)) {
                    break;
                }
                check_sps(&out.data, w, h)?;
            }
            key_frames += 1;
            if key_frames == 2 {
                self.force_next_key = true;
                self.first_real_ts = Some(self.last_ts + 1);
                return Ok(());
            }
        }
        Err(MediaError::Other(anyhow::anyhow!(
            "{}: {} in the self test",
            self.friendly,
            if key_frames == 0 {
                "no key frame"
            } else {
                "no key frame on request"
            }
        )))
    }

    /// Handles the queued events of an asynchronous MFT until `done` or `deadline` (what is left waits for the next
    /// call): counts input requests and collects output as it is announced.
    fn pump(&mut self, done: fn(&Self) -> bool, deadline: Instant) -> Result<()> {
        let Some(generator) = self.events.clone() else {
            return Ok(());
        };
        loop {
            if Instant::now() >= deadline {
                return Ok(());
            }
            match unsafe { generator.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(ev) => {
                    let ty = unsafe { ev.GetType() }.map_err(|e| win_err("event type", e))?;
                    let status = unsafe { ev.GetStatus() }.unwrap_or_default();
                    if status.is_err() || ty == MEError.0 as u32 {
                        return Err(MediaError::Other(anyhow::anyhow!(
                            "encoder event {ty} failed: {status}"
                        )));
                    }
                    if ty == METransformNeedInput.0 as u32 {
                        self.need_input += 1;
                    } else if ty == METransformHaveOutput.0 as u32 {
                        // After a stream change the MFT announces the output again.
                        match process_output(&self.mft, self.out_id, self.out_size())? {
                            Output::Sample(s) => self.take(&s)?,
                            Output::TypeChanged => self.type_changed(),
                            Output::NeedInput | Output::Nothing => {}
                        }
                    }
                }
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {
                    if done(self) {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_micros(250));
                }
                Err(e) => return Err(win_err("GetEvent", e)),
            }
        }
    }

    fn out_size(&self) -> u32 {
        self.width * self.height * 3 / 2 + 4096
    }

    /// Some MFTs fill in the sequence header only with the new output type.
    fn type_changed(&mut self) {
        let sps_pps = sequence_header(&self.mft, self.out_id);
        if !sps_pps.is_empty() {
            self.sps_pps = sps_pps;
        }
    }

    /// Queues the access unit in an output sample.
    fn take(&mut self, sample: &IMFSample) -> Result<()> {
        unsafe {
            let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            let ts = sample.GetSampleTime().ok();
            let buf = sample
                .ConvertToContiguousBuffer()
                .map_err(|e| win_err("ConvertToContiguousBuffer", e))?;
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            buf.Lock(&mut p, None, Some(&mut len))
                .map_err(|e| win_err("Lock", e))?;
            let data = std::slice::from_raw_parts(p, len as usize).to_vec();
            let _ = buf.Unlock();
            if !data.is_empty() {
                self.pending.push_back(Unit { data, key, ts });
            }
        }
        Ok(())
    }

    fn input_sample(&mut self, frame: &FrameRef<'_>) -> Result<IMFSample> {
        let (w, h) = (self.width, self.height);
        let y_len = w as usize * h as usize;
        let len = y_len + y_len / 2;
        unsafe {
            let buf = if self.in_align > 1 {
                MFCreateAlignedMemoryBuffer(len as u32, self.in_align - 1)
            } else {
                MFCreateMemoryBuffer(len as u32)
            }
            .map_err(|e| win_err("MFCreateMemoryBuffer", e))?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)
                .map_err(|e| win_err("Lock", e))?;
            let dst = std::slice::from_raw_parts_mut(p, len);
            let (y, uv) = dst.split_at_mut(y_len);
            let conv = crate::color::bgra_to_nv12(
                frame.bgra,
                frame.stride,
                w,
                h,
                y,
                w as usize,
                uv,
                w as usize,
            );
            let _ = buf.Unlock();
            conv?;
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

    /// Feeds one frame (an asynchronous MFT that asks for no input within `input_wait` skips it) and returns the
    /// next access unit, waiting up to `output_wait` for one.
    fn encode_inner(
        &mut self,
        frame: &FrameRef<'_>,
        force_key: bool,
        input_wait: Duration,
        output_wait: Duration,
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
        let force_key = force_key || self.force_next_key;
        if self.is_async() {
            self.pump(|s| s.need_input > 0, Instant::now() + input_wait)?;
            if self.need_input > 0 {
                self.submit(&sample, force_key)?;
                self.need_input -= 1;
            } else {
                // Skipped; the watchdog in `encode` decides when that is a stall.
                self.force_next_key = force_key;
            }
            self.pump(|s| !s.pending.is_empty(), Instant::now() + output_wait)?;
        } else {
            self.submit(&sample, force_key)?;
            loop {
                match process_output(&self.mft, self.out_id, self.out_size())? {
                    Output::Sample(s) => self.take(&s)?,
                    Output::TypeChanged | Output::Nothing => {}
                    Output::NeedInput => break,
                }
            }
        }
        // One access unit per call; an encoder that lags hands out the rest on the next calls.
        while let Some(u) = self.pending.pop_front() {
            if let Some(t0) = self.first_real_ts {
                let idr = h264::nal_types(&u.data).contains(&5);
                if !idr || u.ts.is_some_and(|t| t < t0) {
                    continue;
                }
                self.first_real_ts = None;
            }
            return Ok(self.finish(&u.data, u.key));
        }
        Ok(None)
    }

    fn submit(&mut self, sample: &IMFSample, force_key: bool) -> Result<()> {
        if force_key {
            set_codec(
                &self.codec,
                &CODECAPI_AVEncVideoForceKeyFrame,
                VARIANT::from(1u32),
            )
            .map_err(|e| win_err("CODECAPI_AVEncVideoForceKeyFrame", e))?;
        }
        unsafe { self.mft.ProcessInput(self.in_id, sample, 0) }
            .map_err(|e| win_err("ProcessInput", e))?;
        self.force_next_key = false;
        Ok(())
    }

    /// Fails when the encoder stopped delivering or ignores key frame requests; some drivers do either silently.
    fn watch(&mut self, asked_key: bool, out: Option<&EncodedFrame>) -> Result<()> {
        if asked_key {
            self.key_late.get_or_insert(0);
        }
        match out {
            Some(f) => {
                self.silent = None;
                if f.key {
                    self.key_late = None;
                }
            }
            None => {
                let (n, since) = self.silent.get_or_insert((0, Instant::now()));
                *n += 1;
                if *n >= STALL_FRAMES && since.elapsed() >= STALL_TIME {
                    return Err(MediaError::Other(anyhow::anyhow!(
                        "no output for {n} frames"
                    )));
                }
            }
        }
        if let Some(n) = &mut self.key_late {
            *n += 1;
            if *n > KEY_LATE_FRAMES {
                return Err(MediaError::Other(anyhow::anyhow!(
                    "no key frame {} frames after it was asked for",
                    *n - 1
                )));
            }
        }
        Ok(())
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
        // One request at a time: with output lagging, every frame until the IDR comes out would become one.
        let force_key = force_key && self.key_late.is_none();
        let asked_key = force_key || self.force_next_key;
        let out =
            self.encode_inner(frame, force_key, wait.max(Duration::from_millis(100)), wait)?;
        self.watch(asked_key, out.as_ref())?;
        Ok(out)
    }

    fn set_bitrate(&mut self, bps: u32) {
        let _ = set_codec(
            &self.codec,
            &CODECAPI_AVEncCommonMeanBitRate,
            VARIANT::from(bps.max(100_000)),
        );
    }

    fn name(&self) -> &'static str {
        "mediafoundation"
    }
}

#[cfg(all(test, feature = "openh264"))]
mod unit {
    use super::super::fake_mft::{FakeHw, Fault};
    use super::*;
    use crate::openh264_codec::OpenH264Decoder;
    use crate::openh264_codec::tests::{frame_ref, screen_frame};

    fn cfg(width: u32, height: u32) -> EncoderConfig {
        EncoderConfig {
            width,
            height,
            fps: 30,
            bitrate_bps: 2_000_000,
            hardware: true,
        }
    }

    /// The emulated hardware MFT; CI runners must have the Microsoft encoder it wraps.
    fn fake(lag: usize, delay: Duration) -> Option<FakeHw> {
        let hw = FakeHw::new(lag, delay);
        assert!(
            hw.is_some() || std::env::var_os("CI").is_none(),
            "no Media Foundation software encoder on this CI runner"
        );
        if hw.is_none() {
            println!("SKIP: no Media Foundation software encoder");
        }
        hw
    }

    /// A Media Foundation encoder in the fallback wrapper hands over to OpenH264 (with a key frame) when the picture
    /// size changes and no hardware encoder takes the new size.
    #[test]
    fn windows_encoder_hands_over_on_size_change() {
        let cfg = cfg(640, 360);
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
            opener: Box::new(|_| Err(MediaError::Unsupported("no encoder for this size"))),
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
        assert_eq!(enc.name(), "openh264");
        assert!(out.key && h264::nal_types(&out.data).starts_with(&[7, 8]));
        let sps = h264::parse_sps(h264::find_nal(&out.data, 7).unwrap()).unwrap();
        assert_eq!((sps.width, sps.height), (800, 450));
    }

    #[test]
    fn windows_sps_check_wants_the_size_and_a_baseline_stream() {
        let mut sw = software(&cfg(640, 360)).unwrap();
        let px = screen_frame(640, 360, 0);
        let out = sw.encode(&frame_ref(&px, 640, 360), true).unwrap().unwrap();
        check_sps(&out.data, 640, 360).unwrap();
        assert!(check_sps(&out.data, 640, 368).is_err(), "padded size");
        let at =
            h264::find_nal(&out.data, 7).unwrap().as_ptr() as usize - out.data.as_ptr() as usize;
        let mut main = out.data.clone();
        (main[at + 1], main[at + 2]) = (77, 0);
        assert!(check_sps(&main, 640, 360).is_err(), "main profile");
        main[at + 2] = 0x80;
        check_sps(&main, 640, 360).expect("main profile keeping to baseline");
        assert!(
            check_sps(&[0, 0, 0, 1, 0x65, 0x88], 640, 360).is_err(),
            "no SPS"
        );
    }

    /// The viewer side of `run`: one decoder for the whole stream.
    struct Viewer {
        dec: OpenH264Decoder,
        synced: bool,
    }

    impl Viewer {
        fn new() -> Self {
            Self {
                dec: OpenH264Decoder::new().unwrap(),
                synced: false,
            }
        }
    }

    /// Encodes until OpenH264 took over or `frames` ran out; checks that every frame decodes, none comes before the
    /// first key frame, and the first OpenH264 frame is a key frame. Returns the frame at which the encoder changed.
    fn run(
        enc: &mut dyn VideoEncoder,
        v: &mut Viewer,
        from: u32,
        frames: u32,
        force_key: bool,
    ) -> Option<u32> {
        let name = enc.name();
        for t in from..from + frames {
            let px = screen_frame(640, 360, t);
            let out = enc
                .encode(&frame_ref(&px, 640, 360), force_key)
                .expect("the session never sees an encoder error");
            let switched = enc.name() != name;
            if switched {
                let out = out.as_ref().expect("OpenH264 answers right away");
                assert!(
                    out.key && h264::nal_types(&out.data).starts_with(&[7, 8]),
                    "OpenH264 starts with a key frame"
                );
            }
            if let Some(out) = out {
                v.synced |= out.key;
                assert!(v.synced, "frame {t}: no key frame before it");
                let d = v.dec.decode(&out.data).unwrap().expect("decoded picture");
                assert_eq!((d.width, d.height), (640, 360));
            }
            if switched {
                return Some(t);
            }
        }
        None
    }

    #[test]
    fn windows_emulated_hardware_encoder_streams() {
        // Output 2 frames late; or announced 80 ms after the input, when `encode` gave up waiting for it (66 ms at
        // 30 fps) and the next call waits for an input request, which only comes once that output was taken.
        for (lag, delay) in [(2, Duration::ZERO), (0, Duration::from_millis(80))] {
            let Some(hw) = fake(lag, delay) else { return };
            let mut enc = open_with(&cfg(640, 360), hw.opener()).unwrap();
            assert_eq!(enc.name(), "mediafoundation");
            let mut keys = Vec::new();
            let mut outputs = 0;
            let mut dec = OpenH264Decoder::new().unwrap();
            for t in 0..60 {
                let px = screen_frame(640, 360, t);
                if let Some(out) = enc.encode(&frame_ref(&px, 640, 360), t == 30).unwrap() {
                    if out.key {
                        keys.push(t);
                    }
                    outputs += 1;
                    assert!(!keys.is_empty(), "frame {t} before the first key frame");
                    dec.decode(&out.data).unwrap().expect("decoded picture");
                }
            }
            println!("lag {lag}, delay {delay:?}: {outputs} outputs, key frames at {keys:?}");
            assert_eq!(enc.name(), "mediafoundation", "no fallback");
            // A slow runner may make the delayed encoder skip frames, as a busy GPU would.
            let least = if delay.is_zero() { 55 } else { 25 };
            assert!(outputs >= least, "{outputs} outputs");
            assert_eq!(keys.len(), 2, "{keys:?}");
            assert!((30..=40).contains(&keys[1]), "{keys:?}");
            assert_eq!(hw.violations(), 0, "async contract kept");
            assert!(hw.stream_changes() > 0, "the stream change was handled");
        }
    }

    #[test]
    fn windows_hardware_faults_at_open_use_openh264() {
        for fault in [
            Fault::RejectInputType,
            Fault::FailInput,
            Fault::ErrorEvent,
            Fault::Stall,
            Fault::SwallowOutput,
            Fault::IgnoreKeyRequests,
        ] {
            let Some(hw) = fake(1, Duration::ZERO) else {
                return;
            };
            hw.set(fault);
            let started = Instant::now();
            let mut enc = open_with(&cfg(640, 360), hw.opener()).unwrap();
            println!("{fault:?}: {} after {:?}", enc.name(), started.elapsed());
            assert_eq!(enc.name(), "openh264", "{fault:?}");
            assert_eq!(run(enc.as_mut(), &mut Viewer::new(), 0, 10, false), None);
            assert_eq!(hw.violations(), 0, "{fault:?}: async contract kept");
        }
    }

    #[test]
    fn windows_hardware_faults_while_encoding_switch_to_openh264() {
        for after in [0, 20] {
            for fault in [
                Fault::FailInput,
                Fault::FailOutput,
                Fault::ErrorEvent,
                Fault::Stall,
                Fault::SwallowOutput,
                Fault::IgnoreKeyRequests,
            ] {
                let Some(hw) = fake(2, Duration::ZERO) else {
                    return;
                };
                let mut enc = open_with(&cfg(640, 360), hw.opener()).unwrap();
                assert_eq!(enc.name(), "mediafoundation");
                let mut viewer = Viewer::new();
                if after > 0 {
                    assert_eq!(run(enc.as_mut(), &mut viewer, 0, after, false), None);
                }
                *HW_FAILED_AT.lock().unwrap() = None;
                hw.set(fault);
                let started = Instant::now();
                let ask_keys = fault == Fault::IgnoreKeyRequests;
                let at = run(enc.as_mut(), &mut viewer, after, 200, ask_keys);
                println!(
                    "{fault:?} after {after} frames: OpenH264 from frame {at:?}, {:?}",
                    started.elapsed()
                );
                let at = at.unwrap_or_else(|| panic!("{fault:?}: still on the hardware encoder"));
                assert!(at - after <= 40, "{fault:?}: {} frames", at - after);
                assert_eq!(hw.violations(), 0, "{fault:?}: async contract kept");
                assert!(
                    hardware_resting(),
                    "{fault:?}: new encoders skip the hardware"
                );
            }
        }
    }
}
