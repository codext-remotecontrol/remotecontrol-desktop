//! The service: its registration, and the loop that keeps a host in the console session while nobody can use it.

use std::os::windows::io::{IntoRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{
    ERROR_CALL_NOT_IMPLEMENTED, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_SPECIFIC_ERROR, HANDLE,
    NO_ERROR, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use ::windows::Win32::Security::{
    DuplicateTokenEx, SecurityIdentification, SetTokenInformation, TOKEN_ALL_ACCESS, TokenPrimary,
    TokenSessionId,
};
use ::windows::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
use ::windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use ::windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use ::windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use ::windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use ::windows::Win32::System::Services::*;
use ::windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateEventW, CreateProcessAsUserW, EVENT_MODIFY_STATE,
    GetCurrentProcess, GetCurrentProcessId, OpenEventW, OpenProcess, OpenProcessToken,
    PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, ResetEvent, ResumeThread,
    STARTUPINFOW, SYNCHRONIZATION_ACCESS_RIGHTS, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
    TerminateProcess, WaitForMultipleObjects, WaitForSingleObject,
};
use ::windows::core::{BOOL, HSTRING, Owned, PCWSTR, PWSTR, s, w};

use super::{EXE, at_login, own, raw, security, win};
use crate::{LOGIN_HOST_ARG, Layout, Result, SERVICE_ARG, Stop, failed};

const NAME: PCWSTR = w!("RemoteControlService");
const DISPLAY_NAME: PCWSTR = w!("RemoteControl");
const DESCRIPTION: PCWSTR = w!(
    "Keeps this computer reachable with RemoteControl while nobody is signed in or it is locked. Turn it off in the settings of RemoteControl."
);

/// How long the host may take to say goodbye to its viewers.
const GOODBYE: Duration = Duration::from_secs(4);
const POLL: Duration = Duration::from_secs(5);
/// After a session change, and while a host runs: Windows announces that the screen is unlocked two seconds late.
const POLL_CLOSELY: Duration = Duration::from_millis(200);
const SETTLE: Duration = Duration::from_secs(3);
const MAX_LOG: u64 = 1024 * 1024;

/// How the service ends when it wants to be started again.
const FAILED: u32 = 1;
const UPDATED: u32 = 2;

type Handle = Owned<SC_HANDLE>;

// ------------------------------------------------------------------------------------------------ registration

fn manager(access: u32) -> ::windows::core::Result<Handle> {
    unsafe { Ok(Owned::new(OpenSCManagerW(None, None, access)?)) }
}

fn open(access: u32) -> Result<Option<Handle>> {
    let service =
        manager(SC_MANAGER_CONNECT).and_then(|m| unsafe { OpenServiceW(*m, NAME, access) });
    match service {
        Ok(s) => Ok(Some(unsafe { Owned::new(s) })),
        Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
        Err(e) => Err(win("the service")(e)),
    }
}

pub fn registered() -> bool {
    matches!(open(SERVICE_QUERY_STATUS), Ok(Some(_)))
}

/// Also while Windows is about to start it again with the new copy of the app.
pub fn running() -> bool {
    let Ok(Some(service)) = open(SERVICE_QUERY_STATUS) else {
        return false;
    };
    status(&service).is_ok_and(|s| match s.dwCurrentState {
        SERVICE_RUNNING | SERVICE_START_PENDING => true,
        SERVICE_STOPPED => {
            s.dwWin32ExitCode == ERROR_SERVICE_SPECIFIC_ERROR.0
                && s.dwServiceSpecificExitCode == UPDATED
        }
        _ => false,
    })
}

fn status(service: &Handle) -> Result<SERVICE_STATUS> {
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(**service, &mut status).map_err(win("the service"))? };
    Ok(status)
}

/// Installs the service with this copy of the app; it does not start yet.
pub fn register(exe: &Path) -> Result<()> {
    let command = HSTRING::from(format!("\"{}\" {SERVICE_ARG}", exe.display()));
    let service = match open(SERVICE_ALL_ACCESS)? {
        Some(service) => {
            configure(&service, SERVICE_AUTO_START, PCWSTR(command.as_ptr()))?;
            service
        }
        None => unsafe {
            let manager = manager(SC_MANAGER_CREATE_SERVICE).map_err(win("the service"))?;
            // Without an account it runs as LocalSystem.
            CreateServiceW(
                *manager,
                NAME,
                DISPLAY_NAME,
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                &command,
                None,
                None,
                None,
                None,
                None,
            )
            .map(|s| Owned::new(s))
            .map_err(win("the service"))?
        },
    };

    let description = SERVICE_DESCRIPTIONW {
        lpDescription: PWSTR(DESCRIPTION.0.cast_mut()),
    };
    let mut restarts = [1000, 1000, 5000].map(|delay| SC_ACTION {
        Type: SC_ACTION_RESTART,
        Delay: delay,
    });
    let restart = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: 3600,
        cActions: restarts.len() as u32,
        lpsaActions: restarts.as_mut_ptr(),
        ..Default::default()
    };
    // It also ends itself with an error, to be started again with a new copy of the app.
    let always = SERVICE_FAILURE_ACTIONS_FLAG {
        fFailureActionsOnNonCrashFailures: BOOL(1),
    };
    unsafe {
        ChangeServiceConfig2W(
            *service,
            SERVICE_CONFIG_DESCRIPTION,
            Some((&raw const description).cast()),
        )
        .and_then(|()| {
            ChangeServiceConfig2W(
                *service,
                SERVICE_CONFIG_FAILURE_ACTIONS,
                Some((&raw const restart).cast()),
            )
        })
        .and_then(|()| {
            ChangeServiceConfig2W(
                *service,
                SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
                Some((&raw const always).cast()),
            )
        })
        .map_err(win("the service"))
    }
}

fn configure(service: &Handle, start: SERVICE_START_TYPE, command: PCWSTR) -> Result<()> {
    unsafe {
        ChangeServiceConfigW(
            **service,
            SERVICE_WIN32_OWN_PROCESS,
            start,
            SERVICE_ERROR_NORMAL,
            command,
            None,
            None,
            None,
            w!("LocalSystem"),
            w!(""),
            DISPLAY_NAME,
        )
        .map_err(win("the service"))
    }
}

pub fn start() -> Result<()> {
    let service =
        open(SERVICE_START | SERVICE_QUERY_STATUS)?.ok_or_else(|| failed("the service is gone"))?;
    unsafe { StartServiceW(*service, None).map_err(win("starting the service"))? };
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let status = status(&service)?;
        match status.dwCurrentState {
            SERVICE_RUNNING => return Ok(()),
            SERVICE_STOPPED => {
                return Err(failed(format!(
                    "the service ended at once ({})",
                    status.dwWin32ExitCode
                )));
            }
            _ if Instant::now() > end => return Err(failed("the service does not start")),
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Stops the service, if there is one, and everything that still runs from its folder.
pub fn stop(base: &Path) -> Result<()> {
    if let Some(service) = open(SERVICE_CHANGE_CONFIG | SERVICE_STOP | SERVICE_QUERY_STATUS)? {
        // Or its failure actions could start it again in between.
        configure(&service, SERVICE_DISABLED, PCWSTR::null())?;
        let end = Instant::now() + Duration::from_secs(10);
        while status(&service)?.dwCurrentState != SERVICE_STOPPED && Instant::now() < end {
            // Refused while it is starting or already stopping.
            let _ = unsafe {
                ControlService(
                    *service,
                    SERVICE_CONTROL_STOP,
                    &mut SERVICE_STATUS::default(),
                )
            };
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = security::enable_privilege(::windows::Win32::Security::SE_DEBUG_NAME);
    for process in processes_in(base) {
        unsafe {
            if WaitForSingleObject(raw(&process), 2000) == WAIT_TIMEOUT {
                let _ = TerminateProcess(raw(&process), 1);
                WaitForSingleObject(raw(&process), 2000);
            }
        }
    }
    Ok(())
}

pub fn delete() -> Result<()> {
    // DELETE: the standard right, which is not among the service rights.
    match open(0x10000)? {
        Some(service) => unsafe { DeleteService(*service) }.map_err(win("the service")),
        None => Ok(()),
    }
}

fn processes_in(folder: &Path) -> Vec<OwnedHandle> {
    let folder = folder.to_string_lossy().to_lowercase();
    let mut found = Vec::new();
    let Ok(all) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return found;
    };
    let all = own(all);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(raw(&all), &mut entry) };
    while more.is_ok() {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        if entry.th32ProcessID != unsafe { GetCurrentProcessId() }
            && let Ok(process) = unsafe { OpenProcess(access, false, entry.th32ProcessID) }.map(own)
            && image_of(&process).is_some_and(|i| Path::new(&i.to_lowercase()).starts_with(&folder))
        {
            found.push(process);
        }
        more = unsafe { Process32NextW(raw(&all), &mut entry) };
    }
    found
}

fn image_of(process: &OwnedHandle) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            raw(process),
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    Some(String::from_utf16_lossy(&path[..len as usize]))
}

// ------------------------------------------------------------------------------- between the service and its host

/// Their names carry a random part, since any user could take a fixed one first; the host gets it as an argument.
struct Events {
    id: String,
    stop: OwnedHandle,
    secure_attention: OwnedHandle,
}

fn event_name(id: &str, what: &str) -> HSTRING {
    HSTRING::from(format!(r"Global\RemoteControlService-{id}-{what}"))
}

const STOP: &str = "stop";
const SECURE_ATTENTION: &str = "secure-attention";

impl Events {
    fn new() -> Result<Self> {
        let id = format!("{:032x}", rand::random::<u128>());
        let event = |what: &str, manual_reset: bool| {
            let name = event_name(&id, what);
            security::private(|attributes| unsafe {
                CreateEventW(Some(attributes), manual_reset, false, &name)
            })
            .map(own)
            .map_err(win("the service's events"))
        };
        Ok(Self {
            stop: event(STOP, true)?,
            secure_attention: event(SECURE_ATTENTION, false)?,
            id,
        })
    }

    /// Called in the host.
    fn open(what: &str, access: SYNCHRONIZATION_ACCESS_RIGHTS) -> Result<OwnedHandle> {
        let id = std::env::args()
            .nth(2)
            .ok_or_else(|| failed("not started by the service"))?;
        unsafe { OpenEventW(access, false, &event_name(&id, what)) }
            .map(own)
            .map_err(win("the service"))
    }
}

/// A process in another session can't inherit an output, so the host opens its log itself.
fn log_to(path: &Path) -> std::io::Result<()> {
    let full = std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_LOG);
    let mut log = std::fs::OpenOptions::new();
    match full {
        true => log.write(true).truncate(true),
        false => log.append(true).create(true),
    };
    let handle = HANDLE(log.open(path)?.into_raw_handle());
    unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) }.map_err(Into::into)
}

/// Should the service itself end, its job takes the host with it.
pub fn prepare_login_host() -> Stop {
    let _ = log_to(&Layout::system().state().join("host.log"));
    match Events::open(STOP, SYNCHRONIZATION_SYNCHRONIZE) {
        Ok(event) => Stop::new(move || {
            let asked = unsafe { WaitForSingleObject(raw(&event), 0) } != WAIT_TIMEOUT;
            if asked {
                tracing::info!("the service ends the login screen host");
            }
            asked
        }),
        Err(e) => {
            tracing::warn!("{e}");
            Stop::new(|| true)
        }
    }
}

pub fn secure_attention() -> Result<()> {
    let event = Events::open(SECURE_ATTENTION, EVENT_MODIFY_STATE)?;
    unsafe { SetEvent(raw(&event)) }.map_err(win("the service"))
}

fn send_secure_attention() -> ::windows::core::Result<()> {
    unsafe {
        let library = LoadLibraryExW(w!("sas.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let Some(f) = GetProcAddress(library, s!("SendSAS")) else {
            return Err(::windows::core::Error::from_thread());
        };
        let send: unsafe extern "system" fn(BOOL) = std::mem::transmute(f);
        send(BOOL(0));
    }
    Ok(())
}

struct Host {
    session: u32,
    process: OwnedHandle,
    job: OwnedHandle,
    since: Instant,
}

impl Host {
    /// Starts our own copy as SYSTEM in `session`.
    fn start(session: u32, events: &Events) -> ::windows::core::Result<Self> {
        let exe = super::base_dir().join(EXE);
        let command = format!("\"{}\" {LOGIN_HOST_ARG} {}\0", exe.display(), events.id);
        let (exe, mut command) = (
            HSTRING::from(exe.as_os_str()),
            command.encode_utf16().collect::<Vec<_>>(),
        );
        let mut desktop: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };
        let limits = {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            limits
        };
        unsafe {
            ResetEvent(raw(&events.stop))?;
            let job = own(CreateJobObjectW(None, None)?);
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;

            let (mut mine, mut token) = (HANDLE::default(), HANDLE::default());
            OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut mine)?;
            let mine = own(mine);
            DuplicateTokenEx(
                raw(&mine),
                TOKEN_ALL_ACCESS,
                None,
                SecurityIdentification,
                TokenPrimary,
                &mut token,
            )?;
            let token = own(token);
            SetTokenInformation(
                raw(&token),
                TokenSessionId,
                (&raw const session).cast(),
                size_of::<u32>() as u32,
            )?;

            let mut started = PROCESS_INFORMATION::default();
            CreateProcessAsUserW(
                Some(raw(&token)),
                &exe,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                None,
                None,
                &startup,
                &mut started,
            )?;
            let (process, thread) = (own(started.hProcess), own(started.hThread));
            if let Err(e) = AssignProcessToJobObject(raw(&job), raw(&process)) {
                let _ = TerminateProcess(raw(&process), 1);
                return Err(e);
            }
            ResumeThread(raw(&thread));
            Ok(Self {
                session,
                process,
                job,
                since: Instant::now(),
            })
        }
    }

    fn stop(self, events: &Events) {
        unsafe {
            let _ = SetEvent(raw(&events.stop));
            if WaitForSingleObject(raw(&self.process), GOODBYE.as_millis() as u32) != WAIT_OBJECT_0
            {
                tracing::warn!("the login screen host does not end, terminating it");
            }
            let _ = TerminateJobObject(raw(&self.job), 1);
            WaitForSingleObject(raw(&self.process), 1000);
        }
    }
}

// --------------------------------------------------------------------------------------------------- the service

static STATUS: AtomicIsize = AtomicIsize::new(0);
static STOPPING: AtomicBool = AtomicBool::new(false);
static WAKE: OnceLock<OwnedHandle> = OnceLock::new();

pub fn run() -> Result<()> {
    let wake =
        unsafe { CreateEventW(None, false, false, None) }.map_err(win("the service's events"))?;
    let _ = WAKE.set(own(wake));
    let services = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(NAME.0.cast_mut()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe { StartServiceCtrlDispatcherW(services.as_ptr()) }
        .map_err(win("only Windows starts the service"))
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    match unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(on_control), None) } {
        Ok(handle) => STATUS.store(handle.0 as isize, Ordering::SeqCst),
        Err(e) => return tracing::error!("the service: {e}"),
    }
    report(SERVICE_RUNNING, 0);
    let code = watch().unwrap_or_else(|e| {
        tracing::error!("the service: {e}");
        FAILED
    });
    report(SERVICE_STOPPED, code);
}

fn report(state: SERVICE_STATUS_CURRENT_STATE, failure: u32) {
    let running = state == SERVICE_RUNNING;
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if running {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
        } else {
            0
        },
        dwWin32ExitCode: if failure == 0 {
            NO_ERROR.0
        } else {
            ERROR_SERVICE_SPECIFIC_ERROR.0
        },
        dwServiceSpecificExitCode: failure,
        dwCheckPoint: 0,
        dwWaitHint: if state == SERVICE_STOP_PENDING {
            8000
        } else {
            0
        },
    };
    let handle = SERVICE_STATUS_HANDLE(STATUS.load(Ordering::SeqCst) as *mut _);
    if let Err(e) = unsafe { SetServiceStatus(handle, &status) } {
        tracing::warn!("the service: {e}");
    }
}

unsafe extern "system" fn on_control(
    control: u32,
    _: u32,
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report(SERVICE_STOP_PENDING, 0);
            STOPPING.store(true, Ordering::SeqCst);
        }
        SERVICE_CONTROL_SESSIONCHANGE => {}
        SERVICE_CONTROL_INTERROGATE => return NO_ERROR.0,
        _ => return ERROR_CALL_NOT_IMPLEMENTED.0,
    }
    if let Some(wake) = WAKE.get() {
        let _ = unsafe { SetEvent(raw(wake)) };
    }
    NO_ERROR.0
}

/// The session on the console while it shows the sign-in or lock screen.
fn login_session() -> Option<u32> {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    at_login(console)?.then_some(console)
}

/// Runs until the service is stopped (0) or has to be started again.
fn watch() -> Result<u32> {
    let wake = WAKE.get().ok_or_else(|| failed("not started"))?;
    let events = Events::new()?;
    let base = super::base_dir();
    super::remove_old_copies(&base);
    let version = || Layout::system().installed().map(|i| i.version);
    let running = version();

    let mut host: Option<Host> = None;
    let mut crashes = 0;
    let mut not_before = Instant::now();
    let mut settling = Instant::now() + SETTLE;
    loop {
        let stopping = STOPPING.load(Ordering::SeqCst);
        let session = if stopping { None } else { login_session() };
        if let Some(old) = host.take_if(|h| Some(h.session) != session) {
            tracing::info!("ending the login screen host of session {}", old.session);
            old.stop(&events);
            crashes = 0;
        }
        if stopping {
            return Ok(0);
        }
        if host.is_none() && version() != running {
            tracing::info!("the login screen host updated the service, starting again");
            return Ok(UPDATED);
        }

        let now = Instant::now();
        if let (None, Some(session)) = (&host, session)
            && now >= not_before
        {
            match Host::start(session, &events) {
                Ok(new) => {
                    tracing::info!("login screen host started in session {session}");
                    host = Some(new);
                }
                Err(e) => {
                    tracing::warn!("starting the login screen host: {e}");
                    not_before = now + backoff(&mut crashes);
                }
            }
        }

        let mut wait = if host.is_some() || now < settling {
            POLL_CLOSELY
        } else {
            POLL
        };
        if host.is_none() && session.is_some() {
            wait = wait.min(not_before.saturating_duration_since(now));
        }
        let mut handles = vec![raw(wake), raw(&events.secure_attention)];
        handles.extend(host.as_ref().map(|h| raw(&h.process)));
        let event = unsafe { WaitForMultipleObjects(&handles, false, wait.as_millis() as u32 + 1) };
        match event.0.wrapping_sub(WAIT_OBJECT_0.0) {
            0 => settling = Instant::now() + SETTLE,
            1 => match send_secure_attention() {
                Ok(()) => tracing::info!("Ctrl+Alt+Del sent"),
                Err(e) => tracing::warn!("Ctrl+Alt+Del: {e}"),
            },
            2 => {
                if let Some(ended) = host.take() {
                    tracing::warn!("the login screen host ended by itself");
                    if ended.since.elapsed() > Duration::from_secs(60) {
                        crashes = 0;
                    }
                    not_before = Instant::now() + backoff(&mut crashes);
                }
            }
            _ if event == WAIT_TIMEOUT => {}
            _ => std::thread::sleep(POLL_CLOSELY),
        }
    }
}

/// 1, 2, 4, ... at most 60 seconds.
fn backoff(crashes: &mut u32) -> Duration {
    let wait = Duration::from_secs(1 << (*crashes).min(6)).min(Duration::from_secs(60));
    *crashes += 1;
    wait
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crashing_host_starts_less_and_less_often() {
        let mut crashes = 0;
        let waits: Vec<u64> = (0..8).map(|_| backoff(&mut crashes).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
    }

    #[test]
    fn finds_what_runs_from_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        // The temporary folder may be given with a short name.
        let long = dir.path().canonicalize().unwrap();
        let folder = Path::new(long.to_str().unwrap().trim_start_matches(r"\\?\"));
        let exe = folder.join("Ping.exe");
        std::fs::copy(r"C:\Windows\System32\ping.exe", &exe).unwrap();
        assert!(processes_in(folder).is_empty());
        let mut ping = std::process::Command::new(&exe)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert_eq!(processes_in(folder).len(), 1);
        ping.kill().unwrap();
        ping.wait().unwrap();
    }

    #[test]
    fn a_host_nobody_started_ends_at_once() {
        assert!(prepare_login_host().requested());
        assert!(secure_attention().is_err());
    }
}
