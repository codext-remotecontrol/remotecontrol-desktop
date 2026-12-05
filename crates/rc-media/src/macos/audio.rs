//! System sound capture with ScreenCaptureKit (48 kHz stereo f32, this process's own sound excluded).
//!
//! SCK only captures audio as part of a display stream, so the stream also carries a 2x2 picture at 1 fps that we
//! drop. Needs the Screen Recording permission ("Screen & System Audio Recording").

use std::collections::VecDeque;
use std::ptr::null_mut;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsNonInterleaved,
};
use objc2_core_media::{CMAudioFormatDescriptionGetStreamBasicDescription, CMBlockBuffer, CMSampleBuffer, CMTime};
use objc2_foundation::NSArray;
use objc2_screen_capture_kit::{SCContentFilter, SCStream, SCStreamConfiguration, SCStreamOutputType};
use parking_lot::{Condvar, Mutex};

use super::capture::{StreamOutput, StreamSink, shareable_content, wait_completion};
use crate::*;

/// At most this much sound is buffered when nobody reads (older samples are dropped).
const MAX_BUFFERED: usize = AUDIO_SAMPLE_RATE as usize * AUDIO_CHANNELS as usize;

#[derive(Default)]
struct Buf {
    samples: VecDeque<f32>,
    error: Option<String>,
    dropped: u64,
}

#[derive(Default)]
struct AudioShared {
    buf: Mutex<Buf>,
    cond: Condvar,
}

/// Appends the samples of an audio sample buffer to `out` as interleaved stereo f32.
fn append_stereo(sample: &CMSampleBuffer, out: &mut VecDeque<f32>) -> Option<()> {
    let fmt = unsafe { sample.format_description() }?;
    let asbd: &AudioStreamBasicDescription =
        unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(&fmt).as_ref() }?;
    if asbd.mFormatFlags & kAudioFormatFlagIsFloat == 0 || asbd.mBitsPerChannel != 32 {
        return None;
    }
    let mut needed = 0usize;
    unsafe {
        sample.audio_buffer_list_with_retained_block_buffer(&mut needed, null_mut(), 0, None, None, 0, null_mut())
    };
    if needed == 0 {
        return None;
    }
    // u64 storage keeps the AudioBufferList properly aligned.
    let mut storage = vec![0u64; needed.div_ceil(8)];
    let list = storage.as_mut_ptr().cast::<AudioBufferList>();
    let mut block: *mut CMBlockBuffer = null_mut();
    let status = unsafe {
        sample.audio_buffer_list_with_retained_block_buffer(null_mut(), list, needed, None, None, 1, &mut block)
    };
    // SAFETY: on success CoreMedia returned a retained block buffer that owns the sample memory.
    let _block = (status == 0)
        .then(|| std::ptr::NonNull::new(block))
        .flatten()
        .map(|b| unsafe { objc2_core_foundation::CFRetained::from_raw(b) })?;
    let count = unsafe { (*list).mNumberBuffers } as usize;
    let buffers: &[AudioBuffer] =
        unsafe { std::slice::from_raw_parts(std::ptr::addr_of!((*list).mBuffers).cast::<AudioBuffer>(), count) };
    let floats = |b: &AudioBuffer| -> &[f32] {
        if b.mData.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(b.mData as *const f32, b.mDataByteSize as usize / 4) }
    };
    let channels = asbd.mChannelsPerFrame.max(1) as usize;
    if asbd.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0 {
        let left = floats(buffers.first()?);
        let right = buffers.get(1).map(floats).unwrap_or(left);
        for (l, r) in left.iter().zip(right) {
            out.extend([*l, *r]);
        }
    } else {
        for frame in floats(buffers.first()?).chunks_exact(channels) {
            out.extend([frame[0], *frame.get(1).unwrap_or(&frame[0])]);
        }
    }
    Some(())
}

impl StreamSink for AudioShared {
    fn on_sample(&self, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
        if kind != SCStreamOutputType::Audio || !unsafe { sample.is_valid() } {
            return;
        }
        let mut buf = self.buf.lock();
        append_stereo(sample, &mut buf.samples);
        let excess = buf.samples.len().saturating_sub(MAX_BUFFERED) & !1;
        if excess > 0 {
            buf.samples.drain(..excess);
            buf.dropped += excess as u64 / 2;
        }
        drop(buf);
        self.cond.notify_all();
    }

    fn on_stop(&self, error: String) {
        self.buf.lock().error = Some(error);
        self.cond.notify_all();
    }
}

pub struct SckAudio {
    stream: Retained<SCStream>,
    _output: Retained<StreamOutput>,
    _queue: DispatchRetained<DispatchQueue>,
    shared: Arc<AudioShared>,
}

// SAFETY: SCStream is thread-safe; the rest are thread-safe dispatch objects or our own synchronized data.
unsafe impl Send for SckAudio {}

impl SckAudio {
    pub fn new() -> Result<Self> {
        let content = shareable_content()?;
        let displays = unsafe { content.displays() };
        let main = objc2_core_graphics::CGMainDisplayID();
        let display = displays
            .iter()
            .find(|d| unsafe { d.displayID() } == main)
            .or_else(|| displays.firstObject())
            .ok_or(MediaError::NoDisplay(main))?;
        let filter = unsafe {
            SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::new())
        };
        let config = unsafe { SCStreamConfiguration::new() };
        unsafe {
            config.setWidth(2);
            config.setHeight(2);
            config.setMinimumFrameInterval(CMTime::new(1, 1));
            config.setQueueDepth(3);
            config.setShowsCursor(false);
            config.setCapturesAudio(true);
            config.setSampleRate(AUDIO_SAMPLE_RATE as isize);
            config.setChannelCount(AUDIO_CHANNELS as isize);
            config.setExcludesCurrentProcessAudio(true);
        }
        let shared = Arc::new(AudioShared::default());
        let output = StreamOutput::new(shared.clone());
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            )
        };
        let queue = DispatchQueue::new("de.codext.remotecontrol.audio", None);
        for kind in [SCStreamOutputType::Audio, SCStreamOutputType::Screen] {
            unsafe {
                stream.addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    kind,
                    Some(&queue),
                )
            }
            .map_err(|e| MediaError::Other(anyhow::anyhow!("addStreamOutput: {}", e.localizedDescription())))?;
        }
        wait_completion("start audio capture", |h| unsafe { stream.startCaptureWithCompletionHandler(Some(h)) })?;
        Ok(Self { stream, _output: output, _queue: queue, shared })
    }

    /// Stereo frames dropped because nobody read them in time.
    pub fn dropped_frames(&self) -> u64 {
        self.shared.buf.lock().dropped
    }
}

impl Drop for SckAudio {
    fn drop(&mut self) {
        if self.shared.buf.lock().error.is_none() {
            let stream = &self.stream;
            let _ =
                wait_completion("stop audio capture", |h| unsafe { stream.stopCaptureWithCompletionHandler(Some(h)) });
        }
    }
}

impl AudioCapturer for SckAudio {
    fn read(&mut self, out: &mut Vec<f32>, timeout: Duration) -> Result<usize> {
        let deadline = Instant::now() + timeout;
        let mut buf = self.shared.buf.lock();
        while buf.samples.is_empty() {
            if let Some(e) = &buf.error {
                return Err(MediaError::Other(anyhow::anyhow!("audio capture stopped: {e}")));
            }
            if self.shared.cond.wait_until(&mut buf, deadline).timed_out() {
                break;
            }
        }
        let n = buf.samples.len() & !1;
        out.extend(buf.samples.drain(..n));
        Ok(n / 2)
    }
}

// The C layout `append_stereo` relies on.
const _: () = assert!(std::mem::size_of::<AudioBuffer>() == 16 && std::mem::align_of::<AudioBufferList>() <= 8);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_system_audio_when_permitted() {
        if permission(PermissionKind::ScreenRecording) != PermissionState::Granted {
            eprintln!("skipped: no screen recording permission");
            return;
        }
        let mut audio = match SckAudio::new() {
            Ok(a) => a,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let mut out = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1500) {
            audio.read(&mut out, Duration::from_millis(100)).unwrap();
        }
        let secs = out.len() as f64 / 2.0 / AUDIO_SAMPLE_RATE as f64;
        eprintln!("{:.2} s of audio in 1.5 s, peak {:.3}", secs, out.iter().fold(0f32, |m, s| m.max(s.abs())));
        assert_eq!(out.len() % 2, 0);
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 4.0));
        // macOS may deliver nothing while the system is silent; when it delivers, it is real time.
        assert!(secs < 2.0);
    }
}
