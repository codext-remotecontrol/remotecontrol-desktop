//! Host audio: system sound -> Opus (48 kHz stereo, 20 ms frames, ~96 kbit/s) -> `AudioConfig` + `AudioFrame`.
//! Runs on its own thread only while the viewer asked for audio and has the audio permission.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rc_proto::msg::Msg;

use crate::channel::Outbox;
use crate::platform::Platform;

pub(crate) const SAMPLE_RATE: u32 = 48_000;
pub(crate) const CHANNELS: u8 = 2;
/// Samples per channel in one 20 ms frame.
const FRAME: usize = 960;
const BITRATE: i32 = 96_000;
/// Drop captured sound that piles up beyond this (the encoder fell behind).
const MAX_BUFFERED: usize = SAMPLE_RATE as usize / 2 * CHANNELS as usize;

/// A running audio stream; stops when dropped.
pub(crate) struct AudioStream {
    stop: Arc<AtomicBool>,
}

impl Drop for AudioStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn encoder() -> Result<opus::Encoder, opus::Error> {
    let mut enc = opus::Encoder::new(
        SAMPLE_RATE,
        opus::Channels::Stereo,
        opus::Application::LowDelay,
    )?;
    enc.set_bitrate(opus::Bitrate::Bits(BITRATE))?;
    Ok(enc)
}

/// Starts capturing and sending. `epoch` is the session's time origin (same as the video timestamps).
pub(crate) fn start(platform: &Platform, outbox: Outbox, epoch: Instant) -> AudioStream {
    let stop = Arc::new(AtomicBool::new(false));
    let open = platform.open_audio_capturer.clone();
    let flag = stop.clone();
    let spawned = std::thread::Builder::new()
        .name("rc-audio".into())
        .spawn(move || {
            let mut cap = match open() {
                Ok(c) => c,
                Err(e) => {
                    tracing::info!("no audio: {e}");
                    return;
                }
            };
            let mut enc = match encoder() {
                Ok(e) => e,
                Err(e) => {
                    tracing::warn!("opus encoder failed: {e}");
                    return;
                }
            };
            if !outbox.send_blocking(Msg::AudioConfig {
                sample_rate: SAMPLE_RATE,
                channels: CHANNELS,
            }) {
                return;
            }
            let mut pcm: Vec<f32> = Vec::with_capacity(FRAME * 8);
            let mut out = vec![0u8; 4000];
            let mut errors = 0u32;
            let mut last_us = 0;
            let per_frame_us = FRAME as u64 * 1_000_000 / SAMPLE_RATE as u64;
            while !flag.load(Ordering::Relaxed) && !outbox.is_closed() {
                if let Err(e) = cap.read(&mut pcm, Duration::from_millis(100)) {
                    errors += 1;
                    if errors == 1 || errors.is_power_of_two() {
                        tracing::warn!(errors, "audio capture failed: {e}");
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                if pcm.len() > MAX_BUFFERED {
                    let excess = pcm.len() - MAX_BUFFERED;
                    pcm.drain(..excess - excess % 2);
                }
                let step = FRAME * CHANNELS as usize;
                while pcm.len() >= step {
                    let n = match enc.encode_float(&pcm[..step], &mut out) {
                        Ok(n) => n,
                        Err(e) => {
                            tracing::warn!("opus encoding failed: {e}");
                            pcm.drain(..step);
                            continue;
                        }
                    };
                    pcm.drain(..step);
                    // The frame ended when the sound still buffered behind it was captured.
                    let behind =
                        (pcm.len() / CHANNELS as usize) as u64 * 1_000_000 / SAMPLE_RATE as u64;
                    let now_us = epoch.elapsed().as_micros() as u64;
                    // A thread that was held up stamped its last frame late: the next ones still come after it.
                    let ts_us = now_us.saturating_sub(behind + per_frame_us).max(last_us + 1);
                    last_us = ts_us;
                    // Late audio is useless: drop a frame rather than wait when the control lane is full.
                    let _ = outbox.try_send(Msg::AudioFrame {
                        ts_us,
                        opus: out[..n].to_vec(),
                    });
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("audio thread failed to start: {e}");
    }
    AudioStream { stop }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_frames_decode() {
        let mut enc = encoder().unwrap();
        let pcm: Vec<f32> = (0..FRAME * 2)
            .map(|i| ((i / 2) as f32 * 0.06).sin() * 0.3)
            .collect();
        let mut out = vec![0u8; 4000];
        let n = enc.encode_float(&pcm, &mut out).unwrap();
        assert!(n > 10 && n < 1500, "{n} bytes");
        let mut dec = opus::Decoder::new(SAMPLE_RATE, opus::Channels::Stereo).unwrap();
        let mut back = vec![0f32; FRAME * 2];
        assert_eq!(
            dec.decode_float(&out[..n], &mut back, false).unwrap(),
            FRAME
        );
    }
}
