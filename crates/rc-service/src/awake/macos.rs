//! macOS: power assertions against idle sleep, `pmset disablesleep` against the lid.
//!
//! No assertion open to apps keeps a MacBook awake once its lid closes; only `disablesleep` does, and it needs root.
//! The administrator allows this user exactly that command, once, with a sudoers rule.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::NonNull;
use std::time::{Duration, Instant, UNIX_EPOCH};

use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};

use super::{Hold, Lid, REASON, System};
use crate::unix::{become_root, run, user_id};
use crate::{Error, Result, failed, os, store};

const PMSET: &str = "/usr/bin/pmset";
const SUDO: &str = "/usr/bin/sudo";
const RULES: &str = "/private/etc/sudoers.d";

type Assertion = u32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        kind: &CFString,
        level: u32,
        name: &CFString,
        id: *mut Assertion,
    ) -> i32;
    fn IOPMAssertionRelease(id: Assertion) -> i32;
    fn IOPMAssertionDeclareUserActivity(name: &CFString, kind: u32, id: *mut Assertion) -> i32;
    fn IOServiceMatching(name: *const std::ffi::c_char) -> *mut CFDictionary;
    fn IOServiceGetMatchingService(port: u32, matching: *mut CFDictionary) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: &CFString,
        allocator: *const std::ffi::c_void,
        options: u32,
    ) -> *mut CFType;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOPSCopyPowerSourcesInfo() -> *mut CFType;
    fn IOPSCopyPowerSourcesList(info: &CFType) -> *mut CFArray;
    fn IOPSGetPowerSourceDescription(info: &CFType, source: *const CFType) -> *const CFDictionary;
}

const LEVEL_ON: u32 = 255;
const USER_ACTIVE_REMOTE: u32 = 1;

#[derive(Default)]
pub struct Os {
    system: Option<Assertion>,
    screen: Option<Assertion>,
}

fn assert(slot: &mut Option<Assertion>, on: bool, kind: &'static str) -> Result<()> {
    if !on {
        if let Some(id) = slot.take() {
            // SAFETY: an assertion of this process, released once.
            unsafe { IOPMAssertionRelease(id) };
        }
        return Ok(());
    }
    if slot.is_some() {
        return Ok(());
    }
    let mut id = 0;
    let (kind, name) = (
        CFString::from_static_str(kind),
        CFString::from_static_str(REASON),
    );
    // SAFETY: two strings and a place for the id.
    match unsafe { IOPMAssertionCreateWithName(&kind, LEVEL_ON, &name, &mut id) } {
        0 => {
            *slot = Some(id);
            Ok(())
        }
        code => Err(failed(format!("macOS refused to stay awake ({code:#x})"))),
    }
}

impl Drop for Os {
    fn drop(&mut self) {
        let _ = self.hold(Hold::Nothing);
    }
}

impl System for Os {
    fn hold(&mut self, hold: Hold) -> Result<()> {
        assert(
            &mut self.system,
            hold != Hold::Nothing,
            "PreventUserIdleSystemSleep",
        )?;
        let screen_was_on = self.screen.is_some();
        assert(
            &mut self.screen,
            hold == Hold::Screen,
            "PreventUserIdleDisplaySleep",
        )?;
        if hold == Hold::Screen && !screen_was_on {
            // Turns the screen on; without it there is no picture to send.
            let mut id = 0;
            // SAFETY: as above. The assertion it creates times out by itself.
            unsafe {
                IOPMAssertionDeclareUserActivity(
                    &CFString::from_static_str(REASON),
                    USER_ACTIVE_REMOTE,
                    &mut id,
                )
            };
        }
        Ok(())
    }

    fn lid(&mut self) -> Option<Lid> {
        // Some desktop Macs know the property, too.
        power_flag("AppleClamshellState")?;
        battery()?;
        Some(Lid {
            ignored: sleep_disabled(),
            setting: "disablesleep 0".into(),
        })
    }

    fn ignore_lid(&mut self) -> Result<()> {
        disable_sleep(true)
    }

    fn restore_lid(&mut self, _before: &str) -> Result<()> {
        match sleep_disabled() {
            true => disable_sleep(false),
            false => Ok(()),
        }
    }

    /// `disablesleep` stays by itself. Should nobody follow (the logout was cancelled, the update does not start), a
    /// copy of this app puts it back.
    fn hand_over(&mut self, marker: Option<&Path>) -> Result<()> {
        let Some((marker, written)) = marker.and_then(|m| Some((m, modified(m)?))) else {
            return Ok(());
        };
        let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
        Command::new(&exe)
            .arg(crate::LET_SLEEP_UNLESS_USED_ARG)
            .arg(marker.parent().unwrap_or(marker))
            .arg(written.to_string())
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| Error::Io(exe.display().to_string(), e))
    }

    fn on_battery(&mut self) -> Option<u8> {
        battery().filter(|b| b.in_use).map(|b| b.charge)
    }
}

/// When the marker was written, in nanoseconds.
fn modified(marker: &Path) -> Option<u128> {
    let time = std::fs::metadata(marker).ok()?.modified().ok()?;
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_nanos())
}

/// Every start of the app writes the marker again; at the login screen, the service is in charge.
pub fn let_sleep_unless_used(folder: &Path, written: &str) -> Result<()> {
    let marker = folder.join(super::MARKER);
    let start = Instant::now();
    while start.elapsed() < super::FOLLOWS_WITHIN {
        if modified(&marker).is_none_or(|now| now.to_string() != written) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    match os::at_login_screen() {
        true => Ok(()),
        false => super::release(folder),
    }
}

fn sleep_disabled() -> bool {
    power_flag("SleepDisabled").unwrap_or(false)
}

/// A property of the kernel's power management.
fn power_flag(name: &'static str) -> Option<bool> {
    // SAFETY: the matching dictionary is consumed by the lookup; the property is ours ("Create").
    unsafe {
        let root = IOServiceGetMatchingService(0, IOServiceMatching(c"IOPMrootDomain".as_ptr()));
        if root == 0 {
            return None;
        }
        let key = CFString::from_static_str(name);
        let value = IORegistryEntryCreateCFProperty(root, &key, std::ptr::null(), 0);
        IOObjectRelease(root);
        let value: CFRetained<CFType> = CFRetained::from_raw(NonNull::new(value)?);
        value.downcast_ref::<CFBoolean>().map(|b| b.value())
    }
}

#[derive(Debug)]
struct Battery {
    charge: u8,
    in_use: bool,
}

fn battery() -> Option<Battery> {
    // SAFETY: "Copy" results are ours, the descriptions belong to `info`, which outlives them.
    unsafe {
        let info: CFRetained<CFType> =
            CFRetained::from_raw(NonNull::new(IOPSCopyPowerSourcesInfo())?);
        let list: CFRetained<CFArray> =
            CFRetained::from_raw(NonNull::new(IOPSCopyPowerSourcesList(&info))?);
        (0..list.count()).find_map(|i| {
            let source = list.value_at_index(i).cast::<CFType>();
            let about = IOPSGetPowerSourceDescription(&info, source).as_ref()?;
            let value = |key: &'static str| {
                let key = CFString::from_static_str(key);
                about
                    .value((&*key as *const CFString).cast())
                    .cast::<CFType>()
                    .as_ref()
            };
            let text = |key| Some(value(key)?.downcast_ref::<CFString>()?.to_string());
            let number = |key| value(key)?.downcast_ref::<CFNumber>()?.as_i32();
            if text("Type")? != "InternalBattery" {
                return None;
            }
            let (now, full) = (number("Current Capacity")?, number("Max Capacity")?);
            Some(Battery {
                charge: (now * 100 / full.max(1)).clamp(0, 100) as u8,
                in_use: text("Power Source State")? == "Battery Power",
            })
        })
    }
}

fn is_root() -> bool {
    // SAFETY: no preconditions.
    unsafe { libc::geteuid() == 0 }
}

fn pmset(disable: bool) -> Result<()> {
    let value = if disable { "1" } else { "0" };
    let args = [PMSET, "-a", "disablesleep", value];
    match is_root() {
        true => run(PMSET, &args[1..]),
        false => run(SUDO, &[&["-n"], &args[..]].concat()),
    }
    .map(drop)
}

fn disable_sleep(on: bool) -> Result<()> {
    pmset(on)?;
    // powerd passes it on to the kernel a moment later.
    let start = Instant::now();
    while sleep_disabled() != on {
        if start.elapsed() > Duration::from_secs(3) {
            return Err(failed("macOS did not change what closing the lid does"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

pub fn allow(prompt: &str) -> Result<()> {
    // Setting it to what it is changes nothing and says whether we may. `sudo -l` would not: it also lists what
    // needs a password.
    if Os::default().lid().is_none() || pmset(sleep_disabled()).is_ok() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    os::elevate(&exe, &[crate::ALLOW_AWAKE_ARG, &user_id()], prompt)?;
    pmset(sleep_disabled())
}

/// sudo skips file names with a dot.
fn rule_file(user: u32) -> PathBuf {
    Path::new(RULES).join(format!("remotecontrol-awake-{user}"))
}

fn rule(user: u32) -> String {
    format!(
        "# RemoteControl: stay awake with the lid closed\n\
         #{user} ALL=(root) NOPASSWD: {PMSET} -a disablesleep 0, {PMSET} -a disablesleep 1\n"
    )
}

pub fn install_permission(user: u32) -> Result<()> {
    become_root()?;
    if !Path::new(RULES).is_dir() {
        return Err(failed(format!("{RULES} is missing")));
    }
    let file = rule_file(user);
    let draft = file.with_extension("new");
    store::write_file(&draft, rule(user).as_bytes(), 0o440)?;
    let checked = run("/usr/sbin/visudo", &["-cf", &draft.to_string_lossy()]);
    let done = checked.and_then(|_| {
        std::fs::rename(&draft, &file).map_err(|e| Error::Io(file.display().to_string(), e))
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sudo_understands_the_rule_and_reads_its_file() {
        assert!(!rule_file(501).to_string_lossy().contains("remotecontrol."));
        assert!(
            !rule_file(501)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains('.')
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rule");
        store::write_file(&path, rule(501).as_bytes(), 0o440).unwrap();
        run("/usr/sbin/visudo", &["-cf", path.to_str().unwrap()]).unwrap();
    }

    #[test]
    fn reads_the_kernel_and_the_battery() {
        println!(
            "disablesleep {:?}, {:?}",
            power_flag("SleepDisabled"),
            battery()
        );
        println!("{:?}", Os::default().lid());
    }

    #[test]
    fn holds_and_lets_go() {
        let mine = || {
            let all = run(PMSET, &["-g", "assertions"]).unwrap();
            let pid = format!("pid {}(", std::process::id());
            all.lines()
                .filter(|l| l.contains(&pid) && l.contains(REASON))
                .count()
        };
        let mut os = Os::default();
        os.hold(Hold::System).unwrap();
        os.hold(Hold::System).unwrap();
        assert_eq!(mine(), 1);
        os.hold(Hold::Nothing).unwrap();
        assert_eq!(mine(), 0);
        os.hold(Hold::System).unwrap();
        drop(os);
        assert_eq!(mine(), 0);
    }
}
