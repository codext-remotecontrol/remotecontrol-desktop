# Keeping a computer awake

With "Prevent sleep" on (Settings > General, off by default), a computer doesn't go to sleep while RemoteControl runs,
also with its lid closed. The screen may turn off; it comes back on, and stays on, while someone is connected.

![The option in the settings](screenshots/settings-prevent-sleep.png)

## Per system

| | Idle sleep | Lid |
|---|---|---|
| macOS | power assertion `PreventUserIdleSystemSleep` | `pmset -a disablesleep 1` |
| Windows | power request (`powercfg /requests`) | "When I close the lid: Do nothing" in the active power plan, on mains and on battery |
| Linux | logind inhibitor `sleep:idle`, and one of the desktop (GNOME, or `org.freedesktop.PowerManagement`) | logind inhibitor `handle-lid-switch` |

- **macOS**: no assertion open to apps outlasts a closed lid, and the lid switch of the kernel
  (`kPMSetClamshellSleepState`) belongs to `powerd`, which resets it. `disablesleep` needs root, so the first time on a
  MacBook an administrator allows it for this user, with a sudoers rule for exactly the two commands
  `pmset -a disablesleep 0` and `1` in `/etc/sudoers.d/remotecontrol-awake-<uid>`. The rule stays when the setting is
  turned off; `sudo rm` the file to take it back. While `disablesleep` is on, "Sleep" in the Apple menu does nothing.
- **Windows**: works without an administrator. A laptop with Modern Standby that runs on battery may still end the
  request a few minutes after its screen turned off; Windows does not let apps change that.
- **Linux**: a desktop that handles the lid itself decides what closing it does.

## Giving it back

Idle sleep is only blocked while the app runs. What the lid does would stay changed on macOS and Windows, so the app
writes what it was into the file `awake` in its data folder first, and puts it back when the setting is turned off,
when the app quits, and at the next start after a crash. The Windows uninstaller does it, too. When closing the lid
already did nothing, someone else wants that, and it stays that way.

It stays changed on purpose when an update restarts the app, or when the login screen host ([SERVICE.md](SERVICE.md))
takes over at logout: with the lid closed, the computer would be asleep before the next process is there. That host
keeps the computer awake at the login screen.

## Battery

On battery, the computer may sleep again from 10 % charge on, before it runs out with work open. It stays awake again
from 15 % on or once it is charging.
