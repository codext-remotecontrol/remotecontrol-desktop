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

#[cfg_attr(windows, allow(dead_code))]
const FOLLOWS_WITHIN: Duration = Duration::from_secs(60);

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
    /// `before` has one [`Lid::setting`] per line. What is not ours any more stays.
    fn restore_lid(&mut self, before: &str) -> Result<()>;
    /// Charge in percent while it runs on battery.
    fn on_battery(&mut self) -> Option<u8>;
    /// This process ends and another one follows: the computer stays awake for [`FOLLOWS_WITHIN`], and longer only
    /// if one came. `marker` is that of the app, `None` for the service.
    fn hand_over(&mut self, marker: Option<&Path>) -> Result<()>;
}

struct Keeper<S> {
    system: S,
    marker: PathBuf,
    low: bool,
}

impl<S: System> Keeper<S> {
    fn new(system: S, marker: PathBuf) -> Self {
        Self {
            system,
            marker,
            low: false,
        }
    }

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
            _ => self.give_back_lid(),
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
        if lid.ignored {
            return Ok(());
        }
        if !lid.setting.is_empty() {
            // Stays when this fails: the system may have changed it all the same, or do so a moment later.
            let before = remember(read(&self.marker).unwrap_or_default(), &lid.setting);
            store::write_file(&self.marker, before.as_bytes(), 0o644)?;
        }
        self.system.ignore_lid()
    }

    fn give_back_lid(&mut self) -> Result<()> {
        let Some(before) = read(&self.marker) else {
            return Ok(());
        };
        self.system.restore_lid(&before)?;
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
    /// For the app; `folder` keeps the marker. `changed` runs when the status is a different one. Call it before the
    /// app publishes its [`crate::Handoff`].
    pub fn for_app(folder: &Path, on: bool, changed: impl Fn() + Send + 'static) -> Self {
        let marker = folder.join(MARKER);
        // Written again even if nothing changes: that tells `let_sleep_unless_used` that the app is back.
        if let Some(before) = read(&marker).or_else(|| Layout::system().lid_from_service()) {
            write_marker(&marker, &before);
        }
        Self::start(marker, true, on, changed)
    }

    /// For the host at the login screen; `before` is [`crate::Handoff::lid_before`].
    pub fn for_service(on: bool, before: Option<&str>) -> Self {
        let layout = Layout::system();
        let marker = layout.base.join(MARKER);
        // Older than the app's last word: the app has dealt with it.
        if layout.lid_from_service().is_none() {
            let _ = std::fs::remove_file(&marker);
        }
        if let Some(before) = before
            && !marker.exists()
        {
            write_marker(&marker, before);
        }
        Self::start(marker, false, on, || {})
    }

    fn start(marker: PathBuf, app: bool, on: bool, changed: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        *lock(&shared.want) = Want {
            on,
            changed: true,
            ..Default::default()
        };
        let keeper = Keeper::new(imp::Os::default(), marker.clone());
        let me = shared.clone();
        let thread = std::thread::Builder::new()
            .name("keep-awake".into())
            .spawn(move || run(&me, keeper, app, changed))
            .inspect_err(|e| tracing::error!("keep awake: {e}"))
            .ok();
        Self {
            shared,
            marker,
            thread: Mutex::new(thread),
        }
    }

    /// What closing the lid did before this process changed it.
    pub fn lid_before(&self) -> Option<String> {
        read(&self.marker)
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

    /// `stay`: another process follows, and the computer has to be awake until it is there.
    pub fn stop(&self, stay: bool) {
        self.change(|w| w.stop = Some(stay));
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
    }
}

fn run<S: System>(shared: &Shared, mut keeper: Keeper<S>, app: bool, changed: impl Fn()) {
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
            let ended = match stay && on {
                true => keeper.system.hand_over(app.then_some(&keeper.marker)),
                false => keeper
                    .apply(false, false)
                    .error
                    .map_or(Ok(()), |e| Err(failed(e))),
            };
            if let Err(e) = ended {
                tracing::warn!("keep awake: {e}");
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

fn write_marker(marker: &Path, before: &str) {
    if let Err(e) = store::write_file(marker, before.as_bytes(), 0o644) {
        tracing::warn!("{e}");
    }
}

impl Layout {
    /// The marker of the host at the login screen, unless the app was there since: that one took it over.
    fn lid_from_service(&self) -> Option<String> {
        let changed = |path: PathBuf| std::fs::metadata(path)?.modified();
        let marker = self.base.join(MARKER);
        let theirs = changed(marker.clone()).ok()?;
        let newer = changed(self.config_file()).is_ok_and(|app| app > theirs);
        if newer { None } else { read(&marker) }
    }
}

pub(crate) fn let_sleep_unless_used(folder: &Path, written: &str) -> Result<()> {
    imp::let_sleep_unless_used(folder, written)
}

/// The app or the service is removed: closing the lid does again what it did before.
pub(crate) fn release(folder: &Path) -> Result<()> {
    Keeper::new(imp::Os::default(), folder.join(MARKER)).give_back_lid()
}

/// The service is removed. What the app has taken over is the app's to give back.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn release_service() {
    let layout = Layout::system();
    if layout.lid_from_service().is_some()
        && let Err(e) = release(&layout.base)
    {
        tracing::warn!("{e}");
    }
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

        fn hand_over(&mut self, _marker: Option<&Path>) -> Result<()> {
            Ok(())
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
    fn the_service_marker_counts_until_the_app_was_there() {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout {
            base: dir.path().to_path_buf(),
        };
        std::fs::create_dir(layout.inbox()).unwrap();
        assert_eq!(layout.lid_from_service(), None);
        let at = |path: PathBuf, seconds: u64| {
            let file = std::fs::File::create(&path).unwrap();
            let time = std::time::UNIX_EPOCH + Duration::from_secs(seconds);
            file.set_modified(time).unwrap();
        };
        at(layout.base.join(MARKER), 2000);
        assert!(layout.lid_from_service().is_some());
        at(layout.config_file(), 1000);
        assert!(layout.lid_from_service().is_some());
        at(layout.config_file(), 3000);
        assert_eq!(layout.lid_from_service(), None);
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
        assert!(status.error.is_some());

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
