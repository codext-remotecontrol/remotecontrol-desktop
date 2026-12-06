//! Host video pipeline: a dedicated capture + encode thread (off the async runtime) with the flow control of
//! docs/PROTOCOL.md and an AIMD bitrate controller fed by frame acknowledgements.
//!
//! Flow control: at most `clamp(ceil(srtt * fps) + 1, 3, max(12, fps / 5))` frames are unacknowledged, and the
//! unacknowledged bytes stay below 1.5 x delivery rate x min RTT (two frames may always be in flight), so a slow
//! uplink never builds a queue. While the window is full nothing is captured; encoded frames are never dropped.
//!
//! Frame rate: up to the display's refresh rate (120 Hz ProMotion, 144/240 Hz gaming displays), limited by the
//! preset and the viewer. Above [`BASE_FPS`] only while the link keeps up: a bitrate back-off paces the stream at
//! [`BASE_FPS`] for [`HIGH_FPS_HOLD`].

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use rc_media::{CaptureOptions, Captured, Capturer, EncoderConfig, MediaError, VideoEncoder};
use rc_proto::msg::{Codec, Msg};

use crate::api::Quality;
use crate::channel::{ChannelStats, Outbox};
use crate::platform::Platform;
use crate::trace::{self, Stage};

pub(crate) const MIN_WINDOW: usize = 3;
/// Frames that may always be in flight, whatever the byte limit says, so capture and encoding overlap with
/// transmission.
const ALWAYS_IN_FLIGHT: usize = 2;
/// Frame limit at [`BASE_FPS`] (200 ms of frames); it scales with higher frame rates.
pub(crate) const MAX_WINDOW: usize = 12;
/// Delivery rate samples older than this (relative to the newest one) are forgotten.
const RATE_WINDOW: Duration = Duration::from_secs(2);
/// The base delay is re-measured (by letting the window drain once) when it is older than this.
const BASE_STALE: Duration = Duration::from_secs(10);
/// Safety net: if the oldest frame is unacknowledged this long, assume its ack was lost.
const ACK_TIMEOUT: Duration = Duration::from_secs(5);
const START_BITRATE: u32 = 4_000_000;
const MIN_BITRATE: u32 = 300_000;
/// Frame rate when the display's refresh rate is unknown, and while the link does not keep up with more.
pub(crate) const BASE_FPS: u32 = 60;
pub(crate) const MAX_FPS: u32 = 240;
/// How long a bitrate back-off keeps the frame rate at [`BASE_FPS`].
const HIGH_FPS_HOLD: Duration = Duration::from_secs(10);
/// How long the screen may stay unchanged before a requested key frame forces a fresh capture.
const KEY_REFRESH_AFTER: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Preset {
    /// 0 = native.
    pub max_width: u32,
    /// Upper limit; the display's refresh rate and the viewer may set a lower one.
    pub fps: u32,
    /// At up to [`BASE_FPS`]; 1.5 x above.
    pub max_bitrate: u32,
}

/// Frame rate to capture and encode at: the preset's limit, the viewer's (0 = none) and the display's refresh rate
/// ([`BASE_FPS`] when unknown).
pub(crate) fn target_fps(preset_fps: u32, viewer_max: u32, refresh: Option<u32>) -> u32 {
    let viewer = if viewer_max == 0 { MAX_FPS } else { viewer_max };
    preset_fps
        .min(viewer)
        .min(refresh.unwrap_or(BASE_FPS))
        .clamp(1, MAX_FPS)
}

/// Bitrate limit of `q` at `fps`.
pub(crate) fn max_bitrate(q: Quality, fps: u32) -> u32 {
    let max = preset(q).max_bitrate;
    if fps > BASE_FPS { max / 2 * 3 } else { max }
}

/// Errors that retrying will not fix (no permission, unsupported session such as Wayland).
fn is_fatal(e: &MediaError) -> bool {
    matches!(e, MediaError::Permission(_) | MediaError::Unsupported(_))
}

/// Largest picture any encoder gets (OpenH264 refuses more, hardware encoders may fail at 5K+).
pub(crate) const MAX_ENCODE: (u32, u32) = (3840, 2160);

/// `max_width` for the capturer: the preset's width, reduced so the scaled picture also fits [`MAX_ENCODE`]
/// (portrait and ultrawide displays); 0 (native) when the display already fits.
pub(crate) fn capture_width(preset_width: u32, display: Option<(u32, u32)>) -> u32 {
    let Some((w, h)) = display.filter(|(w, h)| *w > 0 && *h > 0) else {
        return preset_width;
    };
    let fit = (w as u64 * MAX_ENCODE.1 as u64 / h as u64).min(MAX_ENCODE.0 as u64) as u32;
    let limit = preset_width.min(fit).max(2);
    if w <= limit { 0 } else { limit }
}

/// The picture size a capture of a `w` x `h` display at `max_width` most likely delivers (at most `max_width`
/// wide, aspect kept, both even).
pub(crate) fn expected_size(w: u32, h: u32, max_width: u32) -> (u32, u32) {
    let (w, h) = if max_width > 0 && w > max_width {
        (
            max_width,
            ((h as u64 * max_width as u64 + w as u64 / 2) / w.max(1) as u64) as u32,
        )
    } else {
        (w, h)
    };
    ((w & !1).max(2), (h & !1).max(2))
}

/// `RC_NO_HW_ENCODER` set: software encoding only (CI machines, debugging).
fn hardware_allowed() -> bool {
    std::env::var_os("RC_NO_HW_ENCODER").is_none()
}

type EncoderResult = rc_media::Result<Box<dyn VideoEncoder>>;

/// An encoder being opened on its own thread while the capture starts (both can take 50-200 ms).
struct WarmEncoder {
    cfg: EncoderConfig,
    thread: std::thread::JoinHandle<EncoderResult>,
}

impl WarmEncoder {
    fn start(platform: &Platform, cfg: EncoderConfig) -> Option<Self> {
        let open = platform.open_encoder.clone();
        let c = cfg.clone();
        let thread = std::thread::Builder::new()
            .name("rc-encoder-open".into())
            .spawn(move || open(&c))
            .ok()?;
        Some(Self { cfg, thread })
    }

    /// The encoder and its bitrate, if it opened and fits `size` (anything else is dropped here, before another
    /// one is opened).
    fn take(self, size: (u32, u32)) -> Option<(Box<dyn VideoEncoder>, u32)> {
        let fits = (self.cfg.width, self.cfg.height) == size;
        match self.thread.join() {
            Ok(Ok(e)) if fits => Some((e, self.cfg.bitrate_bps)),
            Ok(Err(e)) => {
                tracing::debug!("opening the encoder ahead failed: {e}");
                None
            }
            _ => None,
        }
    }
}

pub(crate) fn preset(q: Quality) -> Preset {
    match q {
        Quality::Speed => Preset {
            max_width: 1600,
            fps: MAX_FPS,
            max_bitrate: 8_000_000,
        },
        Quality::Balanced => Preset {
            max_width: 1920,
            fps: MAX_FPS,
            max_bitrate: 16_000_000,
        },
        Quality::Quality => Preset {
            max_width: 3840,
            fps: 30,
            max_bitrate: 30_000_000,
        },
    }
}

struct InFlight {
    seq: u32,
    sent: Instant,
    bytes: usize,
    /// Total acknowledged bytes when this frame was sent (for delivery rate samples).
    delivered_at_send: u64,
    /// Nothing else was in flight when this frame was sent, so its ack delay has no queueing in it.
    clean: bool,
}

/// How many frames and bytes may be unacknowledged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Window {
    pub frames: usize,
    pub bytes: Option<usize>,
}

/// Frame limit from the smoothed RTT and the frame rate; byte limit from the delivery rate and the base RTT.
pub(crate) fn window(
    fps: u32,
    srtt: Option<Duration>,
    min_rtt: Option<Duration>,
    rate_bps: Option<f64>,
) -> Window {
    let frames = match srtt {
        Some(rtt) => {
            let max = (MAX_WINDOW * fps as usize / BASE_FPS as usize).max(MAX_WINDOW);
            ((rtt.as_secs_f64() * fps as f64).ceil() as usize + 1).clamp(MIN_WINDOW, max)
        }
        None => MIN_WINDOW,
    };
    let bytes = match (rate_bps, min_rtt) {
        (Some(rate), Some(rtt)) => Some((1.5 * rate / 8.0 * rtt.as_secs_f64()) as usize),
        _ => None,
    };
    Window { frames, bytes }
}

struct State {
    stop: bool,
    in_flight: VecDeque<InFlight>,
    want_key: bool,
    display: u32,
    quality: Quality,
    max_fps: u32,
    reconfigure: bool,
    bitrate: u32,
    blocked_since: Option<Instant>,
    blocked: Duration,
    sent_bytes: u64,
    in_flight_bytes: usize,
    delivered: u64,
    /// (time, bits per second) delivery rate samples.
    rates: VecDeque<(Instant, f64)>,
    /// Lowest ack delay of a clean frame, and when it was measured.
    base: Option<(Duration, Instant)>,
    /// Waiting for the window to drain to take a clean sample.
    probing: bool,
    fps: u32,
    /// Frames are paced at [`BASE_FPS`] until then (the link did not keep up).
    slow_until: Option<Instant>,
    stats: PipelineStats,
}

impl State {
    fn delivery_rate(&self) -> Option<f64> {
        self.rates.iter().map(|(_, r)| *r).reduce(f64::max)
    }

    fn may_send(&self, w: Window) -> bool {
        if self.probing {
            return self.in_flight.is_empty();
        }
        self.in_flight.len() < ALWAYS_IN_FLIGHT
            || (self.in_flight.len() < w.frames && w.bytes.is_none_or(|b| self.in_flight_bytes < b))
    }

    /// The byte limit (the measured throughput) holds the next frame back. Waiting for acks because a round trip
    /// already holds `w.frames` frames, or for a probe, says nothing about the bitrate.
    fn byte_limited(&self, w: Window) -> bool {
        !self.probing
            && self.in_flight.len() >= ALWAYS_IN_FLIGHT
            && w.bytes.is_some_and(|b| self.in_flight_bytes >= b)
    }

    fn base_delay(&self) -> Option<Duration> {
        self.base.map(|(b, _)| b)
    }

    /// Shortest time between two frames right now.
    fn frame_interval(&self, now: Instant) -> Option<Duration> {
        (self.fps > BASE_FPS && self.slow_until.is_some_and(|t| t > now))
            .then(|| Duration::from_secs(1) / BASE_FPS)
    }
}

/// Counters for tests and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineStats {
    pub frames: u64,
    pub key_frames: u64,
    pub max_in_flight: usize,
    pub unchanged: u64,
    /// Current limits (frames, bytes; 0 = no byte limit yet).
    pub window_frames: usize,
    pub window_bytes: usize,
    /// Frame rate the capture and encoder run at.
    pub fps: u32,
    /// Frames are paced at [`BASE_FPS`] because the link did not keep up.
    pub paced: bool,
}

/// Shared between the session task and the capture thread.
pub(crate) struct Pipeline {
    state: Mutex<State>,
    cv: Condvar,
    net: Arc<ChannelStats>,
}

impl Pipeline {
    pub fn new(display: u32, quality: Quality, net: Arc<ChannelStats>) -> Arc<Self> {
        Arc::new(Self {
            net,
            state: Mutex::new(State {
                stop: false,
                in_flight: VecDeque::new(),
                want_key: true,
                display,
                quality,
                max_fps: 0,
                reconfigure: true,
                bitrate: START_BITRATE.min(preset(quality).max_bitrate),
                blocked_since: None,
                blocked: Duration::ZERO,
                sent_bytes: 0,
                in_flight_bytes: 0,
                delivered: 0,
                rates: VecDeque::new(),
                base: None,
                probing: false,
                fps: BASE_FPS.min(preset(quality).fps),
                slow_until: None,
                stats: PipelineStats::default(),
            }),
            cv: Condvar::new(),
        })
    }

    pub fn stop(&self) {
        self.state.lock().stop = true;
        self.cv.notify_all();
    }

    pub fn request_key(&self) {
        self.state.lock().want_key = true;
        self.cv.notify_all();
    }

    pub fn select_display(&self, id: u32) {
        let mut s = self.state.lock();
        if s.display != id {
            s.display = id;
            s.reconfigure = true;
        }
        s.want_key = true;
        self.cv.notify_all();
    }

    pub fn set_quality(&self, q: Quality, max_fps: u32) {
        let mut s = self.state.lock();
        if s.quality != q || s.max_fps != max_fps {
            s.quality = q;
            s.max_fps = max_fps;
            s.bitrate = s.bitrate.min(max_bitrate(q, s.fps));
            s.reconfigure = true;
        }
        self.cv.notify_all();
    }

    /// The viewer acknowledged `seq` (and everything before it). Returns (bytes, delay) of that frame.
    /// The viewer acknowledged `seq` (and everything before it). Returns the frame's size, its ack delay and
    /// whether it was a clean (queue-free) sample.
    pub fn ack(&self, seq: u32) -> Option<(usize, Duration, bool)> {
        let mut s = self.state.lock();
        let mut found = None;
        let now = Instant::now();
        while let Some(f) = s.in_flight.front() {
            if seq.wrapping_sub(f.seq) >= u32::MAX / 2 {
                break;
            }
            let f = s.in_flight.pop_front().expect("front exists");
            s.in_flight_bytes = s.in_flight_bytes.saturating_sub(f.bytes);
            s.delivered += f.bytes as u64;
            if f.seq != seq {
                continue;
            }
            let elapsed = now.duration_since(f.sent);
            let bits = (s.delivered - f.delivered_at_send) as f64 * 8.0;
            let rate = bits / elapsed.as_secs_f64().max(0.000_1);
            s.rates.push_back((now, rate));
            while s
                .rates
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t) > RATE_WINDOW)
            {
                s.rates.pop_front();
            }
            if f.clean {
                // Includes the frame's own transmission time; the delivery rate can't be trusted to remove it
                // while the stream is app-limited.
                let sample = elapsed;
                let replace = s
                    .base
                    .is_none_or(|(b, at)| sample <= b || now.duration_since(at) > BASE_STALE);
                if replace {
                    s.base = Some((sample, now));
                }
                s.probing = false;
            }
            found = Some((f.bytes, elapsed, f.clean));
        }
        if found.is_some() {
            self.cv.notify_all();
        }
        found
    }

    fn current_window(&self, s: &State) -> Window {
        let base = s.base_delay().or_else(|| self.net.min_rtt());
        window(s.fps, self.net.rtt(), base, s.delivery_rate())
    }

    /// Queue-free delay measured from clean frames.
    #[cfg(test)]
    pub fn base_delay(&self) -> Option<Duration> {
        self.state.lock().base_delay()
    }

    /// Frames sent on a path that failed may never be acknowledged: forget them and start with a key frame.
    pub fn reset_window(&self) {
        let mut s = self.state.lock();
        s.in_flight.clear();
        s.in_flight_bytes = 0;
        s.rates.clear();
        s.base = None;
        s.probing = false;
        s.want_key = true;
        self.cv.notify_all();
    }

    pub fn bitrate(&self) -> u32 {
        self.state.lock().bitrate
    }

    pub fn max_bitrate(&self) -> u32 {
        let s = self.state.lock();
        max_bitrate(s.quality, s.fps)
    }

    /// A lower rate than before is a back-off: frame rates above [`BASE_FPS`] pause for [`HIGH_FPS_HOLD`].
    pub fn set_bitrate(&self, bps: u32) {
        let mut s = self.state.lock();
        if bps < s.bitrate {
            s.slow_until = Some(Instant::now() + HIGH_FPS_HOLD);
        }
        s.bitrate = bps;
    }

    /// Bytes sent and time spent with a full window since the last call.
    pub fn take_interval(&self) -> (u64, Duration) {
        let mut s = self.state.lock();
        let mut blocked = std::mem::take(&mut s.blocked);
        if let Some(since) = s.blocked_since.as_mut() {
            blocked += since.elapsed();
            *since = Instant::now();
        }
        (std::mem::take(&mut s.sent_bytes), blocked)
    }

    pub fn stats(&self) -> PipelineStats {
        self.state.lock().stats
    }

    /// Starts the capture thread.
    pub fn spawn(
        self: &Arc<Self>,
        platform: Platform,
        outbox: Outbox,
        epoch: Instant,
        on_fatal: impl Fn(String) + Send + 'static,
    ) {
        let me = self.clone();
        let r = std::thread::Builder::new()
            .name("rc-capture".into())
            .spawn(move || me.run(platform, outbox, epoch, on_fatal));
        if let Err(e) = r {
            tracing::error!("capture thread failed to start: {e}");
        }
    }

    fn run(&self, platform: Platform, outbox: Outbox, epoch: Instant, on_fatal: impl Fn(String)) {
        rc_media::prioritize_current_thread();
        let mut cap: Option<Box<dyn Capturer>> = None;
        let mut enc: Option<Box<dyn VideoEncoder>> = None;
        let mut enc_size = (0, 0);
        let mut enc_bitrate = 0;
        let mut enc_name = "";
        let mut fps = 30;
        let mut seq = 0u32;
        let mut failures = 0u32;
        let mut unchanged_since: Option<Instant> = None;
        let mut startup = Some(Startup::new());
        let mut warm: Option<WarmEncoder> = None;
        let mut last_frame: Option<Instant> = None;
        loop {
            // Wait for room in the window.
            let (reconfigure, display, quality, max_fps, bitrate) = {
                let mut s = self.state.lock();
                loop {
                    if s.stop {
                        return;
                    }
                    if !s.probing && s.base.is_some_and(|(_, at)| at.elapsed() > BASE_STALE) {
                        s.probing = true;
                    }
                    let w = self.current_window(&s);
                    s.stats.window_frames = w.frames;
                    s.stats.window_bytes = w.bytes.unwrap_or(0);
                    if s.may_send(w) {
                        break;
                    }
                    if s.in_flight
                        .front()
                        .is_some_and(|f| f.sent.elapsed() > ACK_TIMEOUT)
                    {
                        tracing::debug!("frame acks timed out, resetting the window");
                        s.in_flight.clear();
                        s.in_flight_bytes = 0;
                        s.want_key = true;
                        break;
                    }
                    if s.blocked_since.is_none() && s.byte_limited(w) {
                        s.blocked_since = Some(Instant::now());
                    }
                    self.cv.wait_for(&mut s, Duration::from_millis(50));
                }
                if let Some(since) = s.blocked_since.take() {
                    s.blocked += since.elapsed();
                }
                let r = (s.reconfigure, s.display, s.quality, s.max_fps, s.bitrate);
                s.reconfigure = false;
                r
            };

            if reconfigure || cap.is_none() {
                let p = preset(quality);
                fps = target_fps(p.fps, max_fps, (platform.refresh_rate)(display));
                {
                    let mut s = self.state.lock();
                    s.fps = fps;
                    s.stats.fps = fps;
                    s.bitrate = s.bitrate.min(max_bitrate(quality, fps));
                }
                cap = None;
                enc = None;
                let size = (platform.displays)()
                    .ok()
                    .and_then(|ds| ds.into_iter().find(|d| d.id == display))
                    .map(|d| (d.width, d.height));
                let opts = CaptureOptions {
                    display,
                    max_width: capture_width(p.max_width, size),
                    fps,
                    show_cursor: false,
                };
                warm = size.and_then(|(w, h)| {
                    let (width, height) = expected_size(w, h, opts.max_width);
                    WarmEncoder::start(
                        &platform,
                        EncoderConfig {
                            width,
                            height,
                            fps,
                            bitrate_bps: bitrate,
                            hardware: hardware_allowed(),
                        },
                    )
                });
                let opening = Instant::now();
                match (platform.open_capturer)(&opts) {
                    Ok(c) => {
                        if let Some(st) = startup.as_mut() {
                            st.capture_open = opening.elapsed();
                        }
                        cap = Some(c);
                        failures = 0;
                        self.state.lock().want_key = true;
                    }
                    Err(MediaError::NoDisplay(id)) if id != 0 => {
                        tracing::info!(id, "display is gone, showing the primary display");
                        let mut s = self.state.lock();
                        s.display = 0;
                        s.reconfigure = true;
                        continue;
                    }
                    Err(e) if is_fatal(&e) => {
                        tracing::warn!("screen capture unavailable: {e}");
                        on_fatal(e.to_string());
                        return;
                    }
                    Err(e) => {
                        failures += 1;
                        if failures == 1 || failures.is_power_of_two() {
                            tracing::warn!("opening the screen capture failed: {e}");
                        }
                        self.state.lock().reconfigure = true;
                        self.sleep_unless_stopped(Duration::from_millis(
                            (250 * failures as u64).min(5000),
                        ));
                        continue;
                    }
                }
            }
            let Some(capturer) = cap.as_mut() else {
                continue;
            };
            if let Some(last) = last_frame
                && !self.pace(last)
            {
                return;
            }

            let frame_timeout = Duration::from_millis(100);
            let asked = Instant::now();
            let captured = match capturer.next(frame_timeout) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("capture failed: {e}");
                    cap = None;
                    self.state.lock().reconfigure = true;
                    self.sleep_unless_stopped(Duration::from_millis(200));
                    continue;
                }
            };
            let frame = match captured {
                Captured::Frame(f) => {
                    unchanged_since = None;
                    last_frame = Some(Instant::now());
                    if let Some(st) = startup.as_mut() {
                        st.first_capture.get_or_insert(st.at.elapsed());
                    }
                    f
                }
                Captured::Unchanged | Captured::Timeout => {
                    let mut s = self.state.lock();
                    if matches!(captured, Captured::Unchanged) {
                        s.stats.unchanged += 1;
                    }
                    let since = *unchanged_since.get_or_insert_with(Instant::now);
                    if s.want_key && since.elapsed() > KEY_REFRESH_AFTER {
                        // A static screen yields no frame to encode; reopening the capture delivers a fresh one.
                        s.reconfigure = true;
                        unchanged_since = None;
                    }
                    continue;
                }
            };

            if enc.is_none() || enc_size != (frame.width, frame.height) {
                let cfg = EncoderConfig {
                    width: frame.width,
                    height: frame.height,
                    fps,
                    bitrate_bps: bitrate,
                    hardware: hardware_allowed(),
                };
                let opening = Instant::now();
                let ready = warm
                    .take()
                    .and_then(|w| w.take((frame.width, frame.height)));
                let (opened, opened_bitrate) = match ready {
                    Some((e, b)) => (Ok(e), b),
                    None => ((platform.open_encoder)(&cfg), bitrate),
                };
                match opened {
                    Ok(e) => {
                        if let Some(st) = startup.as_mut() {
                            st.encoder_open = opening.elapsed();
                        }
                        if e.name() != enc_name {
                            enc_name = e.name();
                            if !outbox.video_blocking(Msg::EncoderInfo {
                                name: enc_name.to_string(),
                            }) {
                                return;
                            }
                        }
                        enc = Some(e);
                        enc_size = (frame.width, frame.height);
                        enc_bitrate = opened_bitrate;
                        let cfg_msg = Msg::VideoConfig {
                            display,
                            width: frame.width,
                            height: frame.height,
                            codec: Codec::H264,
                        };
                        if !outbox.video_blocking(cfg_msg) {
                            return;
                        }
                        self.state.lock().want_key = true;
                    }
                    Err(e) => {
                        tracing::warn!("opening the video encoder failed: {e}");
                        if is_fatal(&e) {
                            on_fatal(e.to_string());
                            return;
                        }
                        self.sleep_unless_stopped(Duration::from_secs(1));
                        continue;
                    }
                }
            }
            let Some(encoder) = enc.as_mut() else {
                continue;
            };
            if bitrate != enc_bitrate {
                encoder.set_bitrate(bitrate);
                enc_bitrate = bitrate;
            }
            let force_key = self.state.lock().want_key;
            let encode_start = Instant::now();
            let encoded = match encoder.encode(&frame, force_key) {
                Ok(Some(e)) => e,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!("encoding failed: {e}");
                    enc = None;
                    continue;
                }
            };
            // A hardware encoder that failed hands over to software within the session.
            if encoder.name() != enc_name {
                enc_name = encoder.name();
                if !outbox.video_blocking(Msg::EncoderInfo {
                    name: enc_name.to_string(),
                }) {
                    return;
                }
            }
            seq = seq.wrapping_add(1);
            if trace::on() {
                trace::mark(seq, Stage::Asked, asked);
                trace::mark(seq, Stage::Glass, frame.captured_at);
                trace::mark(seq, Stage::Captured, encode_start);
                trace::mark(seq, Stage::Encoded, Instant::now());
            }
            let ts_us = frame
                .captured_at
                .saturating_duration_since(epoch)
                .as_micros() as u64;
            {
                let mut s = self.state.lock();
                if encoded.key {
                    s.want_key = false;
                    s.stats.key_frames += 1;
                }
                let delivered_at_send = s.delivered;
                let clean = s.in_flight.is_empty();
                s.in_flight.push_back(InFlight {
                    seq,
                    sent: Instant::now(),
                    bytes: encoded.data.len(),
                    delivered_at_send,
                    clean,
                });
                s.in_flight_bytes += encoded.data.len();
                s.sent_bytes += encoded.data.len() as u64;
                s.stats.frames += 1;
                s.stats.max_in_flight = s.stats.max_in_flight.max(s.in_flight.len());
            }
            if let Some(st) = startup.take() {
                st.log();
            }
            if !outbox.video_blocking(Msg::VideoFrame {
                seq,
                key: encoded.key,
                ts_us,
                data: encoded.data,
            }) {
                return;
            }
        }
    }

    /// Waits until the next frame is due after one taken at `last`. False when stopped.
    fn pace(&self, last: Instant) -> bool {
        let mut s = self.state.lock();
        loop {
            if s.stop {
                return false;
            }
            let now = Instant::now();
            let interval = s.frame_interval(now);
            s.stats.paced = interval.is_some();
            match interval.map(|i| last + i).filter(|due| *due > now) {
                Some(due) => {
                    self.cv.wait_until(&mut s, due);
                }
                None => return true,
            }
        }
    }

    fn sleep_unless_stopped(&self, d: Duration) {
        let mut s = self.state.lock();
        if !s.stop {
            self.cv.wait_for(&mut s, d);
        }
    }
}

/// Where the time to the first frame of a session goes.
struct Startup {
    at: Instant,
    capture_open: Duration,
    first_capture: Option<Duration>,
    encoder_open: Duration,
}

impl Startup {
    fn new() -> Self {
        Self {
            at: Instant::now(),
            capture_open: Duration::ZERO,
            first_capture: None,
            encoder_open: Duration::ZERO,
        }
    }

    fn log(&self) {
        let ms = |d: Duration| (d.as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
        tracing::info!(
            total_ms = ms(self.at.elapsed()),
            capture_open_ms = ms(self.capture_open),
            first_capture_ms = ms(self.first_capture.unwrap_or_default()),
            encoder_open_ms = ms(self.encoder_open),
            "first video frame ready"
        );
    }
}

/// AIMD on frame acknowledgements: back off by 25% (towards the measured throughput) when frames take clearly
/// longer than the best recent delay or the byte limit keeps holding frames back; otherwise add ~8% when the encoder actually
/// uses the current rate.
pub(crate) struct Aimd {
    acked_bytes: u64,
    delays: Vec<Duration>,
    base: Option<(Duration, Instant)>,
    last: Instant,
}

impl Aimd {
    pub fn new() -> Self {
        Self {
            acked_bytes: 0,
            delays: Vec::new(),
            base: None,
            last: Instant::now(),
        }
    }

    /// `clean`: the frame was sent with nothing else in flight, so its delay is a queue-free base sample.
    pub fn on_ack(&mut self, bytes: usize, delay: Duration, clean: bool) {
        self.acked_bytes += bytes as u64;
        if self.delays.len() < 1024 {
            self.delays.push(delay);
        }
        if !clean {
            return;
        }
        let stale = self.base.is_none_or(|(_, at)| at.elapsed() > BASE_STALE);
        if stale || self.base.is_some_and(|(b, _)| delay < b) {
            self.base = Some((delay, Instant::now()));
        }
    }

    /// Returns the new bitrate. Call about twice a second.
    pub fn tick(&mut self, current: u32, max: u32, sent_bytes: u64, blocked: Duration) -> u32 {
        let elapsed = self.last.elapsed();
        self.last = Instant::now();
        self.decide(elapsed, current, max, sent_bytes, blocked)
    }

    /// One AIMD step over an interval of `elapsed`.
    fn decide(
        &mut self,
        elapsed: Duration,
        current: u32,
        max: u32,
        sent_bytes: u64,
        blocked: Duration,
    ) -> u32 {
        let secs = elapsed.max(Duration::from_millis(1)).as_secs_f64();
        let throughput = (self.acked_bytes as f64 * 8.0 / secs) as u32;
        let sent_rate = (sent_bytes as f64 * 8.0 / secs) as u32;
        let avg = if self.delays.is_empty() {
            None
        } else {
            Some(self.delays.iter().sum::<Duration>() / self.delays.len() as u32)
        };
        self.acked_bytes = 0;
        self.delays.clear();
        let base = self.base.map(|(b, _)| b).unwrap_or_default();
        let delay_limit = base + (base / 2).max(Duration::from_millis(40));
        let delayed = avg.is_some_and(|a| a > delay_limit);
        let starved = blocked.as_secs_f64() > secs * 0.3;
        let next = if delayed || starved {
            tracing::debug!(
                delayed,
                starved,
                avg_ms = avg.unwrap_or_default().as_secs_f64() * 1000.0,
                base_ms = base.as_secs_f64() * 1000.0,
                throughput,
                "video bitrate back-off"
            );
            let mut r = (current as f64 * 0.75) as u32;
            if throughput > 0 {
                r = r
                    .min((throughput as f64 * 0.9) as u32)
                    .max((current as f64 * 0.5) as u32);
            }
            r
        } else if sent_rate as f64 >= current as f64 * 0.6 {
            current.saturating_add((current / 12).max(250_000))
        } else {
            current
        };
        next.clamp(MIN_BITRATE, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_follow_the_spec() {
        assert_eq!(
            preset(Quality::Speed),
            Preset {
                max_width: 1600,
                fps: 240,
                max_bitrate: 8_000_000
            }
        );
        assert_eq!(
            preset(Quality::Balanced),
            Preset {
                max_width: 1920,
                fps: 240,
                max_bitrate: 16_000_000
            }
        );
        assert_eq!(
            preset(Quality::Quality),
            Preset {
                max_width: 3840,
                fps: 30,
                max_bitrate: 30_000_000
            }
        );
    }

    #[test]
    fn frame_rate_follows_display_preset_and_viewer() {
        let balanced = preset(Quality::Balanced).fps;
        let quality = preset(Quality::Quality).fps;
        assert_eq!(target_fps(balanced, 0, Some(120)), 120, "ProMotion");
        assert_eq!(target_fps(balanced, 0, Some(240)), 240);
        assert_eq!(target_fps(balanced, 0, Some(360)), 240, "capped");
        assert_eq!(target_fps(balanced, 0, None), 60, "unknown display");
        assert_eq!(target_fps(balanced, 0, Some(50)), 50);
        assert_eq!(target_fps(balanced, 60, Some(144)), 60, "viewer limit");
        assert_eq!(target_fps(balanced, 144, Some(120)), 120);
        assert_eq!(target_fps(quality, 0, Some(120)), 30);
        assert_eq!(target_fps(quality, 15, Some(120)), 15);
        assert_eq!(max_bitrate(Quality::Balanced, 60), 16_000_000);
        assert_eq!(max_bitrate(Quality::Balanced, 120), 24_000_000);
    }

    #[test]
    fn a_back_off_paces_high_frame_rates() {
        let p = Pipeline::new(1, Quality::Balanced, Arc::default());
        let now = Instant::now();
        p.state.lock().fps = 120;
        assert_eq!(p.state.lock().frame_interval(now), None);
        p.set_bitrate(8_000_000);
        assert_eq!(
            p.state.lock().frame_interval(now),
            None,
            "raising is no back-off"
        );
        p.set_bitrate(6_000_000);
        let interval = p.state.lock().frame_interval(Instant::now());
        assert_eq!(interval, Some(Duration::from_secs(1) / 60));
        assert_eq!(
            p.state
                .lock()
                .frame_interval(Instant::now() + HIGH_FPS_HOLD),
            None,
            "tried again later"
        );
        p.state.lock().fps = 60;
        assert_eq!(
            p.state.lock().frame_interval(Instant::now()),
            None,
            "60 fps is never paced"
        );
    }

    #[test]
    fn capture_never_exceeds_4k() {
        let q = preset(Quality::Quality).max_width;
        assert_eq!(capture_width(q, Some((3024, 1964))), 0, "MacBook native");
        assert_eq!(
            capture_width(q, Some((5120, 2880))),
            3840,
            "5K scales to 3840x2160"
        );
        assert_eq!(
            capture_width(q, Some((5120, 1440))),
            3840,
            "ultrawide: 3840x1080"
        );
        assert_eq!(
            capture_width(q, Some((2160, 3840))),
            1215,
            "portrait 4K: height 2160"
        );
        assert_eq!(capture_width(q, Some((3840, 2160))), 0);
        let b = preset(Quality::Balanced).max_width;
        assert_eq!(capture_width(b, Some((3024, 1964))), 1920);
        assert_eq!(capture_width(b, Some((1920, 1080))), 0);
        assert_eq!(capture_width(b, None), 1920);
        let (w, h) = crate::platform::scaled_size(2160, 3840, capture_width(q, Some((2160, 3840))));
        assert!(w <= 3840 && h <= 2160, "{w}x{h}");
    }

    #[test]
    fn window_follows_rtt_and_delivery_rate() {
        let ms = Duration::from_millis;
        assert_eq!(
            window(60, None, None, None),
            Window {
                frames: 3,
                bytes: None
            }
        );
        assert_eq!(
            window(60, Some(ms(1)), Some(ms(1)), None).frames,
            3,
            "LAN keeps the minimum"
        );
        assert_eq!(window(60, Some(ms(150)), Some(ms(150)), None).frames, 10);
        assert_eq!(window(30, Some(ms(150)), None, None).frames, 6);
        assert_eq!(window(60, Some(ms(400)), None, None).frames, 12, "capped");
        assert_eq!(window(120, Some(ms(90)), None, None).frames, 12);
        assert_eq!(
            window(120, Some(ms(150)), None, None).frames,
            19,
            "long paths keep 120 fps"
        );
        assert_eq!(
            window(120, Some(ms(400)), None, None).frames,
            24,
            "capped at 200 ms of frames"
        );
        assert_eq!(window(240, Some(ms(400)), None, None).frames, 48);
        // 4 Mbit/s and 100 ms base RTT: 1.5 x 50 KB
        assert_eq!(
            window(60, Some(ms(300)), Some(ms(100)), Some(4_000_000.0)).bytes,
            Some(75_000)
        );
    }

    #[test]
    fn byte_limit_bounds_the_queue_but_two_frames_may_always_fly() {
        let net = Arc::new(ChannelStats::default());
        net.set_rtt(Duration::from_millis(100), Duration::from_millis(100));
        let p = Pipeline::new(1, Quality::Balanced, net);
        let mut s = p.state.lock();
        s.rates.push_back((Instant::now(), 4_000_000.0));
        let w = p.current_window(&s);
        assert_eq!(
            w,
            Window {
                frames: 7,
                bytes: Some(75_000)
            }
        );
        assert!(s.may_send(w), "nothing in flight");
        for seq in 0..2 {
            s.in_flight.push_back(InFlight {
                seq,
                sent: Instant::now(),
                bytes: 200_000,
                delivered_at_send: 0,
                clean: false,
            });
        }
        s.in_flight_bytes = 400_000;
        assert!(!s.may_send(w), "big frames fill the byte budget");
        assert!(s.byte_limited(w), "counts as a stall for the bitrate");
        s.in_flight.pop_back();
        s.in_flight_bytes = 200_000;
        assert!(s.may_send(w), "a second frame may always follow");
        s.in_flight.clear();
        for seq in 0..6 {
            s.in_flight.push_back(InFlight {
                seq,
                sent: Instant::now(),
                bytes: 1_000,
                delivered_at_send: 0,
                clean: false,
            });
        }
        s.in_flight_bytes = 6_000;
        assert!(s.may_send(w));
        s.in_flight.push_back(InFlight {
            seq: 6,
            sent: Instant::now(),
            bytes: 1_000,
            delivered_at_send: 0,
            clean: false,
        });
        assert!(!s.may_send(w), "frame limit");
        assert!(
            !s.byte_limited(w),
            "waiting for acks of small frames is no reason to lower the bitrate"
        );
    }

    #[test]
    fn clean_frames_set_the_base_delay_and_a_stale_base_drains_the_window() {
        let p = Pipeline::new(1, Quality::Balanced, Arc::default());
        let sent = Instant::now() - Duration::from_millis(100);
        {
            let mut s = p.state.lock();
            s.in_flight.push_back(InFlight {
                seq: 1,
                sent,
                bytes: 1_000,
                delivered_at_send: 0,
                clean: true,
            });
            s.in_flight.push_back(InFlight {
                seq: 2,
                sent,
                bytes: 1_000,
                delivered_at_send: 0,
                clean: false,
            });
        }
        let (_, delay, clean) = p.ack(1).unwrap();
        assert!(clean && delay >= Duration::from_millis(100));
        let base = p.base_delay().unwrap();
        assert_eq!(base, delay);
        let (_, _, clean) = p.ack(2).unwrap();
        assert!(!clean);
        let mut s = p.state.lock();
        s.base = Some((base, Instant::now() - BASE_STALE - Duration::from_secs(1)));
        s.probing = true;
        s.in_flight.push_back(InFlight {
            seq: 3,
            sent,
            bytes: 1,
            delivered_at_send: 0,
            clean: false,
        });
        assert!(
            !s.may_send(Window {
                frames: 12,
                bytes: None
            }),
            "probing waits for an empty window"
        );
        s.in_flight.clear();
        assert!(s.may_send(Window {
            frames: 12,
            bytes: None
        }));
    }

    #[test]
    fn ack_is_cumulative_and_wraps() {
        let p = Pipeline::new(1, Quality::Balanced, Arc::default());
        {
            let mut s = p.state.lock();
            for seq in [u32::MAX - 1, u32::MAX, 0, 1] {
                s.in_flight.push_back(InFlight {
                    seq,
                    sent: Instant::now(),
                    bytes: 10,
                    delivered_at_send: 0,
                    clean: false,
                });
                s.in_flight_bytes += 10;
            }
        }
        assert!(p.ack(u32::MAX).is_some());
        assert_eq!(p.state.lock().in_flight.len(), 2);
        assert!(p.ack(1).is_some());
        assert!(p.state.lock().in_flight.is_empty());
        assert!(p.ack(5).is_none());
    }

    #[test]
    fn aimd_increases_when_clear_and_backs_off_when_delayed() {
        let half = Duration::from_millis(500);
        let mut a = Aimd::new();
        for _ in 0..30 {
            a.on_ack(10_000, Duration::from_millis(5), true);
        }
        // the encoder used 3 of 4 Mbps and frames came back quickly: add
        let up = a.decide(
            half,
            4_000_000,
            16_000_000,
            3_000_000 / 8 / 2,
            Duration::ZERO,
        );
        assert!(up > 4_000_000, "{up}");
        // little content: no reason to raise the rate
        let same = a.decide(half, up, 16_000_000, 100_000 / 8 / 2, Duration::ZERO);
        assert_eq!(same, up);
        // frames take far longer than the best recent delay: back off, but not below half
        for _ in 0..30 {
            a.on_ack(10_000, Duration::from_millis(200), false);
        }
        let down = a.decide(half, up, 16_000_000, 0, Duration::ZERO);
        assert!(down < up && down >= up / 2, "{down} {up}");
        // the window was full most of the interval: back off
        let starved = a.decide(half, down, 16_000_000, 0, Duration::from_millis(400));
        assert!(starved < down);
        let capped = a.decide(half, 15_900_000, 16_000_000, 10_000_000, Duration::ZERO);
        assert_eq!(capped, 16_000_000);
        let floor = a.decide(half, MIN_BITRATE, 16_000_000, 0, Duration::from_secs(5));
        assert_eq!(floor, MIN_BITRATE);
    }
}
