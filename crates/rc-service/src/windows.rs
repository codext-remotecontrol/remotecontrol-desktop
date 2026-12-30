//! Windows: a LocalSystem service that runs a copy of the app in the console session while that shows the sign-in or
//! lock screen. Everything is in one folder in Program Files, where only administrators can write; in ProgramData
//! any user could have prepared it.

use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::Duration;

use ::windows::Win32::Foundation::{
    ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, HANDLE, HWND, WAIT_TIMEOUT,
};
use ::windows::Win32::Security::SE_SHUTDOWN_NAME;
use ::windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_TYPE_DISK, GetFileType,
    SECURITY_IDENTIFICATION,
};
use ::windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use ::windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, REG_DWORD, RRF_RT_ANY, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use ::windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTS_SESSIONSTATE_LOCK, WTSFreeMemory, WTSGetActiveConsoleSessionId,
    WTSINFOEXW, WTSQuerySessionInformationW, WTSQueryUserToken, WTSSessionInfoEx,
};
use ::windows::Win32::System::Shutdown::{InitiateSystemShutdownExW, SHTDN_REASON_FLAG_PLANNED};
use ::windows::Win32::System::Threading::{
    GetCurrentProcessId, GetExitCodeProcess, WaitForSingleObject,
};
use ::windows::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
};
use ::windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use ::windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::{Error, Installed, Layout, Note, Result, Session, failed, newer, seal};

#[path = "windows/security.rs"]
mod security;
#[path = "windows/service.rs"]
mod service;
#[path = "windows/signature.rs"]
mod signature;

pub use service::{prepare_login_host, registered, run as run_service, running, secure_attention};

const EXE: &str = "remotecontrol.exe";
const NEW_EXE: &str = "new.exe";
const OLD_EXE: &str = "old-";
/// Only our own signed app may replace the service's copy without the administrator.
const PUBLISHER: &str = "Codext GmbH";
const MAX_EXE: u64 = 512 * 1024 * 1024;

fn own(handle: HANDLE) -> OwnedHandle {
    // SAFETY: only used on handles just returned by a function that leaves closing them to us.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn win(what: &str) -> impl FnOnce(::windows::core::Error) -> Error + '_ {
    move |e| failed(format!("{what}: {e}"))
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |e| Error::Io(path.display().to_string(), e)
}

pub fn base_dir() -> PathBuf {
    let programs = unsafe {
        SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None)
            .ok()
            .and_then(|path| {
                let text = path.to_string().ok();
                CoTaskMemFree(Some(path.0.cast()));
                text
            })
    };
    PathBuf::from(programs.unwrap_or_else(|| r"C:\Program Files".into()))
        .join("RemoteControl Service")
}

pub fn unsupported() -> Option<&'static str> {
    None
}

pub fn user_id() -> String {
    security::user_sid().unwrap_or_default()
}

pub fn notes() -> Vec<Note> {
    vec![]
}

// ---------------------------------------------------------------------------------------------------- sessions

/// Whether session `id` shows the sign-in or lock screen; `None` when Windows doesn't tell.
fn at_login(id: u32) -> Option<bool> {
    let mut buf = PWSTR::null();
    let mut len = 0;
    unsafe {
        WTSQuerySessionInformationW(None, id, WTSSessionInfoEx, &mut buf, &mut len).ok()?;
        let info =
            (len as usize >= size_of::<WTSINFOEXW>()).then(|| buf.0.cast::<WTSINFOEXW>().read());
        WTSFreeMemory(buf.0.cast());
        let info = info.filter(|i| i.Level == 1)?.Data.WTSInfoExLevel1;
        let (user, flags) = (info.UserName, info.SessionFlags);
        Some(user[0] == 0 || flags == WTS_SESSIONSTATE_LOCK as i32)
    }
}

pub fn session() -> Session {
    let mut mine = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut mine) }.is_err() {
        return Session::Active;
    }
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    if at_login(mine) == Some(true) {
        Session::LoginScreen
    } else if mine == console {
        Session::Active
    } else if at_login(console) == Some(true) {
        Session::LoginScreen
    } else {
        Session::Background
    }
}

pub fn at_login_screen() -> bool {
    session() == Session::LoginScreen
}

/// Only the system may ask. The session of the host itself says nothing: another one may be on the screen by now.
pub fn owner_follows(owner: &str) -> bool {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    if at_login(console) == Some(true) {
        return true;
    }
    let mut token = HANDLE::default();
    let sid = unsafe {
        WTSQueryUserToken(console, &mut token)
            .and_then(|()| security::sid_of(HANDLE(own(token).as_raw_handle())))
    };
    sid.is_ok_and(|sid| sid == owner)
}

// ------------------------------------------------------------------------------------------------ installation

/// The administrator prompt hands no output back. So the reason of a failure is in the service's folder for a moment,
/// where only administrators can have written it; [`elevate`] looks for it while it waits.
fn error_file() -> PathBuf {
    base_dir().join("error.txt")
}

fn explain(e: &Error) {
    if std::fs::write(error_file(), e.to_string()).is_ok() {
        std::thread::sleep(Duration::from_secs(1));
        let _ = std::fs::remove_file(error_file());
    }
}

pub fn elevate(exe: &Path, args: &[&str], _prompt: &str) -> Result<()> {
    let (file, parameters) = (
        HSTRING::from(exe.as_os_str()),
        HSTRING::from(args.join(" ")),
    );
    let mut run = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: HWND::default(),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let (mut code, mut reason) = (0, None);
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let started = ShellExecuteExW(&mut run);
        if com.is_ok() {
            CoUninitialize();
        }
        started.map_err(|e| match e.code() {
            code if code == ERROR_CANCELLED.to_hresult() => Error::Cancelled,
            _ => win("administrator rights")(e),
        })?;
        let process = own(run.hProcess);
        while WaitForSingleObject(raw(&process), 100) == WAIT_TIMEOUT {
            reason = std::fs::read_to_string(error_file()).ok().or(reason);
        }
        GetExitCodeProcess(raw(&process), &mut code).map_err(win("administrator rights"))?;
    }
    if code == 0 {
        return Ok(());
    }
    Err(failed(reason.unwrap_or_else(|| {
        format!("RemoteControl ended with error {code:#x} as administrator")
    })))
}

pub fn install(owner: &str, version: &str) -> Result<()> {
    security::own_as_administrators().map_err(win("administrator rights are needed"))?;
    let owner = security::account_sid(owner).ok_or_else(|| failed("unknown user"))?;
    let layout = Layout::system();
    let before = layout
        .installed()
        .filter(|i| i.owner == owner && service::registered());
    put_in_place(&layout, &owner, version, before.is_some()).inspect_err(|e| {
        explain(e);
        let undone = match &before {
            Some(before) => restore(&layout, before),
            None => remove_service(&layout),
        };
        if let Err(e) = undone {
            tracing::warn!("{e}");
        }
    })
}

fn put_in_place(layout: &Layout, owner: &str, version: &str, keep_inbox: bool) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    let base = &layout.base;
    let folder = |path: &Path, rights: &str| {
        security::folder(path, rights).map_err(win(&path.to_string_lossy()))
    };
    folder(base, security::BASE)?;
    folder(&layout.state(), security::PRIVATE)?;
    // Made anew for another owner, or when its owner has turned it into a link.
    let inbox = layout.inbox();
    if !(keep_inbox && std::fs::symlink_metadata(&inbox).is_ok_and(|m| m.is_dir())) {
        // Should this end halfway, the next try has to know that the folder is not the old owner's any more.
        let _ = std::fs::remove_file(layout.install_file());
        remove(&inbox)?;
        folder(&inbox, &security::inbox(owner))?;
    }
    private_key(&layout.key_file())?;

    let new = base.join(NEW_EXE);
    std::fs::copy(&exe, &new).map_err(io(&new))?;
    service::stop(base)?;
    remove_old_copies(base);
    swap_exe(base)?;
    layout.write_install(owner, version)?;
    allow_secure_attention(layout)?;
    service::register(&base.join(EXE))?;
    service::start()?;
    remove_old_copies(base);
    Ok(())
}

/// Installing over a working service failed: it goes on with the copy it had.
fn restore(layout: &Layout, before: &Installed) -> Result<()> {
    let (base, exe) = (&layout.base, layout.base.join(EXE));
    service::stop(base)?;
    if let Some(old) = old_copies(base).next() {
        let _ = std::fs::remove_file(&exe);
        std::fs::rename(old, &exe).map_err(io(&exe))?;
    }
    let _ = std::fs::remove_file(base.join(NEW_EXE));
    layout.write_install(&before.owner, &before.version)?;
    service::register(&exe)?;
    service::start()
}

pub fn uninstall() -> Result<()> {
    security::own_as_administrators().map_err(win("administrator rights are needed"))?;
    remove_service(&Layout::system()).inspect_err(explain)
}

fn remove_service(layout: &Layout) -> Result<()> {
    service::stop(&layout.base)?;
    crate::awake::release_service();
    service::delete()?;
    forbid_secure_attention(layout)?;
    // A virus scanner may still look at what just ended.
    let mut tries = 0;
    while let Err(e) = remove(&layout.base) {
        tries += 1;
        if tries == 20 {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

fn remove(folder: &Path) -> Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(folder)(e)),
        _ => Ok(()),
    }
}

/// `Layout::write_install` keeps a key that is there; one it made itself would be readable like the rest of the folder.
fn private_key(path: &Path) -> Result<()> {
    if std::fs::read(path).is_ok_and(|k| k.len() == 32) {
        return Ok(());
    }
    let _ = std::fs::remove_file(path);
    let mut file = security::private_file(path).map_err(win("the service's key"))?;
    file.write_all(&seal::generate().0).map_err(io(path))
}

/// Puts the new copy in the place of the current one, which may still be running and therefore only moves aside.
fn swap_exe(base: &Path) -> Result<()> {
    let (exe, new) = (base.join(EXE), base.join(NEW_EXE));
    let old = base.join(format!("{OLD_EXE}{:08x}.exe", rand::random::<u32>()));
    let replaces = exe.exists();
    if replaces {
        std::fs::rename(&exe, &old).map_err(io(&exe))?;
    }
    std::fs::rename(&new, &exe).map_err(|e| {
        if replaces {
            let _ = std::fs::rename(&old, &exe);
        }
        io(&exe)(e)
    })
}

fn old_copies(base: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = std::fs::read_dir(base).into_iter().flatten().flatten();
    entries
        .filter(|e| e.file_name().to_string_lossy().starts_with(OLD_EXE))
        .map(|e| e.path())
}

fn remove_old_copies(base: &Path) {
    for old in old_copies(base) {
        let _ = std::fs::remove_file(old);
    }
}

const POLICY: PCWSTR = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
const SAS_GENERATION: PCWSTR = w!("SoftwareSASGeneration");

/// Remembers that the policy is ours.
fn policy_marker(layout: &Layout) -> PathBuf {
    layout.state().join("sas-policy")
}

/// Lets services send Ctrl+Alt+Del, unless the administrator has decided about that.
fn allow_secure_attention(layout: &Layout) -> Result<()> {
    let set = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            POLICY,
            SAS_GENERATION,
            RRF_RT_ANY,
            None,
            None,
            None,
        )
    };
    if set != ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    let marker = policy_marker(layout);
    std::fs::write(&marker, b"").map_err(io(&marker))?;
    let services = 1u32;
    unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            POLICY,
            SAS_GENERATION,
            REG_DWORD.0,
            Some((&raw const services).cast()),
            size_of::<u32>() as u32,
        )
        .ok()
        .map_err(win("allowing Ctrl+Alt+Del"))
    }
}

fn forbid_secure_attention(layout: &Layout) -> Result<()> {
    if !policy_marker(layout).exists() {
        return Ok(());
    }
    match unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, POLICY, SAS_GENERATION) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        done => done.ok().map_err(win("the policy for Ctrl+Alt+Del")),
    }
}

// ------------------------------------------------------------------------------------------ the host as SYSTEM

/// Opens a file from a folder another user controls: a plain file, never a link or a pipe.
pub fn open_untrusted(path: &Path) -> std::io::Result<File> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        // Their folder can lead to a pipe of theirs, which must not get to act as SYSTEM.
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(path)?;
    let plain = unsafe { GetFileType(raw(&file)) } == FILE_TYPE_DISK
        && file.metadata().is_ok_and(|m| {
            m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        });
    if plain {
        Ok(file)
    } else {
        Err(std::io::Error::other("not a file"))
    }
}

pub fn restart_computer() -> Result<()> {
    unsafe {
        security::enable_privilege(SE_SHUTDOWN_NAME)
            .and_then(|()| {
                InitiateSystemShutdownExW(None, None, 0, true, true, SHTDN_REASON_FLAG_PLANNED)
            })
            .map_err(win("restarting"))
    }
}

pub fn update_from(app: &Path, version: &str) -> bool {
    match update(app, version) {
        Ok(None) => false,
        Ok(Some(v)) => {
            tracing::info!("updated from {version} to {v}");
            true
        }
        Err(e) => {
            tracing::warn!("staying on {version}: {e}");
            false
        }
    }
}

/// Checks everything on a copy the user can neither change nor read: `app` is their choice, and we read as SYSTEM.
fn update(app: &Path, version: &str) -> Result<Option<String>> {
    if !on_local_drive(app) {
        return Err(failed("the app is not on a drive of this computer"));
    }
    let mut file = open_untrusted(app).map_err(io(app))?;
    let me = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    if same_contents(&mut file, &me).map_err(io(app))? {
        return Ok(None);
    }
    let layout = Layout::system();
    let installed = layout.installed().ok_or_else(|| failed("not installed"))?;
    let checked = layout.state().join(NEW_EXE);
    let result = (|| {
        copy(&mut file, &checked).map_err(io(&checked))?;
        signature::verify(&checked, PUBLISHER)?;
        let Some(new) = signature::product_version(&checked).filter(|v| newer(v, version)) else {
            return Ok(None);
        };
        let copy = layout.base.join(NEW_EXE);
        std::fs::copy(&checked, &copy).map_err(io(&copy))?;
        swap_exe(&layout.base)?;
        // The service starts itself again when it sees the other version.
        layout.write_install(&installed.owner, &new)?;
        Ok(Some(new))
    })();
    let _ = std::fs::remove_file(&checked);
    result
}

/// SYSTEM signs in to a server with the computer's own account, so nobody gets to choose one for it.
fn on_local_drive(path: &Path) -> bool {
    path.is_absolute()
        && matches!(
            path.components().next(),
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
}

fn same_contents(file: &mut File, other: &Path) -> std::io::Result<bool> {
    let mut other = File::open(other)?;
    if file.metadata()?.len() != other.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = file.read(&mut a)?;
        if n == 0 {
            return Ok(true);
        }
        other.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

fn copy(from: &mut File, to: &Path) -> std::io::Result<()> {
    use std::io::Seek;
    from.rewind()?;
    let mut to = File::create(to)?;
    if std::io::copy(&mut from.take(MAX_EXE + 1), &mut to)? > MAX_EXE {
        return Err(std::io::Error::other("too large"));
    }
    to.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PWSH: &str = r"C:\Program Files\PowerShell\7\pwsh.exe";

    #[test]
    fn knows_this_user_and_session() {
        assert!(security::account_sid(&user_id()).is_some(), "{}", user_id());
        assert_eq!(security::account_sid("S-1-1-0"), None);
        assert_eq!(security::account_sid("S-1-5-32-545"), None);
        assert_eq!(security::account_sid("nonsense"), None);
        assert!(base_dir().ends_with("RemoteControl Service"));
        println!("{:?}", session());
    }

    #[test]
    fn opens_only_plain_files_for_the_service() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(open_untrusted(&file).is_ok());
        assert!(open_untrusted(dir.path()).is_err());
        assert!(open_untrusted(Path::new(r"\\.\pipe\InitShutdown")).is_err());
        let link = dir.path().join("link");
        // Needs the developer mode or an administrator.
        if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
            assert_eq!(std::fs::read(&link).unwrap(), b"x");
            assert!(open_untrusted(&link).is_err());
        }
    }

    #[test]
    fn only_local_paths() {
        assert!(on_local_drive(Path::new(r"C:\Users\me\remotecontrol.exe")));
        assert!(on_local_drive(Path::new(
            r"\\?\C:\Users\me\remotecontrol.exe"
        )));
        for path in [
            r"\\server\share\a.exe",
            r"\\?\UNC\server\share\a.exe",
            r"\\.\pipe\a",
            r"C:a.exe",
            r"\a.exe",
            "",
        ] {
            assert!(!on_local_drive(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn compares_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, body: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            path
        };
        let long = vec![7u8; (1 << 20) + 5];
        let mut other = long.clone();
        *other.last_mut().unwrap() = 8;
        let (a, b, c) = (file("a", &long), file("b", &long), file("c", &other));
        let same = |x: &Path, y: &Path| same_contents(&mut File::open(x).unwrap(), y).unwrap();
        assert!(same(&a, &b) && !same(&a, &c) && !same(&a, &file("d", b"short")));
    }

    #[test]
    fn swapping_works_while_the_old_copy_runs() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        std::fs::copy(r"C:\Windows\System32\ping.exe", base.join(EXE)).unwrap();
        let mut old = std::process::Command::new(base.join(EXE))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::fs::write(base.join(NEW_EXE), b"new").unwrap();
        swap_exe(base).unwrap();
        assert_eq!(std::fs::read(base.join(EXE)).unwrap(), b"new");
        assert!(swap_exe(base).is_err(), "nothing new");
        assert_eq!(std::fs::read(base.join(EXE)).unwrap(), b"new");
        old.kill().unwrap();
        old.wait().unwrap();
        remove_old_copies(base);
        assert_eq!(std::fs::read_dir(base).unwrap().count(), 1);
    }

    #[test]
    fn checks_the_publisher_and_version_of_a_file() {
        let me = std::env::current_exe().unwrap();
        assert!(signature::verify(&me, PUBLISHER).is_err());
        assert_eq!(signature::product_version(&me), None);
        if !Path::new(PWSH).exists() {
            return;
        }
        signature::verify(Path::new(PWSH), "Microsoft Corporation").unwrap();
        assert!(signature::verify(Path::new(PWSH), "Microsoft").is_err());
        assert!(signature::product_version(Path::new(PWSH)).is_some());
        let dir = tempfile::tempdir().unwrap();
        let changed = dir.path().join("pwsh.exe");
        let mut body = std::fs::read(PWSH).unwrap();
        let middle = body.len() / 2;
        body[middle] ^= 1;
        std::fs::write(&changed, body).unwrap();
        assert!(signature::verify(&changed, "Microsoft Corporation").is_err());
    }
}
