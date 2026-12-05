//! Test doubles: a moving test pattern instead of a screen, a pass-through "encoder", and an injector that records
//! what it was asked to do. Used by engine tests, `rc-cli --synthetic` and CI, where no real screen exists.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::*;

pub fn display() -> DisplayInfo {
    DisplayInfo {
        id: 1,
        name: "Synthetic".into(),
        width: 640,
        height: 360,
        scale: 1.0,
        x: 0,
        y: 0,
        primary: true,
    }
}

/// Draws a gradient with a moving bar at `fps`.
pub struct SyntheticCapturer {
    width: u32,
    height: u32,
    fps: u32,
    frame: u64,
    buf: Vec<u8>,
    next_at: Instant,
    /// When set, every other frame reports `Unchanged`.
    pub static_every_other: bool,
}

impl SyntheticCapturer {
    pub fn new(width: u32, height: u32, fps: u32) -> Self {
        Self {
            width,
            height,
            fps: fps.max(1),
            frame: 0,
            buf: vec![0; (width * height * 4) as usize],
            next_at: Instant::now(),
            static_every_other: false,
        }
    }

    fn draw(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        let bar = (self.frame as usize * 8) % w;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let on_bar = x >= bar && x < bar + 16;
                self.buf[i] = if on_bar { 255 } else { (x * 255 / w) as u8 };
                self.buf[i + 1] = if on_bar { 255 } else { (y * 255 / h) as u8 };
                self.buf[i + 2] = (self.frame % 255) as u8;
                self.buf[i + 3] = 255;
            }
        }
    }
}

impl Capturer for SyntheticCapturer {
    fn display(&self) -> u32 {
        1
    }

    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn next(&mut self, timeout: Duration) -> Result<Captured<'_>> {
        let now = Instant::now();
        if self.next_at > now {
            let wait = self.next_at - now;
            if wait > timeout {
                std::thread::sleep(timeout);
                return Ok(Captured::Timeout);
            }
            std::thread::sleep(wait);
        }
        self.next_at = Instant::now() + Duration::from_secs(1) / self.fps;
        self.frame += 1;
        if self.static_every_other && self.frame.is_multiple_of(2) {
            return Ok(Captured::Unchanged);
        }
        self.draw();
        Ok(Captured::Frame(FrameRef {
            width: self.width,
            height: self.height,
            stride: self.width as usize * 4,
            bgra: &self.buf,
            captured_at: Instant::now(),
        }))
    }
}

/// "Encodes" a frame as a tiny fake Annex B payload: start code, a marker byte (0x65 key / 0x41 delta), the frame
/// size and a checksum. Lets engine tests run the full pipeline without a codec.
pub struct PassthroughEncoder {
    pub bitrate: u32,
}

impl VideoEncoder for PassthroughEncoder {
    fn encode(&mut self, frame: &FrameRef<'_>, force_key: bool) -> Result<Option<EncodedFrame>> {
        let sum: u32 = frame.bgra.iter().step_by(97).map(|b| *b as u32).sum();
        let mut data = vec![0, 0, 0, 1, if force_key { 0x65 } else { 0x41 }];
        data.extend_from_slice(&frame.width.to_le_bytes());
        data.extend_from_slice(&frame.height.to_le_bytes());
        data.extend_from_slice(&sum.to_le_bytes());
        Ok(Some(EncodedFrame {
            data,
            key: force_key,
        }))
    }

    fn set_bitrate(&mut self, bps: u32) {
        self.bitrate = bps;
    }

    fn name(&self) -> &'static str {
        "passthrough"
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    Move { x: f32, y: f32 },
    Button { button: MouseButton, down: bool },
    Wheel { dx: f32, dy: f32 },
    Key { code: String, down: bool },
    Text(String),
    ReleaseAll,
    SecureAttention,
}

/// Records every call; clone the `events` handle to inspect them.
#[derive(Clone, Default)]
pub struct RecordingInjector {
    pub events: Arc<Mutex<Vec<InputEvent>>>,
}

impl InputInjector for RecordingInjector {
    fn mouse_move(&mut self, _display: &DisplayInfo, x: f32, y: f32) -> Result<()> {
        self.events.lock().push(InputEvent::Move { x, y });
        Ok(())
    }
    fn mouse_button(&mut self, button: MouseButton, down: bool) -> Result<()> {
        self.events.lock().push(InputEvent::Button { button, down });
        Ok(())
    }
    fn wheel(&mut self, dx: f32, dy: f32) -> Result<()> {
        self.events.lock().push(InputEvent::Wheel { dx, dy });
        Ok(())
    }
    fn key(&mut self, code: &str, down: bool) -> Result<()> {
        self.events.lock().push(InputEvent::Key {
            code: code.into(),
            down,
        });
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<()> {
        self.events.lock().push(InputEvent::Text(text.into()));
        Ok(())
    }
    fn release_all(&mut self) -> Result<()> {
        self.events.lock().push(InputEvent::ReleaseAll);
        Ok(())
    }
    fn secure_attention(&mut self) -> Result<()> {
        self.events.lock().push(InputEvent::SecureAttention);
        Ok(())
    }
}

/// A cursor that slowly circles the synthetic display.
#[derive(Default)]
pub struct SyntheticCursor {
    t: u32,
}

impl CursorTracker for SyntheticCursor {
    fn poll(&mut self) -> Result<CursorState> {
        self.t += 1;
        let a = self.t as f32 / 30.0;
        Ok(CursorState {
            x: (320.0 + a.cos() * 100.0) as i32,
            y: (180.0 + a.sin() * 100.0) as i32,
            visible: true,
            shape_id: 1,
        })
    }

    fn image(&mut self, id: u64) -> Result<Option<CursorImage>> {
        Ok((id == 1).then(|| CursorImage {
            id: 1,
            width: 2,
            height: 2,
            hot_x: 0,
            hot_y: 0,
            rgba: vec![
                0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255,
            ],
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_pipeline() {
        let mut cap = SyntheticCapturer::new(64, 36, 120);
        let mut enc = PassthroughEncoder { bitrate: 0 };
        let Captured::Frame(f) = cap.next(Duration::from_millis(100)).unwrap() else {
            panic!()
        };
        let e = enc.encode(&f, true).unwrap().unwrap();
        assert!(e.key);
        assert_eq!(&e.data[..5], &[0, 0, 0, 1, 0x65]);
    }
}
