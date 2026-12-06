// Temporary CI probe: encodes a moving block with VideoToolbox. Args: width height frames force-key-list.
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (w, h, n): (u32, u32, u32) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let force: Vec<u32> = a.get(4).map(|s| s.split(',').filter(|x| !x.is_empty()).map(|x| x.parse().unwrap()).collect()).unwrap_or_default();
    let cfg = rc_media::EncoderConfig { width: w, height: h, fps: 30, bitrate_bps: 8_000_000, hardware: true };
    let mut enc = rc_media::macos::VtEncoder::new(&cfg).expect("vt");
    let mut keys = Vec::new();
    let mut buf = vec![200u8; (w * h * 4) as usize];
    let t0 = Instant::now();
    for t in 0..n {
        let (bx, by) = ((t * 7) % (w - 64), (t * 3) % (h - 48));
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let on = x >= bx && x < bx + 64 && y >= by && y < by + 48;
                buf[i..i + 4].copy_from_slice(if on { &[40, 60, 230, 255] } else { &[200, 200, 200, 255] });
            }
        }
        let f = rc_media::FrameRef { width: w, height: h, stride: w as usize * 4, bgra: &buf, captured_at: Instant::now() };
        match rc_media::VideoEncoder::encode(&mut enc, &f, force.contains(&t)) {
            Ok(Some(o)) if o.key => keys.push(t),
            Ok(_) => {}
            Err(e) => println!("frame {t}: {e}"),
        }
    }
    println!("{w}x{h} {n} frames, forced {force:?}: key frames {keys:?} in {:?}", t0.elapsed());
}
