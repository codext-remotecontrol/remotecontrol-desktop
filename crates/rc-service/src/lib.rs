//! Reaching a computer nobody is logged in to (docs/SERVICE.md).
//!
//! The app hosts while its user is logged in. At the login screen a copy of it that only administrators can change
//! hosts under the same device id: started by launchd in the LoginWindow session on macOS, by a LocalSystem service
//! on Windows and by a systemd service on Linux. Installing needs the administrator's consent once.
//!
//! [`Handoff`] carries what that host needs. The app writes it sealed for the service's key into a folder only the
//! owner can write to; the key is readable by the service alone.
//!
//! [`awake`] keeps the computer from going to sleep, for the app and for that host.

pub mod awake;
pub mod seal;
mod store;
#[cfg(unix)]
mod unix;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod os;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod os;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod os;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

pub use store::{Layout, last_code_step, read_handoff, write_code_step, write_report, write_state};

/// The app was started as the host for the login screen.
pub const LOGIN_HOST_ARG: &str = "--login-host";
/// The app was started as the system service that watches the sessions (Windows, Linux).
pub const SERVICE_ARG: &str = "--service";
/// Run with administrator rights by [`install`] and [`uninstall`].
pub const INSTALL_ARG: &str = "--service-install";
pub const UNINSTALL_ARG: &str = "--service-uninstall";
/// Run with administrator rights by [`awake::KeepAwake::allow`].
pub const ALLOW_AWAKE_ARG: &str = "--allow-awake";
/// Started by the app when it ends for another process to follow (macOS).
pub const LET_SLEEP_UNLESS_USED_ARG: &str = "--let-sleep-unless-used";
/// The app is being removed: closing the lid does again what it did before (the folder with the marker follows).
pub const LET_SLEEP_ARG: &str = "--let-sleep";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The user closed the administrator prompt.
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("{0}")]
    Failed(String),
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn failed(message: impl Into<String>) -> Error {
    Error::Failed(message.into())
}

/// Everything the host at the login screen needs from the app.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Handoff {
    pub device_id: String,
    /// Identity key, base64.
    pub identity_key: String,
    pub device_name: String,
    /// `None` = the default relay.
    pub relay_url: Option<String>,
    pub direct_connections: bool,
    /// Without one the login screen host stays offline: nobody is there to approve a request.
    pub permanent_password: Option<String>,
    /// TOTP secret, base64.
    pub second_factor: Option<String>,
    pub approved_devices_only: bool,
    /// Incoming sessions are not turned off.
    pub accept: bool,
    /// Contents of the app's `known_viewers.json`, `trusted_viewers.json` and `last_code_step`.
    pub viewer_files: Vec<(String, String)>,
    /// The computer must not go to sleep.
    pub keep_awake: bool,
    /// What closing the lid did before the app changed it.
    pub lid_before: Option<String>,
    /// Where the app is installed; the service updates its copy from there.
    pub app: PathBuf,
}

impl std::fmt::Debug for Handoff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handoff")
            .field("device_id", &self.device_id)
            .field("accept", &self.accept)
            .field("password", &self.permanent_password.is_some())
            .finish_non_exhaustive()
    }
}

/// Written at installation, readable by everyone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub version: String,
    /// Uid (Unix) or SID (Windows) of the user whose app this is.
    pub owner: String,
    /// Key to seal [`Handoff`] for, base64.
    pub public_key: String,
}

/// How the host at the login screen is doing, readable by everyone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Report {
    pub online: bool,
    pub error: Option<String>,
}

/// Something the user should know before or after turning it on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Note {
    /// The disk has to be unlocked at the computer after a restart, before anything can run.
    DiskEncryption,
    /// The login screen runs on Wayland, which can't be shared yet.
    WaylandLogin,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not on this computer (no systemd, a Mac app that runs from the disk image, ...).
    Unsupported(&'static str),
    Off,
    On {
        /// Belongs to another user of this computer.
        foreign: bool,
        /// Ready to take over at the next login screen.
        running: bool,
        report: Option<Report>,
    },
}

/// Where the session of the calling process stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    /// On the screen and usable by the app.
    Active,
    /// The login screen, or a lock screen that only the service can show.
    LoginScreen,
    /// Another user's session is on the screen.
    Background,
}

pub fn status() -> Status {
    if let Some(why) = os::unsupported() {
        return Status::Unsupported(why);
    }
    let layout = Layout::system();
    match layout.installed() {
        Some(installed) if os::registered() => Status::On {
            foreign: installed.owner != os::user_id(),
            running: os::running(),
            report: layout.report(),
        },
        _ => Status::Off,
    }
}

/// May start a program; call it off the UI thread.
pub fn notes() -> Vec<Note> {
    os::notes()
}

/// Session of this process, for the app to decide whether it or the service hosts.
pub fn session() -> Session {
    os::session()
}

/// For the login screen host: false as soon as someone is logged in, some time before the host is told to end. Cheap
/// enough to ask for every picture.
pub fn at_login_screen() -> bool {
    os::at_login_screen()
}

/// For the login screen host when it ends: whether the owner logged in, whose app takes over, or it is still the login
/// screen, because the computer or the service restarts.
pub fn owner_follows() -> bool {
    let installed = Layout::system().installed();
    installed.is_some_and(|i| os::owner_follows(&i.owner))
}

/// Asks for administrator rights and installs the service for the current user. `prompt` explains why in the
/// system's dialog where it has room for it. Blocks until done.
pub fn install(prompt: &str) -> Result<()> {
    if let Some(why) = os::unsupported() {
        return Err(Error::Unsupported(why));
    }
    let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    os::elevate(&exe, &[INSTALL_ARG, &os::user_id()], prompt)?;
    match status() {
        Status::On { .. } => Ok(()),
        _ => Err(failed("The service did not install")),
    }
}

pub fn uninstall(prompt: &str) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    os::elevate(&exe, &[UNINSTALL_ARG], prompt)?;
    match status() {
        Status::On { .. } => Err(failed("The service is still installed")),
        _ => Ok(()),
    }
}

/// Hands the current settings to the service. Does nothing when it already has them.
pub fn publish(handoff: &Handoff) -> Result<()> {
    Layout::system().publish(handoff, &os::user_id())
}

/// Whether version `a` is newer than `b`; anything that isn't three numbers is not.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<[u32; 3]> {
        let parts: Vec<u32> = v
            .split('.')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        parts.try_into().ok()
    };
    matches!((parse(a), parse(b)), (Some(a), Some(b)) if a > b)
}

/// Handles the command lines the service and the administrator prompt use; `None` when this is a normal start.
/// `login_host` hosts the login screen until [`Stop::requested`].
pub fn handle_args(version: &str, login_host: fn(Stop) -> ExitCode) -> Option<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = |r: Result<()>| match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // The administrator prompt passes standard output on to the app.
            println!("{e}");
            ExitCode::FAILURE
        }
    };
    match args.first().map(String::as_str)? {
        LOGIN_HOST_ARG => Some(login_host(os::prepare_login_host())),
        SERVICE_ARG => Some(done(os::run_service())),
        INSTALL_ARG => Some(done(match args.get(1) {
            Some(owner) => os::install(owner, version),
            None => Err(failed("owner missing")),
        })),
        UNINSTALL_ARG => Some(done(os::uninstall())),
        ALLOW_AWAKE_ARG => Some(done(match args.get(1) {
            Some(user) => awake::install_permission(user),
            None => Err(failed("user missing")),
        })),
        LET_SLEEP_UNLESS_USED_ARG => Some(done(match (args.get(1), args.get(2)) {
            (Some(folder), Some(written)) => {
                awake::let_sleep_unless_used(Path::new(folder), written)
            }
            _ => Err(failed("arguments missing")),
        })),
        LET_SLEEP_ARG => Some(done(match args.get(1) {
            Some(folder) => awake::release(Path::new(folder)),
            None => Err(failed("folder missing")),
        })),
        _ => None,
    }
}

/// Tells the login screen host to end: someone logged in, or the service stops.
#[derive(Clone)]
pub struct Stop(std::sync::Arc<dyn Fn() -> bool + Send + Sync>);

impl Stop {
    pub fn new(requested: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(requested))
    }

    pub fn requested(&self) -> bool {
        (self.0)()
    }
}

/// Restarts the computer from the login screen.
pub fn restart_computer() -> Result<()> {
    os::restart_computer()
}

/// Ctrl+Alt+Del from the login screen host; only Windows has it.
pub fn secure_attention() -> Result<()> {
    os::secure_attention()
}

/// Brings the service's own copy up to date from the app before the login screen host starts. Returns true when
/// the process should end and be started again.
pub fn update_from(app: &Path, version: &str) -> bool {
    let installed = Layout::system().installed().map(|i| i.version);
    let current = installed.filter(|v| newer(v, version));
    os::update_from(app, current.as_deref().unwrap_or(version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("2.1.0", "2.0.9") && newer("2.10.0", "2.9.9"));
        assert!(!newer("2.1.0", "2.1.0") && !newer("2.0.9", "2.1.0"));
        assert!(!newer("", "2.1.0") && !newer("2.2", "2.1.0") && !newer("2.2.0-rc.1", "2.1.0"));
    }
}
