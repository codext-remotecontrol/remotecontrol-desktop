//! Clipboard sync for one session side: polls the local clipboard every 500 ms and sends text changes; applies
//! text from the peer without echoing it back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use rc_proto::msg::{ClipboardData, Msg};

use crate::channel::Outbox;
use crate::platform::ClipboardAccess;

const POLL: Duration = Duration::from_millis(500);
/// Larger clipboard contents are not synced.
pub(crate) const MAX_TEXT: usize = 4 * 1024 * 1024;

pub(crate) struct ClipSync {
    clipboard: Arc<dyn ClipboardAccess>,
    /// What the local clipboard held when we last looked or wrote; guarded together with clipboard access so a
    /// poll never races with applying remote text.
    last: Mutex<Option<String>>,
    enabled: AtomicBool,
    stop: AtomicBool,
}

impl ClipSync {
    pub fn new(clipboard: Arc<dyn ClipboardAccess>, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            clipboard,
            last: Mutex::new(None),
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
    }

    /// Starts the poll thread. Existing clipboard content is not sent; only later changes are.
    pub fn spawn(self: &Arc<Self>, outbox: Outbox, on_sent: impl Fn() + Send + 'static) {
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("rc-clipboard".into())
            .spawn(move || {
                *me.last.lock() = me.clipboard.get_text();
                while !me.stop.load(Ordering::Relaxed) && !outbox.is_closed() {
                    std::thread::sleep(POLL);
                    let changed = {
                        let mut last = me.last.lock();
                        let cur = me.clipboard.get_text();
                        if cur != *last {
                            *last = cur.clone();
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

    /// Writes text from the peer into the local clipboard (blocking).
    pub fn apply_remote(&self, text: &str) -> bool {
        if !self.enabled() || text.len() > MAX_TEXT {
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
