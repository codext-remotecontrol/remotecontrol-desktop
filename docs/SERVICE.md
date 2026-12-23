# Reaching a computer nobody is logged in to

With "Available before login" on, a computer is reachable at its login screen: after a restart, after logging out,
while users switch, and on Windows also while it is locked. It keeps its device id, fingerprint and permanent
password; the viewer sees the same computer.

![The option in the settings](screenshots/available-before-login.jpg)
![A session at the login screen](screenshots/login-screen-session.jpg)

## Who hosts

One process hosts at any time.

| On the screen | Host |
|---|---|
| The owner's desktop | the app |
| Login screen (Windows: also the lock screen) | the login screen host, a copy of the app started with `--login-host` |
| Another user's desktop | nobody; the owner's password must not open someone else's session |

The app goes offline while its session is in the background (`rc_service::session()`), and returns with it. Both sides
end their sessions with `Bye { reason: "handover" }`, after which a viewer waits for the other host and connects
again by itself. Someone the user let in by hand could not sign in again at a lock screen, so their session stays with
the app until the screen is unlocked. An authenticator code works once for both hosts: each tells the other the last
one it accepted. "Trust this device for 30 days", ticked at a login screen, lasts until the next one.

The login screen host accepts only the permanent password (plus the authenticator code when it is on) and only allows
viewing and control: no files, no clipboard, no sound. It runs with system rights, and nobody has shown yet that they
may use the computer; that is what logging in is for.

## Per system

| | Started by | Copy it runs |
|---|---|---|
| macOS | launch agent in `/Library/LaunchAgents`, `LimitLoadToSessionType` LoginWindow | `/Library/Application Support/de.codext.remotecontrol.service/RemoteControl.app` |
| Windows | service `RemoteControlService` (LocalSystem), which starts the host in the console session | `%ProgramFiles%\RemoteControl Service\remotecontrol.exe` |
| Linux | `remotecontrol.service` (systemd), which starts the host on the display of the greeter | the packaged `/usr/bin/remotecontrol`, or a copy of the AppImage |

- **macOS**: input needs the empty section `__CGPreLoginApp,__cgpreloginapp` in the executable (`build.rs`), or the
  window server refuses it before login. The copy has the app's signature, so its screen recording and accessibility
  permissions count. macOS may ask once at the login window whether RemoteControl may record the screen; the viewer
  can answer that. With FileVault, someone has to unlock the disk at the Mac after a restart.
- **Windows**: the host moves its threads to the desktop that receives input. Ctrl+Alt+Del goes through the service.
  Uninstalling the app removes the service of its user too, which asks for the administrator
  (`src-tauri/windows/hooks.nsh`). `scripts/service/windows.ps1` tests it on a real lock screen.
- **Linux**: needs an X11 login screen (LightDM, SDDM, GDM with `WaylandEnable=false`). The service reads the session
  on seat0 from logind, takes display and X authority from the greeter's own processes, and ends the host as soon as
  another session is on the screen. It can write only to `/var/lib/remotecontrol-service`; everything else is
  read-only for it. After a package update it starts again by itself at the next login screen, and removing the
  package removes it. Installing needs `pkexec` and a desktop that asks for the password (a polkit agent).

## The copy

The app can be changed by its user, so the service never runs it directly. The administrator installs a copy that only
administrators can change. When the app updates itself, the service replaces its copy only when the new one is signed
by Codext and newer; that is checked on the service's side after copying. (The Linux packages own their files; an
AppImage is replaced by turning the option off and on.)

## Settings

`Handoff` (`crates/rc-service`) holds the identity key, the permanent password and the authenticator secret. The app
writes it into a folder of the service only the owner can write to, sealed for the service's X25519 key
(HKDF-SHA256, ChaCha20-Poly1305). Only the service can read that key, so no other program of the owner gets at the
password, and there is no privileged process listening for commands. The owner can replace the file, which is no more
than they can do in the app.
