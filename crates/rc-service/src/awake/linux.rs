//! Linux: an inhibitor of systemd-logind against sleep and the lid switch, and one of the desktop, which has a timer
//! of its own. Both end with this process, so there is nothing to put back.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::OwnedFd;

use super::{Hold, Lid, REASON, System};
use crate::{Result, failed};

const APP: &str = "RemoteControl";
const APP_ID: &str = "de.codext.remotecontrol";
const WITH_LID: &str = "sleep:idle:handle-lid-switch";
const WITHOUT_LID: &str = "sleep:idle";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Os {
    held: Option<Held>,
}

struct Held {
    hold: Hold,
    lid: bool,
    _logind: OwnedFd,
    /// Its inhibitors end with the connection.
    _desktop: Option<Connection>,
}

impl System for Os {
    fn hold(&mut self, hold: Hold) -> Result<()> {
        if hold == Hold::Nothing {
            self.held = None;
        } else if self.held.as_ref().is_none_or(|h| h.hold != hold) {
            let (logind, lid) = logind().map_err(|e| failed(format!("systemd-logind: {e}")))?;
            self.held = Some(Held {
                hold,
                lid,
                _logind: logind,
                _desktop: desktop(hold)
                    .inspect_err(|e| tracing::debug!("desktop inhibitor: {e}"))
                    .ok(),
            });
        }
        Ok(())
    }

    fn lid(&mut self) -> Option<Lid> {
        entries("/proc/acpi/button/lid").next()?;
        Some(Lid {
            ignored: self.held.as_ref().is_some_and(|h| h.lid),
            setting: String::new(),
        })
    }

    fn ignore_lid(&mut self) -> Result<()> {
        Err(failed(
            "systemd-logind does not let this user block the lid switch",
        ))
    }

    fn restore_lid(&mut self, _before: &str) -> Result<()> {
        Ok(())
    }

    /// With the lid closed, logind suspends as soon as nobody blocks it any more. Passing our inhibitor on is not
    /// enough: some versions of logind ignore it once the process that asked for it is gone.
    fn hand_over(&mut self, _marker: Option<&Path>) -> Result<()> {
        let Some(held) = &self.held else {
            return Ok(());
        };
        let io = |e| crate::Error::Io("systemd-inhibit".into(), e);
        let mut child = Command::new("systemd-inhibit")
            .arg(format!(
                "--what={}",
                if held.lid { WITH_LID } else { WITHOUT_LID }
            ))
            .args([
                "--mode=block",
                &format!("--who={APP}"),
                &format!("--why={REASON}"),
            ])
            .args(["sh", "-c"])
            .arg(format!(
                "echo; exec sleep {} >&-",
                super::FOLLOWS_WITHIN.as_secs()
            ))
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(io)?;
        // The command runs once the inhibitor is there; an error closes the pipe.
        match child.stdout.take().map(|mut out| out.read(&mut [0])) {
            Some(Ok(1)) => Ok(()),
            _ => Err(failed("systemd-inhibit failed")),
        }
    }

    fn on_battery(&mut self) -> Option<u8> {
        charge(Path::new("/sys/class/power_supply"))
    }
}

/// The inhibitor, and whether it covers the lid.
fn logind() -> zbus::Result<(OwnedFd, bool)> {
    let bus = Builder::system()?.method_timeout(TIMEOUT).build()?;
    let inhibit = |what: &str| -> zbus::Result<OwnedFd> {
        bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &(what, APP, REASON, "block"),
        )?
        .body()
        .deserialize()
    };
    match inhibit(WITH_LID) {
        Ok(fd) => Ok((fd, true)),
        Err(_) => Ok((inhibit(WITHOUT_LID)?, false)),
    }
}

/// GNOME has its own interface; KDE, Xfce and others share one.
fn desktop(hold: Hold) -> zbus::Result<Connection> {
    const SUSPEND: u32 = 4;
    const IDLE: u32 = 8;
    let bus = Builder::session()?.method_timeout(TIMEOUT).build()?;
    let screen = hold == Hold::Screen;
    let flags = if screen { SUSPEND | IDLE } else { SUSPEND };
    let gnome = bus.call_method(
        Some("org.gnome.SessionManager"),
        "/org/gnome/SessionManager",
        Some("org.gnome.SessionManager"),
        "Inhibit",
        &(APP_ID, 0u32, REASON, flags),
    );
    if gnome.is_err() {
        let inhibit = |name: &str, path: &str| {
            bus.call_method(Some(name), path, Some(name), "Inhibit", &(APP, REASON))
        };
        let power = "org.freedesktop.PowerManagement.Inhibit";
        bus.call_method(
            Some("org.freedesktop.PowerManagement"),
            "/org/freedesktop/PowerManagement/Inhibit",
            Some(power),
            "Inhibit",
            &(APP, REASON),
        )?;
        if screen {
            inhibit(
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
            )?;
        }
    }
    Ok(bus)
}

fn entries(dir: impl AsRef<Path>) -> impl Iterator<Item = PathBuf> {
    let dir = std::fs::read_dir(dir).into_iter().flatten().flatten();
    dir.map(|e| e.path())
}

/// The fullest of the computer's own batteries while it runs on them.
fn charge(supplies: &Path) -> Option<u8> {
    let read = |dir: &Path, name: &str| {
        let text = std::fs::read_to_string(dir.join(name)).ok()?;
        Some(text.trim().to_string())
    };
    let own: Vec<_> = entries(supplies)
        .filter(|s| read(s, "type").as_deref() == Some("Battery"))
        // Mice and headphones have batteries, too.
        .filter(|s| read(s, "scope").as_deref() != Some("Device"))
        .collect();
    let in_use = own
        .iter()
        .any(|s| read(s, "status").as_deref() == Some("Discharging"));
    // With two batteries, one is emptied before the other.
    let charges = own
        .iter()
        .filter_map(|s| read(s, "capacity")?.parse::<u8>().ok());
    charges.max().filter(|_| in_use)
}

pub fn let_sleep_unless_used(_folder: &Path, _written: &str) -> Result<()> {
    Ok(())
}

pub fn allow(_prompt: &str) -> Result<()> {
    Ok(())
}

pub fn install_permission(_user: u32) -> Result<()> {
    Err(crate::Error::Unsupported(
        "Linux needs no permission for this",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_computers_own_batteries_count() {
        let dir = tempfile::tempdir().unwrap();
        let supply = |name: &str, files: &[(&str, &str)]| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            for (file, body) in files {
                std::fs::write(path.join(file), format!("{body}\n")).unwrap();
            }
        };
        supply("AC", &[("type", "Mains"), ("online", "0")]);
        supply(
            "mouse",
            &[
                ("type", "Battery"),
                ("scope", "Device"),
                ("status", "Discharging"),
                ("capacity", "3"),
            ],
        );
        assert_eq!(charge(dir.path()), None);
        supply(
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Discharging"),
                ("capacity", "8"),
            ],
        );
        assert_eq!(charge(dir.path()), Some(8));
        supply(
            "BAT1",
            &[
                ("type", "Battery"),
                ("status", "Not charging"),
                ("capacity", "90"),
            ],
        );
        assert_eq!(charge(dir.path()), Some(90));
        supply("BAT0", &[("status", "Charging")]);
        assert_eq!(charge(dir.path()), None);
    }

    /// Needs logind and the right to block sleep: the Service workflow runs it as root.
    #[test]
    #[ignore]
    fn logind_lists_the_inhibitor_until_it_ends() {
        let mine = || {
            let list = crate::unix::run("systemd-inhibit", &["--list", "--no-legend"]).unwrap();
            println!("{list}");
            list.lines()
                .filter(|l| l.contains(APP) && l.contains("handle-lid-switch"))
                .count()
        };
        let mut os = Os::default();
        os.hold(Hold::System).unwrap();
        assert_eq!(mine(), 1);
        os.hold(Hold::Screen).unwrap();
        assert_eq!(mine(), 1);
        os.hold(Hold::Nothing).unwrap();
        assert_eq!(mine(), 0);
        os.hold(Hold::System).unwrap();
        os.hand_over(None).unwrap();
        drop(os);
        assert_eq!(mine(), 1, "held for the process that follows");
    }
}
