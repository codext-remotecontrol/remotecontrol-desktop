//! macOS: a launch agent for the LoginWindow session. launchd runs it as root whenever the login window is on the
//! screen (after a restart, after logging out, when switching users) and ends it when someone logs in.
//!
//! It runs a copy of the app that belongs to root, since the user can change the one in /Applications. The copy has
//! the same signature, so the screen recording and accessibility permissions of the app count for it too.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};

use crate::unix::{become_root, folders, run};
use crate::{Error, Layout, Note, Result, Session, failed, newer, store};

pub use crate::unix::{open_untrusted, stop_on_signal as prepare_login_host, user_id};

const BASE: &str = "/Library/Application Support/de.codext.remotecontrol.service";
const AGENT: &str = "/Library/LaunchAgents/de.codext.remotecontrol.login.plist";
const LABEL: &str = "de.codext.remotecontrol.login";
const APP: &str = "RemoteControl.app";
/// Only our own signed app may replace the service's copy without the administrator.
const SIGNED_BY_US: &str = "=identifier \"de.codext.remotecontrol\" and anchor apple generic and \
     certificate 1[field.1.2.840.113635.100.6.2.6] exists and \
     certificate leaf[field.1.2.840.113635.100.6.1.13] exists and \
     certificate leaf[subject.OU] = \"STSYBH724K\"";

pub fn base_dir() -> PathBuf {
    PathBuf::from(BASE)
}

fn bundle_of(exe: &Path) -> Option<&Path> {
    let bundle = exe.parent()?.parent()?.parent()?;
    (bundle.extension()? == "app").then_some(bundle)
}

pub fn unsupported() -> Option<&'static str> {
    let exe = std::env::current_exe().ok()?;
    match bundle_of(&exe) {
        None => Some("Only the installed app can do this"),
        Some(b)
            if b.starts_with("/Volumes") || b.to_string_lossy().contains("/AppTranslocation/") =>
        {
            Some("Move RemoteControl to the Applications folder first")
        }
        Some(_) => None,
    }
}

pub fn registered() -> bool {
    Path::new(AGENT).exists()
}

/// launchd starts the agent when the login window comes up.
pub fn running() -> bool {
    true
}

pub fn notes() -> Vec<Note> {
    let on = run("/usr/bin/fdesetup", &["status"]).is_ok_and(|s| s.contains("FileVault is On"));
    if on {
        vec![Note::DiskEncryption]
    } else {
        vec![]
    }
}

pub fn session() -> Session {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const CFDictionary;
    }
    // SAFETY: a "Copy" function: we own the result (null without a window server session).
    let dict = unsafe { CGSessionCopyCurrentDictionary() };
    let Some(dict) = std::ptr::NonNull::new(dict.cast_mut()) else {
        return Session::Background;
    };
    let dict: CFRetained<CFDictionary> = unsafe { CFRetained::from_raw(dict) };
    let key = CFString::from_static_str("kCGSSessionOnConsoleKey");
    let value = unsafe { dict.value((&*key as *const CFString).cast()) }.cast::<CFType>();
    let on_console = unsafe { value.as_ref() }.is_some_and(|v| {
        v.downcast_ref::<CFBoolean>()
            .map(|b| b.value())
            .unwrap_or_else(|| {
                v.downcast_ref::<CFNumber>()
                    .and_then(|n| n.as_i32())
                    .is_some_and(|n| n != 0)
            })
    });
    if on_console {
        Session::Active
    } else {
        Session::Background
    }
}

pub fn on_console(user: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/dev/console").is_ok_and(|m| m.uid().to_string() == user)
}

/// The console belongs to whoever is logged in on the screen, and to root at the login window.
pub fn at_login_screen() -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/dev/console").is_ok_and(|m| m.uid() == 0)
}

pub fn install(owner: &str, version: &str) -> Result<()> {
    become_root()?;
    let exe = std::env::current_exe().map_err(|e| Error::Io("this app".into(), e))?;
    let app = bundle_of(&exe).ok_or_else(|| failed("not an app"))?;
    let layout = Layout::system();
    folders(&layout, owner)?;
    copy_app(app, &layout)?;
    swap_app(&layout)?;
    layout.write_install(owner, version)?;
    store::write_file(Path::new(AGENT), agent_plist().as_bytes(), 0o644)
}

pub fn uninstall() -> Result<()> {
    become_root()?;
    release_lid();
    remove()
}

fn release_lid() {
    if let Err(e) = crate::awake::release(Path::new(BASE)) {
        tracing::warn!("{e}");
    }
}

fn remove() -> Result<()> {
    for path in [Path::new(AGENT), Path::new(BASE)] {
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
    // Running at another user's login window right now; launchd can't start it again.
    let _ = run("/usr/bin/pkill", &["-f", &format!("^{BASE}/")]);
    Ok(())
}

fn agent_plist() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>de.codext.remotecontrol</string>
	<key>LimitLoadToSessionType</key>
	<string>LoginWindow</string>
	<key>ProgramArguments</key>
	<array>
		<string>{BASE}/{APP}/Contents/MacOS/remotecontrol</string>
		<string>{arg}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<true/>
	<key>ThrottleInterval</key>
	<integer>3</integer>
	<key>ProcessType</key>
	<string>Interactive</string>
</dict>
</plist>
"#,
        arg = crate::LOGIN_HOST_ARG
    )
}

fn staged(layout: &Layout) -> PathBuf {
    layout.base.join("new").join(APP)
}

/// Copies the app into the service's folder, next to the copy in use.
fn copy_app(app: &Path, layout: &Layout) -> Result<PathBuf> {
    let to = staged(layout);
    let folder = to.parent().unwrap_or(&layout.base);
    let _ = std::fs::remove_dir_all(folder);
    crate::unix::folder(folder, 0o700, 0)?;
    let (from, target) = (app.to_string_lossy(), to.to_string_lossy());
    run("/usr/bin/ditto", &["--noqtn", "--noacl", &from, &target])?;
    run("/usr/sbin/chown", &["-RhP", "root:wheel", &target])?;
    // As root, ditto and chown keep the setuid bit the owner may have set, and the signature does not cover it.
    run("/bin/chmod", &["-RP", "a-st,go-w", &target])?;
    Ok(to)
}

fn swap_app(layout: &Layout) -> Result<()> {
    let current = layout.base.join(APP);
    let new = staged(layout);
    let old = layout.base.join("new").join("old.app");
    let io = |e| Error::Io(current.display().to_string(), e);
    if current.exists() {
        std::fs::rename(&current, &old).map_err(io)?;
    }
    std::fs::rename(&new, &current).map_err(io)?;
    let _ = std::fs::remove_dir_all(layout.base.join("new"));
    Ok(())
}

fn version_of(app: &Path) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    let args = [
        "-extract",
        "CFBundleShortVersionString",
        "raw",
        "-o",
        "-",
        plist.to_str()?,
    ];
    Some(run("/usr/bin/plutil", &args).ok()?.trim().to_string())
}

pub fn update_from(app: &Path, version: &str) -> bool {
    if !app.is_absolute() || app.extension().is_none_or(|e| e != "app") {
        return false;
    }
    if !app.exists() && app.parent().is_some_and(Path::is_dir) {
        tracing::info!("the app was removed, removing the service too");
        release_lid();
        if let Err(e) = remove() {
            tracing::warn!("{e}");
        }
        return true;
    }
    if !version_of(app).is_some_and(|v| newer(&v, version)) {
        return false;
    }
    match update(app, version) {
        Ok(v) => {
            tracing::info!("updated from {version} to {v}");
            true
        }
        Err(e) => {
            tracing::warn!("staying on {version}: {e}");
            let _ = std::fs::remove_dir_all(Layout::system().base.join("new"));
            false
        }
    }
}

/// Everything is checked on our own copy, which the user can't change any more.
fn update(app: &Path, version: &str) -> Result<String> {
    let layout = Layout::system();
    let installed = layout.installed().ok_or_else(|| failed("not installed"))?;
    let copy = copy_app(app, &layout)?;
    let path = copy.to_string_lossy();
    run(
        "/usr/bin/codesign",
        &["--verify", "--deep", "--strict", "-R", SIGNED_BY_US, &path],
    )?;
    let new = version_of(&copy)
        .filter(|v| newer(v, version))
        .ok_or_else(|| failed("not newer"))?;
    swap_app(&layout)?;
    layout.write_install(&installed.owner, &new)?;
    Ok(new)
}

pub fn run_service() -> Result<()> {
    Err(Error::Unsupported(
        "launchd starts the login screen host directly",
    ))
}

pub fn restart_computer() -> Result<()> {
    run("/sbin/shutdown", &["-r", "now"]).map(drop)
}

pub fn secure_attention() -> Result<()> {
    Err(Error::Unsupported("Ctrl+Alt+Del exists only on Windows"))
}

// ------------------------------------------------------------------------------------- administrator prompt

#[repr(C)]
struct AuthItem {
    name: *const c_char,
    len: usize,
    value: *const c_void,
    flags: u32,
}

#[repr(C)]
struct AuthItems {
    count: u32,
    items: *const AuthItem,
}

type AuthRef = *const c_void;
type ExecuteFn = unsafe extern "C" fn(
    AuthRef,
    *const c_char,
    u32,
    *const *const c_char,
    *mut *mut libc::FILE,
) -> i32;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn AuthorizationCreate(
        rights: *const AuthItems,
        env: *const AuthItems,
        flags: u32,
        auth: *mut AuthRef,
    ) -> i32;
    fn AuthorizationCopyRights(
        auth: AuthRef,
        rights: *const AuthItems,
        env: *const AuthItems,
        flags: u32,
        granted: *mut *mut AuthItems,
    ) -> i32;
    fn AuthorizationFree(auth: AuthRef, flags: u32) -> i32;
}

const AUTH_INTERACT_EXTEND_PRE: u32 = 1 | 2 | 16;
const AUTH_DESTROY: u32 = 8;
const AUTH_CANCELED: i32 = -60006;

struct Authorization(AuthRef);

impl Drop for Authorization {
    fn drop(&mut self) {
        unsafe { AuthorizationFree(self.0, AUTH_DESTROY) };
    }
}

/// Runs this app as root after the system's own password (or Touch ID) dialog, which names RemoteControl. The
/// function has been deprecated for long but is what every installer without its own package uses; should it be gone,
/// AppleScript asks instead.
pub fn elevate(exe: &Path, args: &[&str], prompt: &str) -> Result<()> {
    let sym = unsafe {
        libc::dlsym(
            libc::RTLD_DEFAULT,
            c"AuthorizationExecuteWithPrivileges".as_ptr(),
        )
    };
    if sym.is_null() {
        return elevate_with_script(exe, args, prompt);
    }
    let execute: ExecuteFn = unsafe { std::mem::transmute(sym) };

    let text = CString::new(prompt).unwrap_or_default();
    let env = [AuthItem {
        name: c"prompt".as_ptr(),
        len: text.as_bytes().len(),
        value: text.as_ptr().cast(),
        flags: 0,
    }];
    let env = AuthItems {
        count: 1,
        items: env.as_ptr(),
    };
    let right = [AuthItem {
        name: c"system.privilege.admin".as_ptr(),
        len: 0,
        value: std::ptr::null(),
        flags: 0,
    }];
    let rights = AuthItems {
        count: 1,
        items: right.as_ptr(),
    };

    let check = |code: i32| match code {
        0 => Ok(()),
        AUTH_CANCELED => Err(Error::Cancelled),
        code => Err(failed(format!(
            "macOS refused administrator rights ({code})"
        ))),
    };
    let mut auth: AuthRef = std::ptr::null();
    check(unsafe { AuthorizationCreate(std::ptr::null(), std::ptr::null(), 0, &mut auth) })?;
    let auth = Authorization(auth);
    check(unsafe {
        AuthorizationCopyRights(
            auth.0,
            &rights,
            &env,
            AUTH_INTERACT_EXTEND_PRE,
            std::ptr::null_mut(),
        )
    })?;

    let path = CString::new(exe.to_string_lossy().as_bytes()).map_err(|_| failed("bad path"))?;
    let c_args: Vec<CString> = args.iter().filter_map(|a| CString::new(*a).ok()).collect();
    let mut argv: Vec<*const c_char> = c_args.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    let mut pipe: *mut libc::FILE = std::ptr::null_mut();
    if unsafe { execute(auth.0, path.as_ptr(), 0, argv.as_ptr(), &mut pipe) } != 0 {
        return elevate_with_script(exe, args, prompt);
    }
    match read_to_end(pipe).trim() {
        "" => Ok(()),
        message => Err(failed(message)),
    }
}

/// The tool closes its output when it is done; anything it said is an error.
fn read_to_end(pipe: *mut libc::FILE) -> String {
    let mut said = String::new();
    if pipe.is_null() {
        return said;
    }
    let mut line = [0 as c_char; 512];
    unsafe {
        while !libc::fgets(line.as_mut_ptr(), line.len() as i32, pipe).is_null() {
            said.push_str(&CStr::from_ptr(line.as_ptr()).to_string_lossy());
        }
        libc::fclose(pipe);
    }
    said
}

fn elevate_with_script(exe: &Path, args: &[&str], prompt: &str) -> Result<()> {
    const SCRIPT: &str = "on run argv\n\
        set cmd to \"\"\n\
        repeat with a in items 2 thru -1 of argv\n\
        set cmd to cmd & quoted form of a & space\n\
        end repeat\n\
        do shell script cmd with prompt (item 1 of argv) with administrator privileges\n\
        end run";
    let exe = exe.to_string_lossy();
    let mut all = vec!["-e", SCRIPT, prompt, &*exe];
    all.extend(args);
    run("/usr/bin/osascript", &all)
        .map(drop)
        .map_err(|e| match e {
            Error::Failed(m) if m.contains("(-128)") => Error::Cancelled,
            e => e,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundle() {
        let exe = Path::new("/Applications/RemoteControl.app/Contents/MacOS/remotecontrol");
        assert_eq!(
            bundle_of(exe),
            Some(Path::new("/Applications/RemoteControl.app"))
        );
        assert_eq!(
            bundle_of(Path::new("/tmp/target/debug/remotecontrol")),
            None
        );
    }

    #[test]
    fn the_agent_is_a_valid_plist_for_the_login_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.plist");
        std::fs::write(&path, agent_plist()).unwrap();
        let read = |key: &str| {
            let path = path.to_str().unwrap();
            run(
                "/usr/bin/plutil",
                &["-extract", key, "raw", "-o", "-", path],
            )
            .unwrap()
            .trim()
            .to_string()
        };
        assert_eq!(read("LimitLoadToSessionType"), "LoginWindow");
        assert_eq!(read("Label"), LABEL);
        assert_eq!(read("ProgramArguments.1"), crate::LOGIN_HOST_ARG);
    }

    #[test]
    fn asks_the_window_server_about_this_session() {
        println!("{:?}", session());
    }
}
