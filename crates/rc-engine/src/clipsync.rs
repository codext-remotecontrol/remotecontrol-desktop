//! Clipboard sync for one session side. One thread per session polls the local clipboard every 500 ms and sends
//! changes (text, or PNG images when there is no text), and writes content from the peer as soon as it arrives
//! (latest wins), without echoing it back.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use rc_proto::msg::{ClipboardData, Msg};

use crate::api::ClipboardKind;
use crate::channel::Outbox;
use crate::platform::ClipboardAccess;

const POLL: Duration = Duration::from_millis(500);
/// Larger clipboard contents are not synced.
pub(crate) const MAX_TEXT: usize = 4 * 1024 * 1024;
pub(crate) const MAX_IMAGE: usize = 16 * 1024 * 1024;

fn fingerprint(d: &ClipboardData) -> u64 {
    let mut h = DefaultHasher::new();
    match d {
        ClipboardData::Text(t) => (0u8, t).hash(&mut h),
        ClipboardData::Image(png) => (1u8, png).hash(&mut h),
    }
    h.finish()
}

pub(crate) fn kind(d: &ClipboardData) -> ClipboardKind {
    match d {
        ClipboardData::Text(_) => ClipboardKind::Text,
        ClipboardData::Image(_) => ClipboardKind::Image,
    }
}

pub(crate) fn fits(d: &ClipboardData) -> bool {
    match d {
        ClipboardData::Text(t) => !t.is_empty() && t.len() <= MAX_TEXT,
        ClipboardData::Image(png) => !png.is_empty() && png.len() <= MAX_IMAGE,
    }
}

#[derive(Default)]
struct Seen {
    /// Change token of the clipboard when we last read or wrote it.
    token: Option<u64>,
    /// Fingerprint of the content we last saw or wrote.
    content: Option<u64>,
}

pub(crate) struct ClipSync {
    clipboard: Arc<dyn ClipboardAccess>,
    seen: Mutex<Seen>,
    /// Content from the peer waiting to be written.
    remote: Mutex<Option<ClipboardData>>,
    wake: Condvar,
    /// Content from the peer is not on the clipboard yet.
    writing: AtomicBool,
    written: Condvar,
    enabled: AtomicBool,
    stop: AtomicBool,
}

impl ClipSync {
    pub fn new(clipboard: Arc<dyn ClipboardAccess>, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            clipboard,
            seen: Mutex::new(Seen::default()),
            remote: Mutex::new(None),
            wake: Condvar::new(),
            writing: AtomicBool::new(false),
            written: Condvar::new(),
            enabled: AtomicBool::new(enabled),
            stop: AtomicBool::new(false),
        })
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.notify_all();
        self.written.notify_all();
    }

    /// Queues content from the peer; it replaces older content that was not written yet.
    pub fn push_remote(&self, data: ClipboardData) {
        if !self.enabled() || !fits(&data) {
            return;
        }
        let mut remote = self.remote.lock();
        *remote = Some(data);
        self.writing.store(true, Ordering::Relaxed);
        self.wake.notify_all();
    }

    /// Keys pressed after the peer sent its clipboard may paste it, so they wait until it is there.
    pub fn wait_written(&self, at_most: Duration) {
        if !self.writing.load(Ordering::Relaxed) {
            return;
        }
        let until = Instant::now() + at_most;
        let mut remote = self.remote.lock();
        while self.writing.load(Ordering::Relaxed) && !self.stop.load(Ordering::Relaxed) {
            if self.written.wait_until(&mut remote, until).timed_out() {
                return;
            }
        }
    }

    fn read(&self) -> Option<ClipboardData> {
        match self.clipboard.get_text() {
            Some(t) if !t.is_empty() => Some(ClipboardData::Text(t)),
            _ => self.clipboard.get_image_png().map(ClipboardData::Image),
        }
    }

    /// Starts the sync thread. Existing clipboard content is not sent; only later changes are.
    pub fn spawn(
        self: &Arc<Self>,
        outbox: Outbox,
        on_sent: impl Fn(ClipboardKind) + Send + 'static,
        on_received: impl Fn(ClipboardKind) + Send + 'static,
    ) {
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("rc-clipboard".into())
            .spawn(move || {
                {
                    let mut seen = me.seen.lock();
                    seen.token = me.clipboard.change_token();
                    seen.content = me.read().as_ref().map(fingerprint);
                }
                loop {
                    let remote = {
                        let mut r = me.remote.lock();
                        if r.is_none() && !me.stop.load(Ordering::Relaxed) {
                            me.wake.wait_for(&mut r, POLL);
                        }
                        r.take()
                    };
                    if me.stop.load(Ordering::Relaxed) || outbox.is_closed() {
                        return;
                    }
                    if let Some(data) = remote {
                        let ok = me.write(&data);
                        {
                            let remote = me.remote.lock();
                            me.writing.store(remote.is_some(), Ordering::Relaxed);
                            me.written.notify_all();
                        }
                        if ok {
                            on_received(kind(&data));
                        }
                        continue;
                    }
                    let changed = {
                        let mut seen = me.seen.lock();
                        let token = me.clipboard.change_token();
                        if token.is_some() && token == seen.token {
                            None
                        } else {
                            seen.token = token;
                            let cur = me.read();
                            let fp = cur.as_ref().map(fingerprint);
                            if fp != seen.content {
                                seen.content = fp;
                                cur
                            } else {
                                None
                            }
                        }
                    };
                    let Some(data) = changed else { continue };
                    if !me.enabled() || !fits(&data) {
                        continue;
                    }
                    let k = kind(&data);
                    let msg = Msg::Clipboard(data);
                    let sent = match k {
                        ClipboardKind::Text => outbox.send_blocking(msg),
                        ClipboardKind::Image => outbox.bulk_blocking(msg),
                    };
                    if !sent {
                        return;
                    }
                    on_sent(k);
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("clipboard thread failed to start: {e}");
        }
    }

    fn write(&self, data: &ClipboardData) -> bool {
        if !self.enabled() {
            return false;
        }
        let mut seen = self.seen.lock();
        let r = match data {
            ClipboardData::Text(t) => self.clipboard.set_text(t),
            ClipboardData::Image(png) => self.clipboard.set_image_png(png),
        };
        match r {
            Ok(()) => {
                seen.token = self.clipboard.change_token();
                seen.content = Some(match data {
                    // Read back: the OS may re-encode images, so compare what is really there.
                    ClipboardData::Image(_) => self
                        .read()
                        .as_ref()
                        .map(fingerprint)
                        .unwrap_or_else(|| fingerprint(data)),
                    ClipboardData::Text(_) => fingerprint(data),
                });
                true
            }
            Err(e) => {
                tracing::warn!("setting the clipboard failed: {e}");
                false
            }
        }
    }
}
