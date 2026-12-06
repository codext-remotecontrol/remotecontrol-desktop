//! Per-frame timestamps of the video stages, for the loopback latency bench (`examples/loopback.rs`, host and viewer
//! in one process). Off unless [`enable`]d; then every stage of every frame is recorded by sequence number.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use parking_lot::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    /// The capture thread asked the capturer for the next frame.
    Asked,
    /// The frame's capture timestamp (macOS: when it was on the host's glass).
    Glass,
    /// The capture thread has the frame.
    Captured,
    /// The encoder returned it.
    Encoded,
    /// Sealed and handed to the link's writer.
    Sent,
    /// The viewer session has it.
    Received,
    /// Decoded (native decoding) and handed to the video sink.
    Decoded,
}

static ON: AtomicBool = AtomicBool::new(false);
static MARKS: Mutex<Vec<(u32, Stage, Instant)>> = Mutex::new(Vec::new());

pub fn enable(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

pub(crate) fn mark(seq: u32, stage: Stage, at: Instant) {
    if on() {
        MARKS.lock().push((seq, stage, at));
    }
}

/// Everything recorded since the last call.
pub fn take() -> Vec<(u32, Stage, Instant)> {
    std::mem::take(&mut *MARKS.lock())
}
