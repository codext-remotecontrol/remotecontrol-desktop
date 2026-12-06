//! Everything the engine needs from the OS, as replaceable factories. [`Platform::system`] uses the real rc-media
//! backends; [`Platform::synthetic`] uses test doubles so sessions run in tests and CI without a screen.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rc_media::synthetic::{
    InputEvent as RecordedInput, RecordingInjector, SyntheticCapturer, SyntheticCursor,
};
use rc_media::{
    AudioCapturer, CaptureOptions, Captured, Capturer, CursorTracker, DecodedFrame, DisplayInfo,
    EncodedFrame, EncoderConfig, FrameRef, InputInjector, MediaError, VideoDecoder, VideoEncoder,
};

type MResult<T> = rc_media::Result<T>;

/// Read and write the clipboard (text). Implementations must be cheap to call every few hundred ms.
pub trait ClipboardAccess: Send + Sync {
    fn get_text(&self) -> Option<String>;
    fn set_text(&self, text: &str) -> Result<(), String>;
    /// The clipboard image as PNG, when it holds an image.
    fn get_image_png(&self) -> Option<Vec<u8>> {
        None
    }
    fn set_image_png(&self, _png: &[u8]) -> Result<(), String> {
        Err("images are not supported".into())
    }
    /// A cheap value that changes whenever the content changes; `None` when the implementation has none (the
    /// content is then read on every poll).
    fn change_token(&self) -> Option<u64> {
        None
    }
}

type Factory<T> = Arc<dyn Fn() -> MResult<T> + Send + Sync>;
type Action = Arc<dyn Fn() -> MResult<()> + Send + Sync>;
type CapturerFactory = Arc<dyn Fn(&CaptureOptions) -> MResult<Box<dyn Capturer>> + Send + Sync>;
type EncoderFactory = Arc<dyn Fn(&EncoderConfig) -> MResult<Box<dyn VideoEncoder>> + Send + Sync>;

/// Factories for capture, coding, input, cursor and clipboard. Clone is cheap.
#[derive(Clone)]
pub struct Platform {
    pub displays: Factory<Vec<DisplayInfo>>,
    /// Refresh rate of a display in Hz (0 = primary), when known.
    pub refresh_rate: Arc<dyn Fn(u32) -> Option<u32> + Send + Sync>,
    pub open_capturer: CapturerFactory,
    pub open_encoder: EncoderFactory,
    pub open_decoder: Factory<Box<dyn VideoDecoder>>,
    pub open_injector: Factory<Box<dyn InputInjector>>,
    pub open_cursor_tracker: Factory<Box<dyn CursorTracker>>,
    /// System sound, 48 kHz stereo f32.
    pub open_audio_capturer: Factory<Box<dyn AudioCapturer>>,
    pub clipboard: Arc<dyn ClipboardAccess>,
    pub device_name: Arc<dyn Fn() -> String + Send + Sync>,
    /// Restarts the computer (a viewer asked for it).
    pub restart: Action,
    /// Locks the screen.
    pub lock_screen: Action,
    /// MAC addresses of the physical network adapters, for wake-on-LAN (`Msg::WakeInfo`).
    pub wake_macs: Arc<dyn Fn() -> Vec<[u8; 6]> + Send + Sync>,
}

impl std::fmt::Debug for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Platform")
    }
}

impl Platform {
    /// The real screen, encoder, input and clipboard of this computer (rc-media).
    pub fn system() -> Self {
        Self {
            displays: Arc::new(rc_media::displays),
            refresh_rate: Arc::new(rc_media::refresh_rate),
            open_capturer: Arc::new(rc_media::open_capturer),
            open_encoder: Arc::new(rc_media::open_encoder),
            open_decoder: Arc::new(rc_media::open_decoder),
            open_injector: Arc::new(rc_media::open_injector),
            open_cursor_tracker: Arc::new(rc_media::open_cursor_tracker),
            open_audio_capturer: Arc::new(rc_media::open_audio_capturer),
            clipboard: Arc::new(SystemClipboard::default()),
            device_name: Arc::new(rc_media::device_name),
            restart: Arc::new(rc_media::power::restart),
            lock_screen: Arc::new(rc_media::power::lock_screen),
            wake_macs: Arc::new(rc_media::net::wake_macs),
        }
    }

    /// Test pattern screen, pass-through encoder, recording injector and an in-memory clipboard.
    pub fn synthetic() -> Self {
        Self::synthetic_with(SyntheticOptions::default()).0
    }

    /// Like [`Platform::synthetic`], also returning handles to inspect what the session did.
    pub fn synthetic_with(opts: SyntheticOptions) -> (Self, SyntheticHandles) {
        let handles = SyntheticHandles {
            input: RecordingInjector::default(),
            clipboard: Arc::new(MemoryClipboard::default()),
            capturers_opened: Arc::new(Mutex::new(Vec::new())),
            frames_captured: Arc::new(Mutex::new(0)),
            power: Arc::new(Mutex::new(Vec::new())),
        };
        let displays = opts.displays.clone();
        let displays2 = opts.displays.clone();
        let static_screen = opts.static_screen;
        let unsupported = opts.capture_unsupported;
        let frame_bytes = opts.frame_bytes;
        let opened = handles.capturers_opened.clone();
        let captured = handles.frames_captured.clone();
        let injector = handles.input.clone();
        let name = opts.device_name.clone();
        let macs = opts.wake_macs.clone();
        let restarts = handles.power.clone();
        let locks = handles.power.clone();
        let refresh = opts.refresh_rate;
        let platform = Self {
            displays: Arc::new(move || Ok(displays.clone())),
            refresh_rate: Arc::new(move |_| refresh),
            open_capturer: Arc::new(move |o: &CaptureOptions| {
                if let Some(msg) = unsupported {
                    return Err(MediaError::Unsupported(msg));
                }
                // Display 0 is the primary display.
                let d = displays2
                    .iter()
                    .find(|d| d.id == o.display || (o.display == 0 && d.primary))
                    .ok_or(MediaError::NoDisplay(o.display))?;
                let (w, h) = scaled_size(d.width, d.height, o.max_width);
                opened.lock().push(o.clone());
                // The pattern is drawn on demand; pacing happens here on a fixed cadence.
                let mut inner = SyntheticCapturer::new(w, h, 100_000);
                inner.static_every_other = false;
                Ok(Box::new(SynthCapture {
                    inner,
                    period: Duration::from_secs(1) / o.fps.max(1),
                    next_at: Instant::now(),
                    display: o.display,
                    static_screen,
                    delivered: false,
                    counter: captured.clone(),
                }) as Box<dyn Capturer>)
            }),
            open_encoder: Arc::new(move |cfg: &EncoderConfig| {
                Ok(Box::new(SyntheticEncoder {
                    frame: 0,
                    bitrate: cfg.bitrate_bps,
                    pad_to: frame_bytes,
                }) as Box<dyn VideoEncoder>)
            }),
            open_decoder: Arc::new(|| {
                Ok(Box::new(SyntheticDecoder::default()) as Box<dyn VideoDecoder>)
            }),
            open_injector: Arc::new(move || {
                Ok(Box::new(injector.clone()) as Box<dyn InputInjector>)
            }),
            open_cursor_tracker: Arc::new(|| {
                Ok(Box::new(SyntheticCursor::default()) as Box<dyn CursorTracker>)
            }),
            open_audio_capturer: Arc::new(|| {
                Ok(Box::new(SyntheticAudio::new()) as Box<dyn AudioCapturer>)
            }),
            clipboard: handles.clipboard.clone(),
            device_name: Arc::new(move || name.clone()),
            restart: Arc::new(move || {
                restarts.lock().push(PowerAction::Restart);
                Ok(())
            }),
            lock_screen: Arc::new(move || {
                locks.lock().push(PowerAction::Lock);
                Ok(())
            }),
            wake_macs: Arc::new(move || macs.clone()),
        };
        (platform, handles)
    }
}

/// Output size for a display scaled to `max_width` (0 = native), both even.
pub(crate) fn scaled_size(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    let (w, h) = if max_width > 0 && width > max_width {
        (
            max_width,
            (height as u64 * max_width as u64 / width.max(1) as u64) as u32,
        )
    } else {
        (width, height)
    };
    ((w & !1).max(2), (h & !1).max(2))
}

#[derive(Clone, Debug)]
pub struct SyntheticOptions {
    pub displays: Vec<DisplayInfo>,
    /// After the first frame the screen never changes (every capture reports `Unchanged`).
    pub static_screen: bool,
    /// Opening the capture fails with `MediaError::Unsupported(this)` (like a Wayland session).
    pub capture_unsupported: Option<&'static str>,
    /// Pad every encoded frame to at least this many bytes (0 = tiny frames).
    pub frame_bytes: usize,
    pub device_name: String,
    /// Reported as the network adapters' addresses ([`SYNTHETIC_MACS`] by default).
    pub wake_macs: Vec<[u8; 6]>,
    /// What the displays report as their refresh rate.
    pub refresh_rate: Option<u32>,
}

/// Addresses of the synthetic host's adapters (from the range reserved for documentation, RFC 7042).
pub const SYNTHETIC_MACS: [[u8; 6]; 2] = [
    [0x00, 0x00, 0x5e, 0x00, 0x53, 0x01],
    [0x00, 0x00, 0x5e, 0x00, 0x53, 0x02],
];

impl Default for SyntheticOptions {
    fn default() -> Self {
        Self {
            displays: vec![rc_media::synthetic::display()],
            static_screen: false,
            capture_unsupported: None,
            frame_bytes: 0,
            device_name: "Synthetic".into(),
            wake_macs: SYNTHETIC_MACS.to_vec(),
            refresh_rate: None,
        }
    }
}

impl SyntheticOptions {
    /// Two displays: the standard 640x360 one (id 1) and an 800x600 one (id 2) to its right.
    pub fn two_displays() -> Self {
        let mut d2 = rc_media::synthetic::display();
        d2.id = 2;
        d2.name = "Synthetic 2".into();
        d2.width = 800;
        d2.height = 600;
        d2.x = 640;
        d2.primary = false;
        Self {
            displays: vec![rc_media::synthetic::display(), d2],
            ..Self::default()
        }
    }
}

/// What a synthetic platform recorded.
#[derive(Clone)]
pub struct SyntheticHandles {
    pub input: RecordingInjector,
    pub clipboard: Arc<MemoryClipboard>,
    pub capturers_opened: Arc<Mutex<Vec<CaptureOptions>>>,
    pub frames_captured: Arc<Mutex<u64>>,
    /// Restarts and locks the host was asked for, in order.
    pub power: Arc<Mutex<Vec<PowerAction>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Restart,
    Lock,
}

impl SyntheticHandles {
    pub fn input_events(&self) -> Vec<RecordedInput> {
        self.input.events.lock().clone()
    }
}

struct SynthCapture {
    inner: SyntheticCapturer,
    period: Duration,
    next_at: Instant,
    display: u32,
    static_screen: bool,
    delivered: bool,
    counter: Arc<Mutex<u64>>,
}

impl Capturer for SynthCapture {
    fn display(&self) -> u32 {
        self.display
    }

    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    fn next(&mut self, timeout: Duration) -> MResult<Captured<'_>> {
        let now = Instant::now();
        if self.next_at > now {
            let wait = self.next_at - now;
            if wait > timeout {
                std::thread::sleep(timeout);
                return Ok(Captured::Timeout);
            }
            std::thread::sleep(wait);
        }
        // Fixed cadence; after a long pause (window full) start over instead of bursting.
        self.next_at += self.period;
        if self.next_at + self.period < Instant::now() {
            self.next_at = Instant::now() + self.period;
        }
        if self.static_screen && self.delivered {
            return Ok(Captured::Unchanged);
        }
        let r = self.inner.next(Duration::from_millis(1))?;
        if matches!(r, Captured::Frame(_)) {
            self.delivered = true;
            *self.counter.lock() += 1;
        }
        Ok(r)
    }
}

/// A 440 Hz (left) / 660 Hz (right) tone delivered in real time, like a sound card.
struct SyntheticAudio {
    start: Instant,
    produced: u64,
}

impl SyntheticAudio {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            produced: 0,
        }
    }
}

impl AudioCapturer for SyntheticAudio {
    fn read(&mut self, out: &mut Vec<f32>, timeout: Duration) -> MResult<usize> {
        let rate = rc_media::AUDIO_SAMPLE_RATE as u64;
        let deadline = Instant::now() + timeout;
        loop {
            let due = (self.start.elapsed().as_secs_f64() * rate as f64) as u64;
            let n = due.saturating_sub(self.produced);
            if n > 0 {
                for i in self.produced..self.produced + n {
                    let t = i as f32 / rate as f32;
                    out.push((t * 440.0 * std::f32::consts::TAU).sin() * 0.25);
                    out.push((t * 660.0 * std::f32::consts::TAU).sin() * 0.25);
                }
                self.produced += n;
                return Ok(n as usize);
            }
            if Instant::now() >= deadline {
                return Ok(0);
            }
            std::thread::sleep(Duration::from_millis(5).min(deadline - Instant::now()));
        }
    }
}

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// "Encodes" a frame as a small fake Annex B payload with a frame counter and the capture time, so in-process
/// tests can measure the latency from capture to the viewer:
/// `[00 00 00 01][0x65 key | 0x41][RCSY][w u32][h u32][frame u64][capture ns u64][zero padding]`.
struct SyntheticEncoder {
    frame: u64,
    bitrate: u32,
    /// Pad every frame to at least this many bytes.
    pad_to: usize,
}

const SYNTH_MAGIC: &[u8; 4] = b"RCSY";
const SYNTH_HEADER: usize = 33;

impl VideoEncoder for SyntheticEncoder {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> MResult<Option<EncodedFrame>> {
        self.frame += 1;
        let mut data = Vec::with_capacity(SYNTH_HEADER.max(self.pad_to));
        data.extend_from_slice(&[0, 0, 0, 1, if force_key { 0x65 } else { 0x41 }]);
        data.extend_from_slice(SYNTH_MAGIC);
        data.extend_from_slice(&frame.width.to_le_bytes());
        data.extend_from_slice(&frame.height.to_le_bytes());
        data.extend_from_slice(&self.frame.to_le_bytes());
        let ns = frame
            .captured_at
            .saturating_duration_since(epoch())
            .as_nanos() as u64;
        data.extend_from_slice(&ns.to_le_bytes());
        if data.len() < self.pad_to {
            data.resize(self.pad_to, 0);
        }
        Ok(Some(EncodedFrame {
            data,
            key: force_key,
        }))
    }

    fn set_bitrate(&mut self, bps: u32) {
        self.bitrate = bps;
    }

    fn name(&self) -> &'static str {
        "synthetic"
    }
}

/// Fields of a frame from the synthetic encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntheticFrameInfo {
    pub width: u32,
    pub height: u32,
    pub key: bool,
    pub frame: u64,
    /// Time since capture, valid when host and viewer run in the same process.
    pub age: Duration,
}

pub fn synthetic_frame_info(annex_b: &[u8]) -> Option<SyntheticFrameInfo> {
    if annex_b.len() < SYNTH_HEADER || annex_b[..4] != [0, 0, 0, 1] || &annex_b[5..9] != SYNTH_MAGIC
    {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes(annex_b[i..i + 4].try_into().unwrap());
    let u64_at = |i: usize| u64::from_le_bytes(annex_b[i..i + 8].try_into().unwrap());
    let captured = epoch() + Duration::from_nanos(u64_at(25));
    Some(SyntheticFrameInfo {
        width: u32_at(9),
        height: u32_at(13),
        key: annex_b[4] == 0x65,
        frame: u64_at(17),
        age: Instant::now().saturating_duration_since(captured),
    })
}

/// Turns a synthetic frame into a grey I420 picture of its size. Real H.264 (from a host with a real screen) goes
/// to the software decoder.
#[derive(Default)]
struct SyntheticDecoder {
    real: Option<Box<dyn VideoDecoder>>,
}

impl VideoDecoder for SyntheticDecoder {
    fn decode(&mut self, annex_b: &[u8]) -> MResult<Option<DecodedFrame>> {
        let Some(info) = synthetic_frame_info(annex_b) else {
            if self.real.is_none() {
                self.real = Some(rc_media::open_decoder()?);
            }
            return self.real.as_mut().expect("opened above").decode(annex_b);
        };
        let (w, h) = (info.width.min(8192), info.height.min(8192));
        let luma = (w * h) as usize;
        let chroma = (w.div_ceil(2) * h.div_ceil(2)) as usize;
        let mut i420 = vec![128u8; luma + 2 * chroma];
        i420[..luma].fill((info.frame % 256) as u8);
        Ok(Some(DecodedFrame {
            width: w,
            height: h,
            i420,
        }))
    }
}

/// Clipboard in memory, one per platform instance.
#[derive(Default)]
pub struct MemoryClipboard {
    content: Mutex<(Option<String>, Option<Vec<u8>>, u64)>,
}

impl MemoryClipboard {
    pub fn text(&self) -> Option<String> {
        self.content.lock().0.clone()
    }

    pub fn image(&self) -> Option<Vec<u8>> {
        self.content.lock().1.clone()
    }

    pub fn set(&self, text: &str) {
        let mut c = self.content.lock();
        *c = (Some(text.to_string()), None, c.2 + 1);
    }

    pub fn set_image(&self, png: &[u8]) {
        let mut c = self.content.lock();
        *c = (None, Some(png.to_vec()), c.2 + 1);
    }
}

impl ClipboardAccess for MemoryClipboard {
    fn get_text(&self) -> Option<String> {
        self.text()
    }

    fn set_text(&self, text: &str) -> Result<(), String> {
        self.set(text);
        Ok(())
    }

    fn get_image_png(&self) -> Option<Vec<u8>> {
        self.image()
    }

    fn set_image_png(&self, png: &[u8]) -> Result<(), String> {
        self.set_image(png);
        Ok(())
    }

    fn change_token(&self) -> Option<u64> {
        Some(self.content.lock().2)
    }
}

/// The OS clipboard through rc-media (arboard), opened lazily; unavailable clipboards (no display server) read
/// as empty.
#[derive(Default)]
pub struct SystemClipboard {
    inner: Mutex<Option<rc_media::clipboard::Clipboard>>,
    failed: std::sync::atomic::AtomicBool,
}

impl SystemClipboard {
    fn with<R>(&self, f: impl FnOnce(&mut rc_media::clipboard::Clipboard) -> R) -> Option<R> {
        let mut g = self.inner.lock();
        if g.is_none() {
            match rc_media::clipboard::Clipboard::new() {
                Ok(c) => *g = Some(c),
                Err(e) => {
                    if !self.failed.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        tracing::warn!("clipboard unavailable: {e}");
                    }
                    return None;
                }
            }
        }
        g.as_mut().map(f)
    }
}

impl ClipboardAccess for SystemClipboard {
    fn get_text(&self) -> Option<String> {
        self.with(|c| c.text()).flatten()
    }

    fn set_text(&self, text: &str) -> Result<(), String> {
        self.with(|c| c.set_text(text).map_err(|e| e.to_string()))
            .unwrap_or_else(|| Err("clipboard unavailable".into()))
    }

    fn get_image_png(&self) -> Option<Vec<u8>> {
        self.with(|c| c.image_png()).flatten()
    }

    fn set_image_png(&self, png: &[u8]) -> Result<(), String> {
        self.with(|c| c.set_image_png(png).map_err(|e| e.to_string()))
            .unwrap_or_else(|| Err("clipboard unavailable".into()))
    }

    fn change_token(&self) -> Option<u64> {
        self.with(|c| c.change_token())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling() {
        assert_eq!(scaled_size(3840, 2160, 1920), (1920, 1080));
        assert_eq!(scaled_size(1280, 720, 1920), (1280, 720));
        assert_eq!(scaled_size(2560, 1600, 1600), (1600, 1000));
        assert_eq!(scaled_size(641, 361, 0), (640, 360));
        assert_eq!(scaled_size(5120, 1440, 3840), (3840, 1080));
    }

    #[test]
    fn synthetic_roundtrip() {
        let (p, h) = Platform::synthetic_with(SyntheticOptions::default());
        let mut cap = (p.open_capturer)(&CaptureOptions {
            display: 1,
            max_width: 0,
            fps: 120,
            show_cursor: false,
        })
        .unwrap();
        let mut enc = (p.open_encoder)(&EncoderConfig {
            width: 640,
            height: 360,
            fps: 60,
            bitrate_bps: 1_000_000,
            hardware: true,
        })
        .unwrap();
        let Captured::Frame(f) = cap.next(Duration::from_millis(100)).unwrap() else {
            panic!()
        };
        let e = enc.encode(&f, true).unwrap().unwrap();
        let info = synthetic_frame_info(&e.data).unwrap();
        assert_eq!(
            (info.width, info.height, info.key, info.frame),
            (640, 360, true, 1)
        );
        assert!(info.age < Duration::from_secs(1));
        let d = (p.open_decoder)()
            .unwrap()
            .decode(&e.data)
            .unwrap()
            .unwrap();
        assert_eq!(d.i420.len(), 640 * 360 * 3 / 2);
        assert_eq!(*h.frames_captured.lock(), 1);
        p.clipboard.set_text("x").unwrap();
        assert_eq!(h.clipboard.text().as_deref(), Some("x"));
    }
}
