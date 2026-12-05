//! Captures the system sound for a few seconds and prints the level per 100 ms.
//!
//! `cargo run --release -p rc-media --example audio_probe [--play]`; `--play` plays a quiet system sound (afplay)
//! during the capture so there is something to hear.

use std::time::{Duration, Instant};

use rc_media::*;

fn main() -> Result<()> {
    let play = std::env::args().any(|a| a == "--play");
    let mut audio = open_audio_capturer()?;
    let mut player = None;
    let mut buf = Vec::new();
    let start = Instant::now();
    let mut peak_total = 0f32;
    let mut frames = 0usize;
    while start.elapsed() < Duration::from_secs(3) {
        if play && player.is_none() && start.elapsed() > Duration::from_millis(500) {
            player = std::process::Command::new("/usr/bin/afplay")
                .args(["-v", "0.05", "/System/Library/Sounds/Tink.aiff"])
                .spawn()
                .ok();
        }
        buf.clear();
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(100) {
            audio.read(&mut buf, Duration::from_millis(20))?;
        }
        let peak = buf.iter().fold(0f32, |m, s| m.max(s.abs()));
        let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len().max(1) as f32).sqrt();
        frames += buf.len() / 2;
        peak_total = peak_total.max(peak);
        println!("{:5.1} s  {:5} frames  peak {peak:.4}  rms {rms:.4}", start.elapsed().as_secs_f32(), buf.len() / 2);
    }
    if let Some(mut p) = player {
        let _ = p.wait();
    }
    let secs = start.elapsed().as_secs_f64();
    println!("{frames} stereo frames in {secs:.2} s = {:.0} Hz, peak {peak_total:.4}", frames as f64 / secs);
    if play && peak_total == 0.0 {
        return Err(MediaError::Other(anyhow::anyhow!("played a sound but captured silence")));
    }
    Ok(())
}
