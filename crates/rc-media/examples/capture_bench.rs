//! Measures the host video pipeline on this machine: capture -> convert -> encode.
//!
//! `cargo run --release -p rc-media --example capture_bench [seconds]`
//!
//! 1. Live: captures the main display for `seconds` (default 5) per size and encoder and encodes every new frame.
//!    How many frames arrive depends on what changes on screen.
//! 2. Throughput: encodes 240 frames of real screen content scrolled by 4 px per frame (every frame changes), so the
//!    encoder numbers don't depend on screen activity. Uses a synthetic picture when capture isn't allowed.

use std::time::{Duration, Instant};

use rc_media::color::{self, I420};
use rc_media::openh264_codec::OpenH264Encoder;
use rc_media::*;

#[derive(Default)]
struct Stat(Vec<f64>);

impl Stat {
    fn push(&mut self, d: Duration) {
        self.0.push(d.as_secs_f64() * 1000.0);
    }
    fn mean(&self) -> f64 {
        if self.0.is_empty() { 0.0 } else { self.0.iter().sum::<f64>() / self.0.len() as f64 }
    }
    fn pct(&self, p: f64) -> f64 {
        if self.0.is_empty() {
            return 0.0;
        }
        let mut v = self.0.clone();
        v.sort_by(|a, b| a.total_cmp(b));
        v[((v.len() - 1) as f64 * p).round() as usize]
    }
    fn show(&self) -> String {
        format!("{:6.2} ({:5.2}/{:5.2})", self.mean(), self.pct(0.5), self.pct(0.95))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Enc {
    VideoToolbox { gpu: bool },
    OpenH264,
}

impl Enc {
    fn label(self) -> &'static str {
        match self {
            Enc::VideoToolbox { gpu: false } => "videotoolbox",
            Enc::VideoToolbox { gpu: true } => "videotoolbox (gpu)",
            Enc::OpenH264 => "openh264",
        }
    }
}

enum Encoder {
    #[cfg(target_os = "macos")]
    Vt(Box<rc_media::macos::VtEncoder>),
    Sw(Box<(OpenH264Encoder, I420)>),
}

impl Encoder {
    fn open(kind: Enc, w: u32, h: u32, fps: u32) -> Result<Self> {
        let bitrate = ((w * h) as f64 * fps as f64 * 0.08) as u32;
        let cfg = EncoderConfig {
            width: w,
            height: h,
            fps,
            bitrate_bps: bitrate.clamp(2_000_000, 40_000_000),
            hardware: true,
        };
        match kind {
            #[cfg(target_os = "macos")]
            Enc::VideoToolbox { gpu } => {
                let mut e = rc_media::macos::VtEncoder::new(&cfg)?;
                e.set_gpu_convert(gpu);
                Ok(Self::Vt(Box::new(e)))
            }
            #[cfg(not(target_os = "macos"))]
            Enc::VideoToolbox { .. } => Err(MediaError::Unsupported("videotoolbox")),
            Enc::OpenH264 => Ok(Self::Sw(Box::new((OpenH264Encoder::new(&cfg)?, I420::default())))),
        }
    }

    /// Returns (convert time, encode time, output).
    fn encode(&mut self, f: &FrameRef<'_>, key: bool) -> Result<(Duration, Duration, Option<EncodedFrame>)> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Vt(e) => {
                let t = Instant::now();
                let out = e.encode(f, key)?;
                let total = t.elapsed();
                Ok((e.last_convert_time(), total.saturating_sub(e.last_convert_time()), out))
            }
            Self::Sw(sw) => {
                let (e, yuv) = &mut **sw;
                let t = Instant::now();
                color::bgra_to_i420(f.bgra, f.stride, f.width & !1, f.height & !1, yuv)?;
                let convert = t.elapsed();
                let t = Instant::now();
                let out = e.encode_i420(yuv, key)?;
                Ok((convert, t.elapsed(), out))
            }
        }
    }
}

#[derive(Default)]
struct Run {
    capture: Stat,
    age: Stat,
    convert: Stat,
    encode: Stat,
    total: Stat,
    bytes: Vec<usize>,
    key_bytes: Vec<usize>,
    unchanged: u32,
    timeouts: u32,
}

impl Run {
    fn add(&mut self, convert: Duration, encode: Duration, out: Option<EncodedFrame>) {
        self.convert.push(convert);
        self.encode.push(encode);
        if let Some(o) = out {
            if o.key { self.key_bytes.push(o.data.len()) } else { self.bytes.push(o.data.len()) }
        }
    }

    fn kb(v: &[usize]) -> f64 {
        if v.is_empty() { 0.0 } else { v.iter().sum::<usize>() as f64 / v.len() as f64 / 1024.0 }
    }
}

const ENCODERS: [Enc; 3] = [Enc::VideoToolbox { gpu: false }, Enc::VideoToolbox { gpu: true }, Enc::OpenH264];

fn live(display: &DisplayInfo, max_width: u32, kind: Enc, secs: f64) -> Result<Option<(u32, u32, Vec<u8>)>> {
    let opts = CaptureOptions { display: display.id, max_width, fps: 60, show_cursor: false };
    let t = Instant::now();
    let mut cap = open_capturer(&opts)?;
    let open_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (w, h) = cap.size();
    let mut enc = Encoder::open(kind, w, h, 60)?;
    let mut run = Run::default();
    let mut frames = 0u32;
    let mut sample = None;
    let start = Instant::now();
    while start.elapsed().as_secs_f64() < secs {
        let t = Instant::now();
        match cap.next(Duration::from_millis(250))? {
            Captured::Frame(f) => {
                let got = Instant::now();
                run.capture.push(got - t);
                run.age.push(got.saturating_duration_since(f.captured_at));
                let (c, e, out) = enc.encode(&f, frames == 0)?;
                run.total.push(f.captured_at.elapsed());
                run.add(c, e, out);
                if sample.is_none() {
                    let mut buf = vec![0u8; (f.width * f.height * 4) as usize];
                    for y in 0..f.height as usize {
                        let row = f.width as usize * 4;
                        buf[y * row..(y + 1) * row].copy_from_slice(&f.bgra[y * f.stride..y * f.stride + row]);
                    }
                    sample = Some((f.width, f.height, buf));
                }
                frames += 1;
            }
            Captured::Unchanged => run.unchanged += 1,
            Captured::Timeout => run.timeouts += 1,
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    println!(
        "  {:>9}  {:<17} {:5} {:6.1}  {}  {:6.2}  {}  {}  {}  {:7.1} {:7.1}  (open {:.0} ms, {} unchanged, {} timeouts)",
        format!("{w}x{h}"),
        kind.label(),
        frames,
        frames as f64 / elapsed,
        run.capture.show(),
        run.age.mean(),
        run.convert.show(),
        run.encode.show(),
        run.total.show(),
        Run::kb(&run.bytes),
        Run::kb(&run.key_bytes),
        open_ms,
        run.unchanged,
        run.timeouts,
    );
    Ok(sample)
}

/// Encodes `n` frames of `base` scrolled by 4 px per frame.
fn throughput(base: &(u32, u32, Vec<u8>), kind: Enc, n: u32) -> Result<()> {
    let (w, h, ref px) = *base;
    let row = w as usize * 4;
    let mut frame = vec![0u8; px.len()];
    let mut enc = Encoder::open(kind, w, h, 60)?;
    let mut run = Run::default();
    let start = Instant::now();
    let mut busy = Duration::ZERO;
    for i in 0..n {
        let shift = (i as usize * 4) % h as usize;
        frame[..(h as usize - shift) * row].copy_from_slice(&px[shift * row..]);
        frame[(h as usize - shift) * row..].copy_from_slice(&px[..shift * row]);
        let f = FrameRef { width: w, height: h, stride: row, bgra: &frame, captured_at: Instant::now() };
        let (c, e, out) = enc.encode(&f, i == 0)?;
        busy += c + e;
        run.add(c, e, out);
    }
    let wall = start.elapsed().as_secs_f64();
    let avg_kb = Run::kb(&run.bytes);
    println!(
        "  {:>9}  {:<17} {}  {}  {:6.1} fps max  {:7.1} {:7.1}  ~{:.1} Mbit/s at 60 fps  (wall {:.2} s)",
        format!("{w}x{h}"),
        kind.label(),
        run.convert.show(),
        run.encode.show(),
        n as f64 / busy.as_secs_f64(),
        avg_kb,
        Run::kb(&run.key_bytes),
        avg_kb * 1024.0 * 8.0 * 60.0 / 1e6,
        wall,
    );
    Ok(())
}

fn synthetic(w: u32, h: u32) -> (u32, u32, Vec<u8>) {
    let mut buf = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            let text = (y / 6) % 4 == 0 && (x / 5 + y / 24) % 7 != 0 && x % 400 > 40;
            let v = if text { 30 } else { 235 - (y * 40 / h as usize) as u8 };
            buf[i..i + 4].copy_from_slice(&[v, v.saturating_sub((x % 97) as u8 / 4), v, 255]);
        }
    }
    (w, h, buf)
}

fn scale_to(base: &(u32, u32, Vec<u8>), max_width: u32) -> (u32, u32, Vec<u8>) {
    let (w, h, ref px) = *base;
    if w <= max_width {
        return base.clone();
    }
    let nw = max_width & !1;
    let nh = ((h as u64 * nw as u64 / w as u64) as u32) & !1;
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh as usize {
        for x in 0..nw as usize {
            let sx = x * w as usize / nw as usize;
            let sy = y * h as usize / nh as usize;
            let s = (sy * w as usize + sx) * 4;
            out[(y * nw as usize + x) * 4..][..4].copy_from_slice(&px[s..s + 4]);
        }
    }
    (nw, nh, out)
}

fn main() -> Result<()> {
    let secs: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let ds = displays()?;
    let d = ds.first().ok_or(MediaError::NoDisplay(0))?.clone();
    println!("device: {}", device_name());
    for d in &ds {
        println!(
            "display {}: {} {}x{} @{}x at ({}, {}){}",
            d.id,
            d.name,
            d.width,
            d.height,
            d.scale,
            d.x,
            d.y,
            if d.primary { " primary" } else { "" }
        );
    }
    let screen = permission(PermissionKind::ScreenRecording);
    println!("screen recording: {screen:?}, accessibility: {:?}", permission(PermissionKind::Accessibility));
    println!("times in ms: mean (p50/p95); sizes in KiB (P frames, key frames)");
    println!(
        "videotoolbox: convert = BGRA->NV12 on the CPU straight from the capture surface, (gpu) = VTPixelTransfer\n"
    );

    let mut base = None;
    if screen == PermissionState::Granted {
        println!("live capture, {secs} s each (fps = new frames delivered while encoding each)");
        println!(
            "  {:>9}  {:<17} {:>5} {:>6}  {:<21}  {:>6}  {:<21}  {:<21}  {:<21}  {:>7} {:>7}",
            "size",
            "encoder",
            "frames",
            "fps",
            "capture wait",
            "age",
            "convert",
            "encode",
            "capture->encoded",
            "P KiB",
            "key KiB"
        );
        for max_width in [0, 1920] {
            for kind in ENCODERS {
                match live(&d, max_width, kind, secs) {
                    Ok(Some(s)) if max_width == 0 && base.is_none() => base = Some(s),
                    Ok(_) => {}
                    Err(e) => println!("  {} max_width {max_width}: {e}", kind.label()),
                }
            }
        }
        println!();
    } else {
        println!("screen capture not allowed ({screen:?}); encoder benchmarks use a synthetic picture\n");
    }

    let native = base.unwrap_or_else(|| synthetic(d.width & !1, d.height & !1));
    println!("encoder throughput, 240 frames scrolled 4 px each (convert = BGRA->NV12/I420 on the CPU)");
    println!(
        "  {:>9}  {:<17} {:<21}  {:<21}  {:>14}  {:>7} {:>7}",
        "size", "encoder", "convert", "encode", "", "P KiB", "key KiB"
    );
    for pic in [native.clone(), scale_to(&native, 1920)] {
        for kind in [Enc::VideoToolbox { gpu: false }, Enc::OpenH264] {
            if let Err(e) = throughput(&pic, kind, 240) {
                println!("  {}x{} {}: {e}", pic.0, pic.1, kind.label());
            }
        }
    }
    Ok(())
}
