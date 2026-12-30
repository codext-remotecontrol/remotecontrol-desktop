//! Keeps this computer awake, also with its lid closed (docs/KEEP_AWAKE.md).
//!
//! Blocking idle sleep ends with the process. What closing the lid does is a setting of the system on macOS and
//! Windows that outlives us: a marker file, written first, holds what it was, so that a crash is repaired at the next
//! start and a setting someone else made is left alone.

#[cfg(target_os = "linux")]
#[path = "awake/linux.rs"]
mod imp;
#[cfg(target_os = "macos")]
#[path = "awake/macos.rs"]
mod imp;
#[cfg(target_os = "windows")]
#[path = "awake/windows.rs"]
mod imp;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::{Layout, Result, failed, store};

const MARKER: &str = "awake";
const CHECK_EVERY: Duration = Duration::from_secs(10);
/// On battery the computer may sleep from this charge on, before it dies with work open.
const LOW_BATTERY: u8 = 10;
const ENOUGH_BATTERY: u8 = 15;

/// What the system shows as the reason.
const REASON: &str = "Reachable through RemoteControl";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Off,
    On,
    /// Paused until the battery is charged.
    LowBattery,
    /// Awake, but closing the lid still puts it to sleep.
    LidSleeps,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub has_lid: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    Nothing,
    System,
    /// Someone is connected and needs a picture.
    Screen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Lid {
    /// Closing it does nothing.
    ignored: bool,
    /// What to go back to, as `<key> <values>`; empty when it goes back by itself.
    setting: String,
}

trait System {
    fn hold(&mut self, hold: Hold) -> Result<()>;
    /// `None` without a lid.
    fn lid(&mut self) -> Option<Lid>;
    fn ignore_lid(&mut self) -> Result<()>;
    /// `before` has one [`Lid::setting`] per line.
    fn restore_lid(&mut self, before: &str) -> Result<()>;
    /// Charge in percent while it runs on battery.
    fn on_battery(&mut self) -> Option<u8>;
}

struct Keeper<S> {
    system: S,
    marker: PathBuf,
    /// The service's marker: what it changed at the login screen is the app's to give back.
    others: Option<PathBuf>,
    low: bool,
}

impl<S: System> Keeper<S> {
    fn apply(&mut self, on: bool, in_use: bool) -> Status {
        let enough = if self.low {
            ENOUGH_BATTERY
        } else {
            LOW_BATTERY + 1
        };
        self.low = on
            && self
                .system
                .on_battery()
                .is_some_and(|charge| charge < enough);
        let awake = on && !self.low;
        let held = self.system.hold(match awake {
            false => Hold::Nothing,
            true if in_use => Hold::Screen,
            true => Hold::System,
        });
        let lid = self.system.lid();
        let lid_set = match &lid {
            Some(lid) if awake => self.take_lid(lid),
            None if awake => Ok(()),
            lid => self.give_back_lid(lid.as_ref().is_none_or(|l| l.ignored)),
        };
        let (state, error) = match (held, lid_set) {
            (Err(e), _) => (State::Failed, Some(e)),
            (_, Err(e)) if awake => (State::LidSleeps, Some(e)),
            (_, Err(e)) => (State::Failed, Some(e)),
            _ if self.low => (State::LowBattery, None),
            _ if on => (State::On, None),
            _ => (State::Off, None),
        };
        Status {
            state,
            has_lid: lid.is_some(),
            error: error.map(|e| e.to_string()),
        }
    }

    fn take_lid(&mut self, lid: &Lid) -> Result<()> {
        let mine = read(&self.marker);
        if lid.ignored {
            if mine.is_none()
                && let Some(theirs) = self.others.as_deref().and_then(read)
            {
                store::write_file(&self.marker, theirs.as_bytes(), 0o644)?;
            }
            return Ok(());
        }
        if lid.setting.is_empty() {
            return self.system.ignore_lid();
        }
        let had = mine.is_some();
        let before = remember(mine.unwrap_or_default(), &lid.setting);
        store::write_file(&self.marker, before.as_bytes(), 0o644)?;
        let done = self.system.ignore_lid();
        if done.is_err() && !had {
            let _ = std::fs::remove_file(&self.marker);
        }
        done
    }

    fn give_back_lid(&mut self, ignored: bool) -> Result<()> {
        let Some(before) = read(&self.marker) else {
            return Ok(());
        };
        // Windows has one setting per power plan, and the one in use may not be the only one we changed.
        if ignored || before.lines().count() > 1 {
            self.system.restore_lid(&before)?;
        }
        std::fs::remove_file(&self.marker)
            .map_err(|e| crate::Error::Io(self.marker.display().to_string(), e))
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Adds a setting unless its key is there already: that one is from before we changed it.
fn remember(mut before: String, setting: &str) -> String {
    let key = |line: &str| line.split(' ').next().map(str::to_string);
    if !before.lines().any(|l| key(l) == key(setting)) {
        before.push_str(setting);
        before.push('\n');
    }
    before
}

#[derive(Default)]
struct Want {
    on: bool,
    in_use: bool,
    /// Ends the thread; `true` leaves the lid as it is for the next process.
    stop: Option<bool>,
    changed: bool,
}

#[derive(Default)]
struct Shared {
    want: Mutex<Want>,
    wake: Condvar,
    status: Mutex<Status>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps the computer awake from a thread of its own until [`KeepAwake::stop`].
pub struct KeepAwake {
    shared: Arc<Shared>,
    marker: PathBuf,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl KeepAwake {
    /// For the app; `folder` keeps the marker. `changed` runs when the status is a different one.
    pub fn for_app(folder: &Path, on: bool, changed: impl Fn() + Send + 'static) -> Self {
        Self::start(folder.join(MARKER), Some(service_marker()), on, changed)
    }

    /// For the host at the login screen.
    pub fn for_service(on: bool) -> Self {
        Self::start(service_marker(), None, on, || {})
    }

    fn start(
        marker: PathBuf,
        others: Option<PathBuf>,
        on: bool,
        changed: impl Fn() + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        *lock(&shared.want) = Want {
            on,
            changed: true,
            ..Default::default()
        };
        let keeper = Keeper {
            system: imp::Os::default(),
            marker: marker.clone(),
            others,
            low: false,
        };
        let me = shared.clone();
        let thread = std::thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || run(&me, keeper, changed))
            .inspect_err(|e| tracing::error!("keep awake: {e}"))
            .ok();
        Self {
            shared,
            marker,
            thread: Mutex::new(thread),
        }
    }

    fn change(&self, f: impl FnOnce(&mut Want)) {
        let mut want = lock(&self.shared.want);
        f(&mut want);
        want.changed = true;
        self.shared.wake.notify_all();
    }

    pub fn set(&self, on: bool) {
        if lock(&self.shared.want).on != on {
            self.change(|w| w.on = on);
        }
    }

    /// Someone is connected: the screen stays on, too.
    pub fn set_in_use(&self, in_use: bool) {
        if lock(&self.shared.want).in_use != in_use {
            self.change(|w| w.in_use = in_use);
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    /// Asks for the administrator where changing what the lid does needs one, which is once per user of a MacBook.
    /// Blocks until answered. Call it before [`KeepAwake::set`].
    pub fn allow(&self, on: bool, prompt: &str) -> Result<()> {
        if !on && read(&self.marker).is_none() {
            return Ok(());
        }
        imp::allow(prompt)
    }

    /// `stay`: this process ends, but the computer has to stay awake for the one that follows.
    pub fn stop(&self, stay: bool) {
        self.change(|w| w.stop = Some(stay));
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
    }
}

fn run<S: System>(shared: &Shared, mut keeper: Keeper<S>, changed: impl Fn()) {
    loop {
        let (on, in_use, stop) = {
            let mut want = lock(&shared.want);
            if !want.changed {
                // Off: nothing can change by itself.
                let every = if want.on { CHECK_EVERY } else { Duration::MAX };
                let woken = shared.wake.wait_timeout(want, every);
                want = woken.unwrap_or_else(|e| e.into_inner()).0;
            }
            want.changed = false;
            (want.on, want.in_use, want.stop)
        };
        if let Some(stay) = stop {
            if !stay && let Some(e) = keeper.apply(false, false).error {
                tracing::warn!("closing the lid keeps doing nothing: {e}");
            }
            return;
        }
        let status = keeper.apply(on, in_use);
        let before = std::mem::replace(&mut *lock(&shared.status), status.clone());
        if before != status {
            if let Some(e) = &status.error {
                tracing::warn!("keep awake: {e}");
            }
            changed();
        }
    }
}

fn service_marker() -> PathBuf {
    Layout::system().base.join(MARKER)
}

/// The app or the service is removed: closing the lid does again what it did before.
pub(crate) fn release(folder: &Path) -> Result<()> {
    let status = Keeper {
        system: imp::Os::default(),
        marker: folder.join(MARKER),
        others: None,
        low: false,
    }
    .apply(false, false);
    status.error.map_or(Ok(()), |e| Err(failed(e)))
}

/// Run with administrator rights by [`KeepAwake::allow`].
pub(crate) fn install_permission(user: &str) -> Result<()> {
    let user: u32 = user.parse().map_err(|_| failed("unknown user"))?;
    imp::install_permission(user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        hold: Option<Hold>,
        lid: Option<Lid>,
        refuse: bool,
        restored: Vec<String>,
        battery: Option<u8>,
    }

    impl System for Fake {
        fn hold(&mut self, hold: Hold) -> Result<()> {
            self.hold = Some(hold);
            Ok(())
        }

        fn lid(&mut self) -> Option<Lid> {
            self.lid.clone()
        }

        fn ignore_lid(&mut self) -> Result<()> {
            if self.refuse {
                return Err(failed("refused"));
            }
            self.lid.as_mut().unwrap().ignored = true;
            Ok(())
        }

        fn restore_lid(&mut self, before: &str) -> Result<()> {
            if self.refuse {
                return Err(failed("refused"));
            }
            self.restored.push(before.to_string());
            self.lid.as_mut().unwrap().ignored = false;
            Ok(())
        }

        fn on_battery(&mut self) -> Option<u8> {
            self.battery
        }
    }

    fn laptop(dir: &Path) -> Keeper<Fake> {
        Keeper {
            system: Fake {
                lid: Some(Lid {
                    ignored: false,
                    setting: "plan-a 1 1".into(),
                }),
                ..Default::default()
            },
            marker: dir.join("awake"),
            others: Some(dir.join("service")),
            low: false,
        }
    }

    fn lid(k: &mut Keeper<Fake>) -> &mut Lid {
        k.system.lid.as_mut().unwrap()
    }

    #[test]
    fn turning_it_on_and_off_leaves_no_trace() {
        let dir = tempfile::tempdir().unwrap();
        let mut k = laptop(dir.path());
        assert_eq!(k.apply(false, false).state, State::Off);
        assert_eq!(k.apply(true, false).state, State::On);
        assert_eq!(k.system.hold, Some(Hold::System));
        assert!(lid(&mut k).ignored && k.marker.exists());
        k.apply(true, true);
        assert_eq!(k.system.hold, Some(Hold::Screen));
        assert_eq!(k.apply(false, true).state, State::Off);
        assert_eq!(k.system.hold, Some(Hold::Nothing));
        assert_eq!(k.system.restored, ["plan-a 1 1\n"]);
        assert!(!lid(&mut k).ignored && !k.marker.exists());
    }

    #[test]
    fn a_desktop_has_no_lid_to_care_about() {
        let dir = tempfile::tempdir().unwrap();
        let mut k = laptop(dir.path());
        k.system.lid = None;
        let status = k.apply(true, false);
        assert_eq!((status.state, status.has_lid), (State::On, false));
        assert!(!k.marker.exists());
    }

    #[test]
    fn a_crash_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let mut crashed = laptop(dir.path());
        crashed.apply(true, false);
        let mut k = laptop(dir.path());
        lid(&mut k).ignored = true;
        k.apply(false, false);
        assert_eq!(k.system.restored, ["plan-a 1 1\n"]);
        assert!(!k.marker.exists());
    }

    #[test]
    fn what_someone_else_set_stays() {
        let dir = tempfile::tempdir().unwrap();
        let mut k = laptop(dir.path());
        lid(&mut k).ignored = true;
        assert_eq!(k.apply(true, false).state, State::On);
        k.apply(false, false);
        assert!(lid(&mut k).ignored && k.system.restored.is_empty());

        // They let go of it while we still need it.
        lid(&mut k).ignored = false;
        k.apply(true, false);
        assert!(lid(&mut k).ignored && k.marker.exists());
    }

    #[test]
    fn what_the_service_changed_is_given_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("service"), "plan-a 1 1\n").unwrap();
        let mut k = laptop(dir.path());
        lid(&mut k).ignored = true;
        k.apply(true, false);
        k.apply(false, false);
        assert_eq!(k.system.restored, ["plan-a 1 1\n"]);
    }

    #[test]
    fn an_almost_empty_battery_wins() {
        let dir = tempfile::tempdir().unwrap();
        let mut k = laptop(dir.path());
        for (charge, state) in [
            (Some(50), State::On),
            (Some(11), State::On),
            (Some(10), State::LowBattery),
            (Some(14), State::LowBattery),
            (Some(15), State::On),
            (Some(10), State::LowBattery),
            (None, State::On),
        ] {
            k.system.battery = charge;
            assert_eq!(k.apply(true, false).state, state, "{charge:?}");
            assert_eq!(lid(&mut k).ignored, state == State::On);
        }
    }

    #[test]
    fn says_when_the_lid_is_out_of_reach() {
        let dir = tempfile::tempdir().unwrap();
        let mut k = laptop(dir.path());
        k.system.refuse = true;
        let status = k.apply(true, false);
        assert_eq!(status.state, State::LidSleeps);
        assert_eq!(k.system.hold, Some(Hold::System));
        assert!(status.error.is_some() && !k.marker.exists());

        k.system.refuse = false;
        k.apply(true, false);
        k.system.refuse = true;
        assert_eq!(k.apply(false, false).state, State::Failed);
        assert!(k.marker.exists(), "tried again at the next start");
    }

    #[test]
    fn every_power_plan_gets_its_own_setting_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut k = laptop(dir.path());
        k.apply(true, false);
        *lid(&mut k) = Lid {
            ignored: false,
            setting: "plan-b 2 3".into(),
        };
        k.apply(true, false);
        lid(&mut k).ignored = false;
        lid(&mut k).setting = "plan-a 0 0".into();
        k.apply(true, false);
        k.apply(false, false);
        assert_eq!(k.system.restored, ["plan-a 1 1\nplan-b 2 3\n"]);
    }
}
