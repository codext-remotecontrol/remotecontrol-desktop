//! Recording of a viewer session: the H.264 frames exactly as they arrive, muxed into MP4 on a writer thread
//! (no re-encoding, video only). When the stream's parameter sets change (another display, a new resolution, a
//! new encoder after a reconnect) the file is completed and the recording continues in `<name> (2).mp4`, ...

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::api::{SessionEvent, now_ms};
use crate::files;
use crate::mp4::{AvcConfig, Mp4Writer};

/// Frames waiting for the disk beyond this many bytes are dropped; the file continues at the next key frame.
const MAX_QUEUED: usize = 64 << 20;
const KEY_REQUEST_EVERY: Duration = Duration::from_secs(1);
const PROGRESS_EVERY: Duration = Duration::from_secs(1);
/// A host timestamp may run ahead of the arrival times by this much before arrival times are used instead.
const MAX_HOST_LEAD_US: u64 = 2_000_000;
/// Length of the last frame when the recording ends without a stop time.
const LAST_FRAME_US: u64 = 33_333;

pub(crate) type RecordingEvents = Arc<dyn Fn(SessionEvent) + Send + Sync>;

/// The default folder: Movies (macOS) / Videos, else Downloads, in a "RemoteControl" folder.
pub(crate) fn default_dir() -> PathBuf {
    dirs::video_dir()
        .unwrap_or_else(files::downloads_dir)
        .join("RemoteControl")
}

/// "RemoteControl - <host> - 2026-12-06 14.03", safe as a file name on every OS.
pub(crate) fn file_stem(host: &str, at: chrono::DateTime<chrono::Local>) -> String {
    let host = host.replace(['/', '\\'], "-");
    let host = host.trim();
    let host = if host.is_empty() { "Remote" } else { host };
    files::sanitize_name(&format!(
        "RemoteControl - {host} - {}",
        at.format("%Y-%m-%d %H.%M")
    ))
}

enum Job {
    Frame {
        key: bool,
        time_us: u64,
        data: Vec<u8>,
    },
    Stop {
        end_us: u64,
    },
}

/// One recording. Lives with the viewer session; feed it every frame that arrives.
pub(crate) struct Recorder {
    tx: Option<mpsc::Sender<Job>>,
    queued: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
    last_seq: Option<u32>,
    synced: bool,
    asked_key: Option<Instant>,
    timeline: Timeline,
}

impl Recorder {
    /// Starts recording into `dir`; the first file is created with the first key frame. The caller should
    /// request a key frame.
    pub(crate) fn start(dir: PathBuf, host: &str, events: RecordingEvents) -> Option<Self> {
        let writer = Writer {
            dir,
            stem: file_stem(host, chrono::Local::now()),
            first_stem: None,
            events: events.clone(),
            started_at: now_ms(),
            file: None,
            parts: 0,
            path: None,
            done_bytes: 0,
            done_us: 0,
            last_progress: Instant::now(),
        };
        writer.emit(true, None);
        let (tx, rx) = mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let q = queued.clone();
        let spawned = std::thread::Builder::new()
            .name("rc-recorder".into())
            .spawn(move || writer.run(rx, q));
        match spawned {
            Ok(thread) => Some(Self {
                tx: Some(tx),
                queued,
                thread: Some(thread),
                last_seq: None,
                synced: false,
                asked_key: Some(Instant::now()),
                timeline: Timeline::default(),
            }),
            Err(e) => {
                events(SessionEvent::Recording {
                    active: false,
                    path: None,
                    started_at: now_ms(),
                    duration_ms: 0,
                    bytes: 0,
                    error: Some(format!("could not start recording: {e}")),
                });
                None
            }
        }
    }

    /// Still taking frames (not stopped, no write error).
    pub(crate) fn is_active(&self) -> bool {
        self.tx.is_some() && self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// A video frame as it arrived. Returns true when a key frame should be requested: recording starts and,
    /// after a gap (lost frames, a slow disk), continues at a key frame.
    pub(crate) fn frame(&mut self, seq: u32, key: bool, ts_us: u64, data: &[u8]) -> bool {
        let Some(tx) = &self.tx else { return false };
        let follows = self.last_seq.is_some_and(|s| seq == s.wrapping_add(1));
        self.last_seq = Some(seq);
        if !key && !(self.synced && follows) {
            self.synced = false;
            return self.ask_key();
        }
        let time_us = self.timeline.map(ts_us, Instant::now());
        if self.queued.load(Ordering::Relaxed) + data.len() > MAX_QUEUED {
            self.synced = false;
            return self.ask_key();
        }
        self.queued.fetch_add(data.len(), Ordering::Relaxed);
        let job = Job::Frame {
            key,
            time_us,
            data: data.to_vec(),
        };
        if tx.send(job).is_err() {
            self.tx = None;
            return false;
        }
        self.synced = true;
        false
    }

    fn ask_key(&mut self) -> bool {
        if self
            .asked_key
            .is_some_and(|t| t.elapsed() < KEY_REQUEST_EVERY)
        {
            return false;
        }
        self.asked_key = Some(Instant::now());
        true
    }

    /// Ends the recording; the writer completes the file in the background and reports it.
    pub(crate) fn stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Stop {
                end_us: self.timeline.end(Instant::now()),
            });
        }
    }

    /// The writer thread, to wait for the file to be complete after [`Recorder::stop`].
    pub(crate) fn take_thread(&mut self) -> Option<JoinHandle<()>> {
        self.thread.take()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Maps host capture times to the recording's time line. Host time is used while it advances plausibly; across a
/// reconnect (a new host clock) or a jump, the arrival times on this computer fill in.
#[derive(Default)]
struct Timeline {
    /// Host time, arrival, recording time of the last frame.
    last: Option<(u64, Instant, u64)>,
}

impl Timeline {
    fn map(&mut self, ts_us: u64, now: Instant) -> u64 {
        let out = match self.last {
            None => 0,
            Some((ts, at, out)) => {
                let wall = now.saturating_duration_since(at).as_micros() as u64;
                let host = ts_us
                    .checked_sub(ts)
                    .filter(|&d| d > 0 && d <= wall + MAX_HOST_LEAD_US);
                out + host.unwrap_or(wall)
            }
        };
        self.last = Some((ts_us, now, out));
        out
    }

    /// The recording time `now`: the last frame stays on screen until then.
    fn end(&self, now: Instant) -> u64 {
        self.last.map_or(0, |(_, at, out)| {
            out + now.saturating_duration_since(at).as_micros() as u64
        })
    }
}

struct Segment {
    mp4: Mp4Writer<BufWriter<File>>,
    path: PathBuf,
    start_us: u64,
    last_us: u64,
}

struct Writer {
    dir: PathBuf,
    stem: String,
    /// Name of the first file without ".mp4"; later parts are "<first> (2).mp4", ...
    first_stem: Option<String>,
    events: RecordingEvents,
    started_at: u64,
    file: Option<Segment>,
    parts: u32,
    path: Option<PathBuf>,
    done_bytes: u64,
    done_us: u64,
    last_progress: Instant,
}

impl Writer {
    fn run(mut self, rx: mpsc::Receiver<Job>, queued: Arc<AtomicUsize>) {
        let mut end_us = None;
        for job in rx.iter() {
            match job {
                Job::Frame { key, time_us, data } => {
                    queued.fetch_sub(data.len(), Ordering::Relaxed);
                    if let Err(e) = self.frame(key, time_us, &data) {
                        tracing::warn!("recording failed: {e}");
                        let _ = self.close(time_us);
                        self.emit(false, Some(e));
                        return;
                    }
                }
                Job::Stop { end_us: end } => {
                    end_us = Some(end);
                    break;
                }
            }
        }
        let end =
            end_us.unwrap_or_else(|| self.file.as_ref().map_or(0, |f| f.last_us + LAST_FRAME_US));
        match self.close(end) {
            Ok(()) => self.emit(false, None),
            Err(e) => {
                tracing::warn!("recording could not be completed: {e}");
                self.emit(false, Some(e));
            }
        }
    }

    fn frame(&mut self, key: bool, time_us: u64, data: &[u8]) -> Result<(), String> {
        if key && let Some(config) = AvcConfig::from_annex_b(data) {
            if self
                .file
                .as_ref()
                .is_some_and(|f| *f.mp4.config() != config)
            {
                self.close(time_us)?;
            }
            if self.file.is_none() {
                self.open(config, time_us)?;
            }
        }
        let Some(f) = self.file.as_mut() else {
            return if key {
                Err("the video can't be recorded (no H.264 parameter sets)".into())
            } else {
                Ok(())
            };
        };
        f.mp4
            .write_frame(time_us.saturating_sub(f.start_us), key, data)
            .map_err(|e| format!("could not write {}: {e}", f.path.display()))?;
        f.last_us = time_us;
        if self.last_progress.elapsed() >= PROGRESS_EVERY {
            self.last_progress = Instant::now();
            self.emit(true, None);
        }
        Ok(())
    }

    fn open(&mut self, config: AvcConfig, time_us: u64) -> Result<(), String> {
        let fail = |e: std::io::Error| {
            format!(
                "could not create the recording in {}: {e}",
                self.dir.display()
            )
        };
        std::fs::create_dir_all(&self.dir).map_err(fail)?;
        let name = match &self.first_stem {
            None => format!("{}.mp4", self.stem),
            Some(first) => format!("{first} ({}).mp4", self.parts + 1),
        };
        let path = files::reserve_unique(&self.dir, &name).map_err(fail)?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(fail)?;
        let mp4 = Mp4Writer::new(BufWriter::with_capacity(1 << 20, file), config).map_err(fail)?;
        if self.first_stem.is_none() {
            self.first_stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        }
        self.parts += 1;
        tracing::info!(path = %path.display(), "recording to a new file");
        self.file = Some(Segment {
            mp4,
            path: path.clone(),
            start_us: time_us,
            last_us: time_us,
        });
        self.path = Some(path);
        self.emit(true, None);
        Ok(())
    }

    fn close(&mut self, end_us: u64) -> Result<(), String> {
        let Some(f) = self.file.take() else {
            return Ok(());
        };
        let path = f.path;
        let done = f
            .mp4
            .finish(end_us.saturating_sub(f.start_us))
            .and_then(|done| {
                let size = done.size;
                let duration = done.duration_us;
                done.out
                    .into_inner()
                    .map_err(|e| e.into_error())?
                    .sync_all()?;
                Ok((size, duration))
            })
            .map_err(|e| format!("could not complete {}: {e}", path.display()))?;
        self.done_bytes += done.0;
        self.done_us += done.1;
        Ok(())
    }

    fn emit(&self, active: bool, error: Option<String>) {
        let (bytes, us) = match &self.file {
            Some(f) => (f.mp4.size(), f.mp4.duration_us()),
            None => (0, 0),
        };
        (self.events)(SessionEvent::Recording {
            active,
            path: self.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            started_at: self.started_at,
            duration_ms: (self.done_us + us) / 1000,
            bytes: self.done_bytes + bytes,
            error,
        });
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use parking_lot::Mutex;

    use super::*;
    use crate::mp4::{self, tests::encode};

    #[test]
    fn names() {
        let at = chrono::Local
            .with_ymd_and_hms(2026, 12, 6, 14, 3, 9)
            .unwrap();
        assert_eq!(
            file_stem("Anna's MacBook", at),
            "RemoteControl - Anna's MacBook - 2026-12-06 14.03"
        );
        assert_eq!(
            file_stem("a/b\\c:d*e?", at),
            "RemoteControl - a-b-c_d_e_ - 2026-12-06 14.03"
        );
        assert_eq!(
            file_stem("  ", at),
            "RemoteControl - Remote - 2026-12-06 14.03"
        );
        assert!(default_dir().ends_with("RemoteControl"));
    }

    #[test]
    fn timeline_follows_the_host_clock_and_bridges_jumps() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut tl = Timeline::default();
        assert_eq!(tl.map(5_000_000, ms(0)), 0);
        // Host spacing wins over arrival jitter.
        assert_eq!(tl.map(5_033_000, ms(20)), 33_000);
        assert_eq!(tl.map(5_066_000, ms(70)), 66_000);
        // A new host clock (reconnect) goes back: the time since the last arrival is used.
        assert_eq!(tl.map(1_000, ms(3_070)), 3_066_000);
        // A host jump far beyond the arrival times as well.
        assert_eq!(tl.map(900_000_000, ms(3_100)), 3_096_000);
        assert_eq!(tl.map(900_040_000, ms(3_140)), 3_136_000);
        assert_eq!(tl.end(ms(4_140)), 4_136_000);
    }

    type Events = Arc<Mutex<Vec<SessionEvent>>>;

    fn recorder(dir: &std::path::Path) -> (Recorder, Events) {
        let events: Events = Arc::default();
        let sink = events.clone();
        let r = Recorder::start(
            dir.to_path_buf(),
            "Test Host",
            Arc::new(move |e| sink.lock().push(e)),
        )
        .unwrap();
        (r, events)
    }

    fn finish(mut r: Recorder) {
        r.stop();
        r.take_thread().unwrap().join().unwrap();
    }

    fn mp4_files(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        v.sort_by_key(|p| (p.as_os_str().len(), p.clone()));
        v
    }

    #[test]
    fn waits_for_a_key_frame_and_skips_to_the_next_one_after_a_gap() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, events) = recorder(dir.path());
        let frames = encode(192, 108, 10, &[0, 6]);
        // Joins in the middle of the stream: frames 1..2 are not key frames.
        assert!(
            !r.frame(1, false, 0, &frames[1].1),
            "asked right at the start already"
        );
        r.asked_key = None;
        assert!(r.frame(2, false, 33_000, &frames[2].1));
        assert!(!r.frame(3, false, 66_000, &frames[3].1), "rate limited");
        // Key frame 0 again (as if the host sent the requested one), then 4, 5; 7 is lost, 8..9 wait for a key.
        assert!(!r.frame(10, true, 100_000, &frames[0].1));
        assert!(!r.frame(11, false, 133_000, &frames[1].1));
        assert!(!r.frame(12, false, 166_000, &frames[2].1));
        r.asked_key = None;
        assert!(r.frame(14, false, 233_000, &frames[4].1));
        assert!(!r.frame(15, false, 266_000, &frames[5].1));
        assert!(!r.frame(16, true, 300_000, &frames[6].1));
        assert!(!r.frame(17, false, 333_000, &frames[7].1));
        assert!(r.is_active());
        finish(r);

        let files = mp4_files(dir.path());
        assert_eq!(files.len(), 1);
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("RemoteControl - Test Host - ") && name.ends_with(".mp4"),
            "{name}"
        );
        let info = mp4::probe(&std::fs::read(&files[0]).unwrap()).unwrap();
        assert_eq!(info.sizes.len(), 5);
        assert_eq!(info.sync, [1, 4]);
        assert_eq!((info.width, info.height), (192, 108));

        let events = events.lock();
        let SessionEvent::Recording { active, path, .. } = &events[0] else {
            panic!()
        };
        assert!(*active && path.is_none());
        let SessionEvent::Recording {
            active,
            path,
            error,
            bytes,
            ..
        } = events.last().unwrap()
        else {
            panic!()
        };
        assert!(!*active && error.is_none());
        assert_eq!(path.as_deref(), Some(files[0].to_string_lossy().as_ref()));
        assert_eq!(*bytes, std::fs::metadata(&files[0]).unwrap().len());
    }

    #[test]
    fn a_new_picture_size_continues_in_a_second_file() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, events) = recorder(dir.path());
        let small = encode(160, 128, 4, &[0]);
        let large = encode(256, 144, 4, &[0]);
        let mut seq = 0;
        let mut ts = 0;
        for (key, data) in small.iter().chain(&large) {
            seq += 1;
            ts += 40_000;
            r.frame(seq, *key, ts, data);
        }
        finish(r);

        let files = mp4_files(dir.path());
        assert_eq!(files.len(), 2, "{files:?}");
        let first = files[0].file_stem().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            files[1].file_name().unwrap().to_string_lossy(),
            format!("{first} (2).mp4")
        );
        for (file, size) in files.iter().zip([(160, 128), (256, 144)]) {
            let info = mp4::probe(&std::fs::read(file).unwrap()).unwrap();
            assert_eq!((info.width, info.height), size);
            assert_eq!(info.sizes.len(), 4);
            assert_eq!(info.sync, [1]);
        }
        // The first file lasts until the second one starts.
        let info = mp4::probe(&std::fs::read(&files[0]).unwrap()).unwrap();
        assert_eq!(info.duration, 4 * 40 * 90);

        let paths: Vec<String> = events
            .lock()
            .iter()
            .filter_map(|e| match e {
                SessionEvent::Recording { path: Some(p), .. } => Some(p.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            paths.first(),
            Some(&files[0].to_string_lossy().into_owned())
        );
        assert_eq!(paths.last(), Some(&files[1].to_string_lossy().into_owned()));
    }

    #[test]
    fn unusable_streams_and_folders_report_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, events) = recorder(dir.path());
        r.frame(1, true, 0, &[0, 0, 0, 1, 0x65, 0x88, 0x80]);
        let t = r.take_thread().unwrap();
        t.join().unwrap();
        assert!(!r.is_active());
        assert!(mp4_files(dir.path()).is_empty());
        assert!(matches!(
            events.lock().last(),
            Some(SessionEvent::Recording {
                active: false,
                error: Some(_),
                ..
            })
        ));

        let blocked = dir.path().join("file");
        std::fs::write(&blocked, b"x").unwrap();
        let (mut r, events) = recorder(&blocked.join("sub"));
        let frames = encode(160, 128, 1, &[0]);
        r.frame(1, true, 0, &frames[0].1);
        finish(r);
        let events = events.lock();
        let Some(SessionEvent::Recording { error: Some(e), .. }) = events.last() else {
            panic!("{events:?}")
        };
        assert!(e.contains("could not create"), "{e}");
    }
}
