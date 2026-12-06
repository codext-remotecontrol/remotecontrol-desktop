// Temporary CI probe: encodes screen-like frames with VideoToolbox. Args: width height frames force-key-list.
// Env: PAUSE_MS (sleep per frame), DECODE=1 (decode with OpenH264), BPS (bitrate).
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn now() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let s = d.as_secs() % 86400;
    format!("{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, d.subsec_millis())
}

fn screen_frame(w: u32, h: u32, t: u32) -> Vec<u8> {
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

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (w, h, n): (u32, u32, u32) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let force: Vec<u32> = a.get(4).map(|s| s.split(',').filter(|x| !x.is_empty()).map(|x| x.parse().unwrap()).collect()).unwrap_or_default();
    let pause = Duration::from_millis(std::env::var("PAUSE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
    let bps = std::env::var("BPS").ok().and_then(|v| v.parse().ok()).unwrap_or(8_000_000);
    println!("{} start", now());
    let cfg = rc_media::EncoderConfig { width: w, height: h, fps: 30, bitrate_bps: bps, hardware: true };
    let mut enc = rc_media::macos::VtEncoder::new(&cfg).expect("vt");
    let mut keys = Vec::new();
    let mut dec = std::env::var_os("DECODE").map(|_| rc_media::openh264_codec::OpenH264Decoder::new().unwrap());
    let t0 = Instant::now();
    for t in 0..n {
        let buf = screen_frame(w, h, t);
        let f = rc_media::FrameRef { width: w, height: h, stride: w as usize * 4, bgra: &buf, captured_at: Instant::now() };
        match rc_media::VideoEncoder::encode(&mut enc, &f, force.contains(&t)) {
            Ok(Some(o)) => {
                if o.key {
                    keys.push((t, o.data.len()));
                }
                if let Some(d) = dec.as_mut() {
                    let _ = rc_media::VideoDecoder::decode(d, &o.data);
                }
            }
            Ok(_) => {}
            Err(e) => println!("{} frame {t}: {e}", now()),
        }
        std::thread::sleep(pause);
    }
    println!("{} {w}x{h} {n} frames, forced {force:?}: key frames {keys:?} in {:?}; dropping", now(), t0.elapsed());
    drop(enc);
    std::thread::sleep(Duration::from_secs(2));
    println!("{} exit", now());
}
