//! Clipboard sync for one session side. One thread per session polls the local clipboard every 500 ms and sends
//! text changes, and writes text from the peer as soon as it arrives (latest wins), without echoing it back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use rc_proto::msg::{ClipboardData, Msg};

use crate::channel::Outbox;
use crate::platform::ClipboardAccess;

const POLL: Duration = Duration::from_millis(500);
/// Larger clipboard contents are not synced.
pub(crate) const MAX_TEXT: usize = 4 * 1024 * 1024;

pub(crate) struct ClipSync {
    clipboard: Arc<dyn ClipboardAccess>,
    /// What the local clipboard held when we last looked or wrote it.
    last: Mutex<Option<String>>,
    /// Text from the peer waiting to be written.
    remote: Mutex<Option<String>>,
    wake: Condvar,
    enabled: AtomicBool,
    stop: AtomicBool,
}

impl ClipSync {
    pub fn new(clipboard: Arc<dyn ClipboardAccess>, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            clipboard,
            last: Mutex::new(None),
            remote: Mutex::new(None),
            wake: Condvar::new(),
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
    }

    /// Queues text from the peer; it replaces older text that was not written yet.
    pub fn push_remote(&self, text: String) {
        if !self.enabled() || text.len() > MAX_TEXT {
            return;
        }
        *self.remote.lock() = Some(text);
        self.wake.notify_all();
    }

    /// Starts the sync thread. Existing clipboard content is not sent; only later changes are.
    pub fn spawn(
        self: &Arc<Self>,
        outbox: Outbox,
        on_sent: impl Fn() + Send + 'static,
        on_received: impl Fn() + Send + 'static,
    ) {
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("rc-clipboard".into())
            .spawn(move || {
                *me.last.lock() = me.clipboard.get_text();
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
                    if let Some(text) = remote {
                        if me.write(&text) {
                            on_received();
                        }
                        continue;
                    }
                    let changed = {
                        let mut last = me.last.lock();
                        let cur = me.clipboard.get_text();
                        if cur != *last {
                            last.clone_from(&cur);
                            cur
                        } else {
                            None
                        }
                    };
                    let Some(text) = changed else { continue };
                    if !me.enabled() || text.is_empty() || text.len() > MAX_TEXT {
                        continue;
                    }
                    if !outbox.send_blocking(Msg::Clipboard(ClipboardData::Text(text))) {
                        return;
                    }
                    on_sent();
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("clipboard thread failed to start: {e}");
        }
    }

    fn write(&self, text: &str) -> bool {
        if !self.enabled() {
            return false;
        }
        let mut last = self.last.lock();
        match self.clipboard.set_text(text) {
            Ok(()) => {
                *last = Some(text.to_string());
                true
            }
            Err(e) => {
                tracing::warn!("setting the clipboard failed: {e}");
                false
            }
        }
    }
}
