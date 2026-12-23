//! Stands in for the app in the end-to-end tests of the service (scripts/service). Its login screen host writes what
//! it sees to `state/probe.txt`, and does what files called `do-...` in that folder ask for.

use std::fs::OpenOptions;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use rc_service::{Handoff, Layout, Stop};

const VERSION: &str = match option_env!("PROBE_VERSION") {
    Some(v) => v,
    None => "2.1.0",
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map_or("", String::as_str);
    if [rc_service::LOGIN_HOST_ARG, rc_service::SERVICE_ARG].contains(&command) {
        let log = Layout::system().state().join("log.txt");
        if let Ok(file) = OpenOptions::new().create(true).append(true).open(log) {
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(Mutex::new(file))
                .init();
        }
    }
    if command == rc_service::SERVICE_ARG && is_broken() {
        return ExitCode::FAILURE;
    }
    if let Some(code) = rc_service::handle_args(VERSION, login_host) {
        return code;
    }
    let result = match command {
        "install" => rc_service::install("Test"),
        "uninstall" => rc_service::uninstall("Test"),
        "publish" => rc_service::publish(&Handoff {
            device_id: "123456789".into(),
            permanent_password: Some("correct horse".into()),
            accept: true,
            app: args.get(1).map(Into::into).unwrap_or_default(),
            ..Default::default()
        }),
        "status" => {
            println!("{:?}", rc_service::status());
            Ok(())
        }
        "session" => {
            println!("{:?}", rc_service::session());
            Ok(())
        }
        _ => {
            eprintln!(
                "usage: service_probe install | uninstall | publish <app> | status | session"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("{e:?}");
            ExitCode::FAILURE
        }
    }
}

/// A copy that ends with this word installs like any other, but doesn't work as a service.
fn is_broken() -> bool {
    let me = std::env::current_exe().and_then(std::fs::read);
    me.is_ok_and(|me| me.ends_with(b"BROKEN"))
}

fn login_host(stop: Stop) -> ExitCode {
    let state = Layout::system().state();
    let handoff = rc_service::read_handoff();
    if let Ok(h) = &handoff
        && rc_service::update_from(&h.app, VERSION)
    {
        return ExitCode::SUCCESS;
    }
    let device = handoff.map_or_else(|e| e.to_string(), |h| h.device_id);
    let mut secure_attention = String::new();
    while !stop.requested() {
        rc_service::write_report(true, None);
        if std::fs::remove_file(state.join("do-secure-attention")).is_ok() {
            secure_attention = format!("{:?}", rc_service::secure_attention());
        }
        if std::fs::remove_file(state.join("do-screenshot")).is_ok()
            && let Err(e) = screen::shot(&state.join("screenshot.bmp"))
        {
            tracing::warn!("screenshot: {e}");
        }
        let report = serde_json::json!({
            "pid": std::process::id(),
            "version": VERSION,
            "device": device,
            "session": screen::session(),
            "user": screen::user(),
            "desktop": screen::desktop(),
            "secureAttention": secure_attention,
        });
        let new = state.join("probe.new");
        let _ = std::fs::write(&new, report.to_string())
            .and_then(|()| std::fs::rename(&new, state.join("probe.txt")));
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::write(state.join("goodbye.txt"), std::process::id().to_string());
    ExitCode::SUCCESS
}

#[cfg(not(windows))]
mod screen {
    use super::Path;

    pub fn session() -> String {
        std::env::var("DISPLAY").unwrap_or_default()
    }

    pub fn user() -> String {
        std::env::var("USER").unwrap_or_default()
    }

    pub fn desktop() -> String {
        String::new()
    }

    pub fn shot(_: &Path) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

#[cfg(windows)]
mod screen {
    use super::Path;
    use windows::Win32::Foundation::{GENERIC_ALL, HANDLE};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::Win32::System::WindowsProgramming::GetUserNameW;
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    use windows::core::{PWSTR, Result};

    pub fn session() -> u32 {
        let mut id = u32::MAX;
        let _ = unsafe { ProcessIdToSessionId(std::process::id(), &mut id) };
        id
    }

    pub fn user() -> String {
        let mut name = [0u16; 257];
        let mut len = name.len() as u32;
        match unsafe { GetUserNameW(Some(PWSTR(name.as_mut_ptr())), &mut len) } {
            Ok(()) => String::from_utf16_lossy(&name[..len as usize - 1]),
            Err(e) => e.to_string(),
        }
    }

    fn input_desktop() -> Result<HDESK> {
        unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(GENERIC_ALL.0),
            )
        }
    }

    pub fn desktop() -> String {
        let mut name = [0u16; 64];
        let read = input_desktop().and_then(|d| unsafe {
            let read = GetUserObjectInformationW(
                HANDLE(d.0),
                UOI_NAME,
                Some(name.as_mut_ptr().cast()),
                size_of_val(&name) as u32,
                None,
            );
            let _ = CloseDesktop(d);
            read
        });
        match read {
            Ok(()) => String::from_utf16_lossy(&name)
                .trim_end_matches('\0')
                .to_string(),
            Err(e) => e.to_string(),
        }
    }

    pub fn shot(path: &Path) -> Result<()> {
        unsafe {
            SetThreadDesktop(input_desktop()?)?;
            let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let size = width as usize * height as usize * 4;
            let header = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let info = BITMAPINFO {
                bmiHeader: header,
                ..Default::default()
            };
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let before = SelectObject(memory, bitmap.into());
            let copied = BitBlt(
                memory,
                0,
                0,
                width,
                height,
                Some(screen),
                0,
                0,
                SRCCOPY | CAPTUREBLT,
            );
            let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), size).to_vec();
            SelectObject(memory, before);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            copied?;

            let mut file = b"BM".to_vec();
            for n in [54 + size as u32, 0, 54] {
                file.extend(n.to_le_bytes());
            }
            file.extend(std::slice::from_raw_parts(
                (&raw const header).cast::<u8>(),
                size_of_val(&header),
            ));
            file.extend(pixels);
            Ok(std::fs::write(path, file)?)
        }
    }
}
