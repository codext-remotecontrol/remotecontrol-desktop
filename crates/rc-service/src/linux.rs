//! Linux: a systemd service that watches the seat and starts the host on the display of the login screen (greeter),
//! as root, whenever one is on the screen.
//!
//! Sessions are read from logind's files below /run/systemd. They are what libsystemd's own `sd_seat_get_active`,
//! `sd_session_get_class` and the like read, so the keys used here have to stay, and reading two small files is cheap
//! enough to do every second.

use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::awake::KeepAwake;
use crate::unix::{become_root, folders, run};
use crate::{Error, Layout, Note, Result, Session, failed, store};

pub use crate::unix::{open_untrusted, stop_on_signal as prepare_login_host, user_id};

const BASE: &str = "/var/lib/remotecontrol-service";
const UNIT: &str = "remotecontrol.service";
const UNIT_FILE: &str = "/etc/systemd/system/remotecontrol.service";
const LOGIND: &str = "/run/systemd";
const PKEXEC: &str = "/usr/bin/pkexec";
/// The service's own copy, when the app is an AppImage.
const APPIMAGE: &str = "RemoteControl.AppImage";
/// Where an AppImage unpacks itself below `TMPDIR`. It does not clean up after itself.
const UNPACKED: &str = "appimage_extracted_";
/// `TMPDIR` for an administrator's run without FUSE. In /tmp another user could have put files in the way before.
const UNPACK_IN: &str = "/var/lib";
const WAYLAND: &str = "The login screen runs on Wayland, which can't be shared yet";

const GRACE: Duration = Duration::from_secs(4);
const MIN_PAUSE: Duration = Duration::from_secs(1);
const MAX_PAUSE: Duration = Duration::from_secs(60);
/// How long a greeter may take to start before it counts as one without an X11 display.
const GREETER_START: Duration = Duration::from_secs(20);

pub fn base_dir() -> PathBuf {
    PathBuf::from(BASE)
}

// ------------------------------------------------------------------------------------------------- the program

#[derive(Debug, PartialEq)]
enum Program {
    /// Installed by a package: only root can change it, and updates come by themselves.
    Package(PathBuf),
    AppImage(PathBuf),
}

fn program() -> Option<Program> {
    let var = |k| std::env::var_os(k).map(PathBuf::from);
    program_of(
        &std::env::current_exe().ok()?,
        var("APPIMAGE"),
        var("APPDIR"),
    )
}

/// Another AppImage that started us leaves its variables behind, so they count only for a program inside `appdir`.
fn program_of(exe: &Path, appimage: Option<PathBuf>, appdir: Option<PathBuf>) -> Option<Program> {
    match (appimage, appdir) {
        (Some(file), Some(dir)) if exe.starts_with(&dir) => Some(Program::AppImage(file)),
        _ => only_root_can_change(exe).then(|| Program::Package(exe.to_path_buf())),
    }
}

fn only_root_can_change(path: &Path) -> bool {
    path.is_absolute()
        && path.ancestors().all(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
        })
}

pub fn unsupported() -> Option<&'static str> {
    if !Path::new("/run/systemd/system").is_dir() {
        Some("This needs a Linux system with systemd")
    } else if program().is_none() {
        Some("Only the installed app can do this")
    } else if !Path::new(PKEXEC).exists() {
        Some("Install pkexec (polkit) first")
    } else {
        None
    }
}

pub fn registered() -> bool {
    Path::new(UNIT_FILE).exists()
}

/// The service's cgroup exists while it starts and runs (cgroup v2, or v1 beside it).
pub fn running() -> bool {
    ["/sys/fs/cgroup", "/sys/fs/cgroup/systemd"]
        .iter()
        .any(|root| Path::new(root).join("system.slice").join(UNIT).is_dir())
}

// --------------------------------------------------------------------------------------------- install, uninstall

/// Nothing is left behind here: what keeps this computer awake ends by itself.
pub fn owner_follows(_owner: &str) -> bool {
    true
}

/// A logout ends the app without a word, and with the lid closed logind would suspend before the login screen is
/// there. So the service keeps the computer awake all along, unless someone else is using it.
fn keep_awake(awake: &mut Option<KeepAwake>) {
    let layout = Layout::system();
    let owner = layout.installed().map(|i| i.owner);
    let on = store::read_handoff().is_ok_and(|h| h.keep_awake)
        && other_user(Path::new(LOGIND), &owner.unwrap_or_default()).is_none();
    match awake {
        Some(awake) => awake.set(on),
        None if on => *awake = Some(KeepAwake::for_service(true, None)),
        None => {}
    }
}

/// Who is on the screen, if that is neither the owner nor a login screen.
fn other_user(logind: &Path, owner: &str) -> Option<String> {
    let seat = std::fs::read_to_string(logind.join("seats/seat0")).ok()?;
    let id = field(&seat, "ACTIVE")?;
    let session = std::fs::read_to_string(logind.join("sessions").join(id)).ok()?;
    let user = field(&session, "UID")?;
    (field(&session, "CLASS") == Some("user") && user != owner).then(|| user.to_string())
}

pub fn install(owner: &str, version: &str) -> Result<()> {
    become_root()?;
    let done = put_in_place(owner, version);
    remove_own_unpacked();
    done
}

fn put_in_place(owner: &str, version: &str) -> Result<()> {
    let program = program().ok_or_else(|| failed("Only the installed app can do this"))?;
    let layout = Layout::system();
    folders(&layout, owner)?;
    let copy = layout.base.join(APPIMAGE);
    let unit = match &program {
        Program::Package(exe) => unit(exe, false),
        Program::AppImage(file) => {
            copy_appimage(file, &copy)?;
            if !only_root_can_change(&copy) {
                return Err(failed(format!("{BASE} is not safe from changes")));
            }
            unit(&copy, true)
        }
    };
    let _ = run("systemctl", &["stop", UNIT]);
    remove_unpacked(&layout);
    if matches!(program, Program::Package(_)) {
        let _ = std::fs::remove_file(copy);
    }
    layout.write_install(owner, version)?;
    store::write_file(Path::new(UNIT_FILE), unit.as_bytes(), 0o644)?;
    start().inspect_err(|_| drop(remove()))
}

fn start() -> Result<()> {
    run("systemctl", &["daemon-reload"])?;
    run("systemctl", &["enable", UNIT])?;
    run("systemctl", &["restart", UNIT]).map(drop)
}

pub fn uninstall() -> Result<()> {
    become_root()?;
    let done = remove();
    remove_own_unpacked();
    done
}

fn remove() -> Result<()> {
    let _ = run("systemctl", &["disable", "--now", UNIT]);
    for path in [Path::new(UNIT_FILE), Path::new(BASE)] {
        let gone = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        match gone {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Io(path.display().to_string(), e)),
        }
    }
    let _ = run("systemctl", &["daemon-reload"]);
    let _ = run("systemctl", &["reset-failed", UNIT]);
    Ok(())
}

/// /tmp stays the real one: X11 clients find the display's socket there.
fn unit(exe: &Path, appimage: bool) -> String {
    let exe = exe.to_string_lossy().replace('%', "%%");
    let unpack = if appimage {
        "Environment=APPIMAGE_EXTRACT_AND_RUN=1\n"
    } else {
        ""
    };
    format!(
        "[Unit]
Description=RemoteControl at the login screen
After=systemd-logind.service display-manager.service network-online.target
Wants=network-online.target
ConditionFileIsExecutable={exe}
StartLimitIntervalSec=0

[Service]
Type=exec
ExecStart=\"{exe}\" {arg}
Environment=TMPDIR={BASE}/state
{unpack}Restart=always
RestartSec=2
KillMode=control-group
TimeoutStopSec=10
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths={BASE}
ProtectHome=read-only
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
RestrictNamespaces=yes
RestrictSUIDSGID=yes
LockPersonality=yes
SystemCallArchitectures=native

[Install]
WantedBy=graphical.target
",
        arg = crate::SERVICE_ARG
    )
}

/// Takes over the contents only: no setuid bit, write rights or owner of the user's file.
fn copy_appimage(from: &Path, to: &Path) -> Result<()> {
    let new = to.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let copy = || -> std::io::Result<()> {
        let mut source = open_untrusted(from)?;
        let mut target = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&new)?;
        std::io::copy(&mut source, &mut target)?;
        target.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        target.sync_all()?;
        drop(target);
        std::fs::rename(&new, to)
    };
    copy().map_err(|e| Error::Io(from.display().to_string(), e))?;
    if Path::new("/sys/fs/selinux/enforce").exists() {
        // systemd may not run files labelled like the rest of /var/lib.
        let _ = run("chcon", &["-t", "bin_t", &to.to_string_lossy()]);
    }
    Ok(())
}

fn remove_unpacked(layout: &Layout) {
    for entry in std::fs::read_dir(layout.state())
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.file_name().to_string_lossy().starts_with(UNPACKED) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The files this very process runs from, when [`elevate`] had them unpacked.
fn remove_own_unpacked() {
    let dir = PathBuf::from(std::env::var_os("APPDIR").unwrap_or_default());
    if dir
        .to_string_lossy()
        .starts_with(&format!("{UNPACK_IN}/{UNPACKED}"))
    {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Packages own their file, and nothing on this side could tell whether a newer AppImage is ours.
pub fn update_from(_app: &Path, _version: &str) -> bool {
    false
}

// -------------------------------------------------------------------------------------- administrator prompt

/// Runs this app as root after the desktop's own password dialog. pkexec has no room for `prompt`. An AppImage runs
/// as a whole: root can't look into the folder where the user's copy is mounted.
pub fn elevate(exe: &Path, args: &[&str], _prompt: &str) -> Result<()> {
    let mut command = Command::new(PKEXEC);
    command.arg("--disable-internal-agent");
    match program() {
        Some(Program::AppImage(file)) => {
            if std::env::var_os("APPDIR").is_some_and(|d| d.to_string_lossy().contains(UNPACKED)) {
                // No FUSE here.
                let tmp = format!("TMPDIR={UNPACK_IN}");
                command.args(["/usr/bin/env", &tmp, "APPIMAGE_EXTRACT_AND_RUN=1"]);
            }
            command.arg(file)
        }
        _ => command.arg(exe),
    };
    let out = command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::Io(PKEXEC.into(), e))?;
    let text = |b: &[u8]| {
        String::from_utf8_lossy(b)
            .trim()
            .chars()
            .take(300)
            .collect::<String>()
    };
    outcome(out.status.code(), &text(&out.stdout), &text(&out.stderr))
}

fn outcome(code: Option<i32>, stdout: &str, stderr: &str) -> Result<()> {
    Err(match code {
        Some(0) => return Ok(()),
        Some(126) => Error::Cancelled,
        Some(127) if stderr.contains("No authentication agent") => failed(
            "Nothing on this desktop can ask for the administrator password. Start a polkit authentication agent \
             (such as polkit-gnome) and try again",
        ),
        Some(127) if stderr.contains("Not authorized") => {
            failed("Administrator rights were not granted")
        }
        _ if !stdout.is_empty() => failed(stdout),
        _ if !stderr.is_empty() => failed(stderr),
        _ => failed("The administrator command failed"),
    })
}

// ------------------------------------------------------------------------------------------------- notes

pub fn notes() -> Vec<Note> {
    let mut notes = vec![];
    // GDM falls back to X11 where Wayland doesn't work. The last login screen tells.
    let seen_x11 = || {
        let report = Layout::system().report();
        report.is_some_and(|r| r.error.as_deref() != Some(WAYLAND))
    };
    if wayland_login(Path::new("/")) && !seen_x11() {
        notes.push(Note::WaylandLogin);
    }
    if root_is_locked() {
        notes.push(Note::DiskEncryption);
    }
    notes
}

/// Values of `key` in ini files, in order; commented lines don't count.
fn settings(files: &[PathBuf], key: &str) -> Vec<String> {
    let text = |f| std::fs::read_to_string(f).unwrap_or_default();
    files
        .iter()
        .flat_map(|f| {
            text(f)
                .lines()
                .filter_map(|l| setting(l, key))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn setting(line: &str, key: &str) -> Option<String> {
    let (k, value) = line.split_once('=')?;
    (k.trim() == key).then(|| value.trim().to_ascii_lowercase())
}

/// Whether the display manager's login screen runs on Wayland. False when unsure.
fn wayland_login(root: &Path) -> bool {
    let unit = std::fs::read_link(root.join("etc/systemd/system/display-manager.service"));
    let unit = unit.unwrap_or_default();
    match unit.file_stem().and_then(|n| n.to_str()) {
        Some("gdm" | "gdm3") => {
            // GDM writes the ones in /run itself, on hardware where Wayland does not work.
            let files = [
                "etc/gdm3/custom.conf",
                "etc/gdm3/daemon.conf",
                "etc/gdm/custom.conf",
                "run/gdm3/custom.conf",
                "run/gdm/custom.conf",
            ]
            .map(|f| root.join(f));
            let off = |v: &String| v == "false" || v == "0";
            let xorg = |v: &String| v.ends_with("xorg");
            !settings(&files, "WaylandEnable").iter().any(off)
                && !settings(&files, "PreferredDisplayServer").iter().any(xorg)
        }
        Some("sddm") => {
            let mut files = vec![];
            for dir in ["usr/lib/sddm/sddm.conf.d", "etc/sddm.conf.d"] {
                let entries = std::fs::read_dir(root.join(dir))
                    .into_iter()
                    .flatten()
                    .flatten();
                let mut found: Vec<PathBuf> = entries.map(|e| e.path()).collect();
                found.sort();
                files.extend(found);
            }
            files.push(root.join("etc/sddm.conf"));
            settings(&files, "DisplayServer")
                .last()
                .is_some_and(|v| v == "wayland")
        }
        _ => false,
    }
}

/// The root file system is on LUKS and nothing says that the TPM unlocks it.
fn root_is_locked() -> bool {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let device = root_device(&read("/proc/self/mountinfo")).and_then(|d| d.canonicalize().ok());
    let Some(name) = device.as_deref().and_then(Path::file_name) else {
        return false;
    };
    on_luks(&Path::new("/sys/class/block").join(name), 8)
        && !read("/etc/crypttab").contains("tpm2-device")
        && !read("/proc/cmdline").contains("tpm2-device")
}

fn root_device(mountinfo: &str) -> Option<PathBuf> {
    let root = mountinfo
        .lines()
        .rfind(|l| l.split(' ').nth(4) == Some("/"))?;
    let source = root.split_once(" - ")?.1.split(' ').nth(1)?;
    source.starts_with("/dev/").then(|| source.into())
}

/// Follows LVM, RAID and the like down to the devices below.
fn on_luks(block: &Path, depth: u8) -> bool {
    let uuid = std::fs::read_to_string(block.join("dm/uuid")).unwrap_or_default();
    let below = || {
        std::fs::read_dir(block.join("slaves"))
            .into_iter()
            .flatten()
            .flatten()
    };
    uuid.starts_with("CRYPT-LUKS") || depth > 0 && below().any(|e| on_luks(&e.path(), depth - 1))
}

// ---------------------------------------------------------------------------------------------- sessions

fn field<'a>(file: &'a str, key: &str) -> Option<&'a str> {
    let value = file
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?;
    Some(value.trim_matches('"')).filter(|v| !v.is_empty())
}

pub fn session() -> Session {
    static MINE: OnceLock<PathBuf> = OnceLock::new();
    let file = match MINE.get() {
        Some(file) => file,
        None => match own_session(Path::new(LOGIND)) {
            Some(file) => MINE.get_or_init(|| file),
            None => return Session::Active,
        },
    };
    match std::fs::read_to_string(file) {
        Ok(s) if field(&s, "ACTIVE") == Some("0") => Session::Background,
        // Logged out; this process is what is left.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Session::Background,
        _ => Session::Active,
    }
}

/// logind's file about the session of this process.
fn own_session(logind: &Path) -> Option<PathBuf> {
    let file = |id: &str| Some(logind.join("sessions").join(id)).filter(|f| f.is_file());
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    if let Some(id) = scope(&cgroup) {
        return file(id);
    }
    if let Some(found) = std::env::var("XDG_SESSION_ID")
        .ok()
        .and_then(|id| file(&id))
    {
        return Some(found);
    }
    // Apps that the desktop starts through `systemd --user` belong to the user, not to a session: take the one on
    // the same display.
    let user = std::fs::read_to_string(logind.join("users").join(user_id())).ok()?;
    let found = file(field(&user, "DISPLAY")?)?;
    let session = std::fs::read_to_string(&found).ok()?;
    let display = std::env::var("DISPLAY").ok();
    let same = field(&session, "DISPLAY").is_none_or(|d| display.as_deref() == Some(d));
    let graphical = matches!(field(&session, "TYPE"), Some("x11" | "wayland" | "mir"));
    (graphical && same).then_some(found)
}

/// Id of the session a process in `cgroup` belongs to.
fn scope(cgroup: &str) -> Option<&str> {
    let mut parts = cgroup.split(['/', '\n']);
    parts.find_map(|p| p.strip_prefix("session-")?.strip_suffix(".scope"))
}

/// The login screen that is on the screen right now.
#[derive(Debug, PartialEq)]
struct Greeter {
    session: String,
    uid: u32,
    wayland: bool,
}

pub fn at_login_screen() -> bool {
    greeter(Path::new(LOGIND)).is_some()
}

fn greeter(logind: &Path) -> Option<Greeter> {
    let seat = std::fs::read_to_string(logind.join("seats/seat0")).ok()?;
    let id = field(&seat, "ACTIVE")?;
    let session = std::fs::read_to_string(logind.join("sessions").join(id)).ok()?;
    if field(&session, "CLASS") != Some("greeter") || field(&session, "STATE") == Some("closing") {
        return None;
    }
    Some(Greeter {
        session: id.to_string(),
        uid: field(&session, "UID")?.parse().ok()?,
        wayland: matches!(field(&session, "TYPE"), Some("wayland" | "mir")),
    })
}

#[derive(Clone, Debug, PartialEq)]
struct Screen {
    display: String,
    authority: Option<PathBuf>,
}

fn processes() -> impl Iterator<Item = PathBuf> {
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    entries
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .map(|e| e.path())
}

fn uid_of(process: &Path) -> Option<u32> {
    std::fs::metadata(process).ok().map(|m| m.uid())
}

/// Entries of a NUL separated file in /proc.
fn entries(file: PathBuf) -> Vec<String> {
    let body = std::fs::read(file).unwrap_or_default();
    body.split(|&b| b == 0)
        .map(|e| String::from_utf8_lossy(e).into_owned())
        .collect()
}

/// Display and X authority of a greeter, as its own programs have them in their environment.
fn screen_of(greeter: &Greeter) -> Option<Screen> {
    if greeter.wayland {
        return None;
    }
    let mut found = None;
    for process in processes().filter(|p| uid_of(p) == Some(greeter.uid)) {
        let env = entries(process.join("environ"));
        let var = |key| env.iter().find_map(|e| field(e, key)).map(str::to_string);
        let Some(display) = var("DISPLAY").filter(|d| d.starts_with(':')) else {
            continue;
        };
        let screen = Screen {
            display,
            authority: var("XAUTHORITY").map(PathBuf::from),
        };
        let cgroup = std::fs::read_to_string(process.join("cgroup")).unwrap_or_default();
        if scope(&cgroup) == Some(&greeter.session) && screen.authority.is_some() {
            return Some(screen);
        }
        // GDM runs parts of its greeter outside the session.
        found = found
            .filter(|f: &Screen| f.authority.is_some())
            .or(Some(screen));
    }
    let mut screen = found?;
    if screen.authority.is_none() {
        screen.authority = server_authority(&screen.display, greeter.uid);
    }
    Some(screen)
}

/// The `-auth` file of the X server for `display`.
fn server_authority(display: &str, uid: u32) -> Option<PathBuf> {
    let servers: Vec<Vec<String>> = processes()
        .filter(|p| uid_of(p).is_some_and(|u| u == 0 || u == uid))
        .map(|p| entries(p.join("cmdline")))
        .filter(|args| {
            let program = args.first().and_then(|a| Path::new(a).file_name());
            program.is_some_and(|n| n.to_string_lossy().starts_with('X'))
        })
        .collect();
    authority_in(&servers, display)
}

fn authority_in(servers: &[Vec<String>], display: &str) -> Option<PathBuf> {
    // A server that chose its display itself (-displayfd) doesn't name it.
    let named = servers
        .iter()
        .find(|args| args.iter().any(|a| a == display));
    let args = named.or(if let [only] = servers {
        Some(only)
    } else {
        None
    })?;
    let at = args.iter().position(|a| a == "-auth")?;
    args.get(at + 1).map(PathBuf::from)
}

// ----------------------------------------------------------------------------------------------- the service

struct Host {
    session: String,
    child: Child,
    since: Instant,
}

/// Which file a path names, to notice that a package update replaced it.
fn stamp(exe: &Path) -> Option<(u64, u64, i64)> {
    let m = std::fs::metadata(exe).ok()?;
    Some((m.dev(), m.ino(), m.mtime()))
}

pub fn run_service() -> Result<()> {
    become_root()?;
    let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    let started_as = stamp(&exe);
    let stop = prepare_login_host();
    let mut host: Option<Host> = None;
    // The login screen seen last: since when, when to try next, how long to wait after that, problem reported.
    let mut seen = String::new();
    let (mut since, mut next, mut pause) = (Instant::now(), Instant::now(), MIN_PAUSE);
    let mut told = false;
    let mut awake: Option<KeepAwake> = None;
    let mut settings_read: Option<Instant> = None;

    while !stop.requested() {
        if settings_read.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            settings_read = Some(Instant::now());
            keep_awake(&mut awake);
        }
        let greeter = greeter(Path::new(LOGIND));
        let current = greeter.as_ref().map(|g| g.session.as_str());
        if let Some(h) = host.take_if(|h| current != Some(&h.session)) {
            tracing::info!("the login screen is gone");
            end(h.child);
        }
        if let Some(h) = &mut host
            && let Ok(Some(status)) = h.child.try_wait()
        {
            tracing::warn!("the login screen host ended: {status}");
            report_failure(status);
            if h.since.elapsed() >= MAX_PAUSE {
                pause = MIN_PAUSE;
            }
            next = Instant::now() + pause;
            pause = (pause * 2).min(MAX_PAUSE);
            host = None;
        }
        if let Some(greeter) = &greeter {
            if greeter.session != seen {
                seen = greeter.session.clone();
                (since, next, pause) = (Instant::now(), Instant::now(), MIN_PAUSE);
                told = false;
            }
            if host.is_none() && Instant::now() >= next {
                if stamp(&exe) != started_as {
                    tracing::info!("the app was updated, starting again");
                    if let Some(awake) = &awake {
                        awake.stop(true);
                    }
                    // In place: seen from the app, the service is there all the time.
                    let e = Command::new(&exe).arg(crate::SERVICE_ARG).exec();
                    return Err(Error::Io(exe.display().to_string(), e));
                }
                match screen_of(greeter) {
                    Some(screen) => {
                        tracing::info!("login screen {seen} on {}", screen.display);
                        let child = start_host(&exe, &screen)
                            .map_err(|e| Error::Io(exe.display().to_string(), e))?;
                        host = Some(Host {
                            session: seen.clone(),
                            child,
                            since: Instant::now(),
                        });
                    }
                    None if !told && (greeter.wayland || since.elapsed() >= GREETER_START) => {
                        told = true;
                        let why = if greeter.wayland {
                            WAYLAND
                        } else {
                            "The login screen has no X11 display"
                        };
                        tracing::warn!("{why}");
                        store::write_report(false, Some(why.into()));
                    }
                    None => {}
                }
            }
        }
        // Quicker while hosting: what comes next on the screen may be another user's desktop.
        let every = if host.is_some() { 250 } else { 1000 };
        std::thread::sleep(Duration::from_millis(every));
    }
    if let Some(h) = host {
        end(h.child);
    }
    if let Some(awake) = awake {
        awake.stop(false);
    }
    Ok(())
}

fn start_host(exe: &Path, screen: &Screen) -> std::io::Result<Child> {
    let mut command = Command::new(exe);
    command
        .arg(crate::LOGIN_HOST_ARG)
        .env("DISPLAY", &screen.display)
        .env("XDG_SESSION_TYPE", "x11")
        .env("HOME", "/root")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("XAUTHORITY")
        .stdin(Stdio::null());
    if let Some(file) = &screen.authority {
        command.env("XAUTHORITY", file);
    }
    // SAFETY: prctl is a plain system call, allowed between fork and exec.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    command.spawn()
}

fn end(mut child: Child) {
    let asked = Instant::now();
    // SAFETY: the child has not been waited for, so the pid is still its own.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    while asked.elapsed() < GRACE {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    tracing::warn!("the login screen host did not end in time");
    let _ = child.kill();
    if let Ok(status) = child.wait() {
        report_failure(status);
    }
}

/// Unless the host could still say itself what went wrong.
fn report_failure(status: ExitStatus) {
    let told = Layout::system()
        .report()
        .is_some_and(|r| !r.online && r.error.is_some());
    if status.signal().is_some() || !status.success() && !told {
        store::write_report(
            false,
            Some(format!("The login screen host stopped: {status}")),
        );
    }
}

pub fn restart_computer() -> Result<()> {
    run("systemctl", &["reboot"]).map(drop)
}

pub fn secure_attention() -> Result<()> {
    Err(Error::Unsupported("Ctrl+Alt+Del exists only on Windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, body) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        dir
    }

    #[test]
    fn only_packages_and_appimages_can_be_a_service() {
        let some = |p: &str| Some(PathBuf::from(p));
        let mounted = Path::new("/tmp/.mount_RemoteAbc/usr/bin/remotecontrol");
        assert_eq!(
            program_of(
                mounted,
                some("/home/a/R.AppImage"),
                some("/tmp/.mount_RemoteAbc")
            ),
            Some(Program::AppImage("/home/a/R.AppImage".into()))
        );
        let sh = Path::new("/bin/sh").canonicalize().unwrap();
        assert_eq!(
            program_of(
                &sh,
                some("/home/a/Terminal.AppImage"),
                some("/tmp/.mount_TermAbc")
            ),
            Some(Program::Package(sh.clone())),
            "started from another AppImage"
        );
        let dir = tree(&[("remotecontrol", "")]);
        assert_eq!(
            program_of(&dir.path().join("remotecontrol"), None, None),
            None
        );
    }

    #[test]
    fn the_unit_runs_the_program() {
        let package = unit(Path::new("/usr/bin/remotecontrol"), false);
        assert!(package.contains("\nExecStart=\"/usr/bin/remotecontrol\" --service\n"));
        assert!(!package.contains("APPIMAGE"));
        let copy = unit(Path::new("/var/lib/x/100%.AppImage"), true);
        assert!(copy.contains("100%%.AppImage"));
        assert!(copy.contains("\nEnvironment=APPIMAGE_EXTRACT_AND_RUN=1\nRestart=always\n"));
    }

    #[test]
    fn the_copy_of_an_appimage_has_its_own_rights() {
        let dir = tree(&[("app", "contents")]);
        let (from, to) = (dir.path().join("app"), dir.path().join("copy"));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
        let set = |mode| std::fs::set_permissions(&from, std::fs::Permissions::from_mode(mode));
        set(0o6777).unwrap();
        assert_eq!(mode(&from), 0o6777);
        copy_appimage(&from, &to).unwrap();
        assert_eq!(mode(&to), 0o755);
        assert_eq!(std::fs::read(&to).unwrap(), b"contents");
        std::os::unix::fs::symlink(&from, dir.path().join("link")).unwrap();
        assert!(copy_appimage(&dir.path().join("link"), &to).is_err());
    }

    #[test]
    fn what_pkexec_says() {
        let said = |code, out, err| match outcome(Some(code), out, err) {
            Ok(()) => "ok".to_string(),
            Err(e) => e.to_string(),
        };
        let prefix = "Error executing command as another user:";
        assert_eq!(said(0, "noise", ""), "ok");
        assert!(matches!(outcome(Some(126), "", ""), Err(Error::Cancelled)));
        let no_agent = format!("{prefix} No authentication agent found.");
        assert!(said(127, "", &no_agent).contains("polkit authentication agent"));
        let refused = format!("{prefix} Not authorized\n\nThis incident has been reported.");
        assert_eq!(
            said(127, "", &refused),
            "Administrator rights were not granted"
        );
        assert_eq!(said(1, "unknown user", "gtk noise"), "unknown user");
        assert_eq!(
            said(127, "", "Cannot mount AppImage"),
            "Cannot mount AppImage"
        );
    }

    #[test]
    fn finds_the_login_screen() {
        let seat = "# This is private data. Do not parse.\nIS_SEAT0=1\nACTIVE=c1\nACTIVE_UID=113\n";
        let session = |class: &str, state: &str, kind: &str| {
            format!(
                "UID=113\nUSER=lightdm\nACTIVE=1\nSTATE={state}\nTYPE={kind}\nCLASS={class}\nSEAT=seat0\n"
            )
        };
        let see = |seat: &str, session: &str| {
            greeter(tree(&[("seats/seat0", seat), ("sessions/c1", session)]).path())
        };
        let x11 = Greeter {
            session: "c1".into(),
            uid: 113,
            wayland: false,
        };
        assert_eq!(see(seat, &session("greeter", "active", "x11")), Some(x11));
        assert!(
            see(seat, &session("greeter", "active", "wayland"))
                .unwrap()
                .wayland
        );
        assert_eq!(see(seat, &session("greeter", "closing", "x11")), None);
        assert_eq!(see(seat, &session("user", "active", "x11")), None);
        assert_eq!(
            see("IS_SEAT0=1\n", &session("greeter", "online", "x11")),
            None
        );
        assert_eq!(greeter(Path::new("/nonexistent")), None);
    }

    #[test]
    fn session_of_a_process() {
        assert_eq!(
            scope("0::/user.slice/user-1000.slice/session-3.scope\n"),
            Some("3")
        );
        assert_eq!(
            scope("1:name=systemd:/user.slice/session-c12.scope/app\n0::/\n"),
            Some("c12")
        );
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app.scope\n";
        assert_eq!(scope(app), None);
        assert_eq!(own_session(Path::new("/nonexistent")), None);
    }

    #[test]
    fn x_authority_of_a_server() {
        let args = |line: &str| line.split(' ').map(str::to_string).collect::<Vec<_>>();
        let lightdm =
            args("/usr/lib/xorg/Xorg -core :0 -seat seat0 -auth /run/lightdm/root/:0 vt7");
        let gdm = args("/usr/lib/xorg/Xorg vt1 -displayfd 3 -auth /run/user/120/gdm/Xauthority");
        let of = |servers: &[_], display| {
            authority_in(servers, display).map(|p| p.display().to_string())
        };
        assert_eq!(
            of(std::slice::from_ref(&gdm), ":0").unwrap(),
            "/run/user/120/gdm/Xauthority"
        );
        let both = [gdm, lightdm];
        assert_eq!(of(&both, ":0").unwrap(), "/run/lightdm/root/:0");
        assert_eq!(of(&both, ":1"), None);
    }

    #[test]
    fn wayland_login_screens() {
        let on = |unit: &str, files: &[(&str, &str)]| {
            let root = tree(files);
            let link = root
                .path()
                .join("etc/systemd/system/display-manager.service");
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(format!("/usr/lib/systemd/system/{unit}"), link).unwrap();
            wayland_login(root.path())
        };
        let gdm = "etc/gdm3/custom.conf";
        assert!(on(
            "gdm3.service",
            &[(gdm, "[daemon]\n#WaylandEnable=false\n")]
        ));
        assert!(!on(
            "gdm3.service",
            &[(gdm, "[daemon]\nWaylandEnable=false\n")]
        ));
        assert!(!on(
            "gdm.service",
            &[("run/gdm/custom.conf", "WaylandEnable = False\n")]
        ));
        assert!(!on(
            "gdm.service",
            &[("etc/gdm/custom.conf", "PreferredDisplayServer=xorg\n")]
        ));
        let vendor = (
            "usr/lib/sddm/sddm.conf.d/wayland.conf",
            "[General]\nDisplayServer=wayland\n",
        );
        assert!(on("sddm.service", &[vendor]));
        assert!(!on(
            "sddm.service",
            &[vendor, ("etc/sddm.conf", "DisplayServer=x11\n")]
        ));
        assert!(!on("sddm.service", &[]));
        assert!(!on("lightdm.service", &[]));
        assert!(!wayland_login(Path::new("/nonexistent")));
    }

    #[test]
    fn disk_encryption_below_the_root_file_system() {
        let mounts = "22 1 0:21 / /proc rw - proc proc rw\n\
                      1 0 253:1 / / rw,relatime shared:1 - ext4 /dev/mapper/vg-root rw\n";
        assert_eq!(root_device(mounts), Some("/dev/mapper/vg-root".into()));
        assert_eq!(root_device("1 0 0:30 / / rw - overlay overlay rw\n"), None);
        let blocks = tree(&[
            ("dm-1/dm/uuid", "LVM-abc\n"),
            ("dm-1/slaves/dm-0/dm/uuid", "CRYPT-LUKS2-0123-luks\n"),
            ("dm-2/dm/uuid", "LVM-def\n"),
            ("dm-2/slaves/sda3/size", "1\n"),
        ]);
        assert!(on_luks(&blocks.path().join("dm-1"), 8));
        assert!(!on_luks(&blocks.path().join("dm-2"), 8));
    }

    #[test]
    fn a_host_that_ignores_the_request_is_killed() {
        let sh = |script: &str| {
            Command::new("/bin/sh")
                .args(["-c", script])
                .spawn()
                .unwrap()
        };
        let asked = Instant::now();
        end(sh("exec sleep 30"));
        assert!(asked.elapsed() < Duration::from_secs(2));
        let asked = Instant::now();
        let child = sh("trap '' TERM; while :; do sleep 0.1; done");
        std::thread::sleep(Duration::from_millis(300));
        end(child);
        assert!(asked.elapsed() >= GRACE && asked.elapsed() < GRACE * 2);
    }

    #[test]
    fn this_computer() {
        println!("{:?} {:?} {:?}", unsupported(), notes(), session());
    }
}
