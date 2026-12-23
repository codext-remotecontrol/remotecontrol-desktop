//! What CI drives the service with (`scripts/service`): the command lines of the real app with a login screen host
//! that records where it runs, and the calls the app makes.

use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

use rc_service::{Handoff, Layout, Stop};

fn main() -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .try_init();
    if let Some(code) = rc_service::handle_args(env!("CARGO_PKG_VERSION"), login_host) {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ok = |()| "ok".to_string();
    let done = match args[..] {
        ["status"] => Ok(format!("{:?}", rc_service::status())),
        ["notes"] => Ok(format!("{:?}", rc_service::notes())),
        ["session"] => Ok(format!("{:?}", rc_service::session())),
        ["cost"] => {
            let start = Instant::now();
            for _ in 0..1000 {
                let _ = (rc_service::status(), rc_service::session());
            }
            Ok(format!("{:?}", start.elapsed() / 1000))
        }
        ["install"] => rc_service::install("CI").map(ok),
        ["uninstall"] => rc_service::uninstall("CI").map(ok),
        ["publish", device_id] => rc_service::publish(&Handoff {
            device_id: device_id.into(),
            ..Handoff::default()
        })
        .map(ok),
        ["read"] => rc_service::read_handoff().map(|h| h.device_id),
        ["restart"] => rc_service::restart_computer().map(ok),
        _ => {
            eprintln!(
                "status | notes | session | cost | install | uninstall | publish ID | read | restart"
            );
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("{e:?}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the program named in `state/exec`, if there is one, until the service asks to stop.
fn login_host(stop: Stop) -> ExitCode {
    let state = Layout::system().state();
    let probe = state.join("probe.txt");
    let mut seen = format!("pid={}\n", std::process::id());
    #[cfg(unix)]
    // SAFETY: geteuid has no preconditions.
    seen.push_str(&format!("uid={}\n", unsafe { libc::geteuid() }));
    for key in ["DISPLAY", "XAUTHORITY", "XDG_SESSION_TYPE", "HOME"] {
        seen.push_str(&format!(
            "{key}={}\n",
            std::env::var(key).unwrap_or_default()
        ));
    }
    let program = std::fs::read_to_string(state.join("exec")).unwrap_or_default();
    let child = match program.trim() {
        "" => Ok(None),
        path => Command::new(path).spawn().map(Some),
    };
    rc_service::write_report(child.is_ok(), child.as_ref().err().map(|e| e.to_string()));
    let _ = std::fs::write(&probe, &seen);
    while !stop.requested() {
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Ok(Some(child)) = child {
        end(child);
    }
    rc_service::write_report(false, None);
    let _ = std::fs::write(&probe, seen + "stopped\n");
    ExitCode::SUCCESS
}

fn end(mut child: Child) {
    #[cfg(unix)]
    // SAFETY: the child has not been waited for, so the pid is still its own.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }
    for _ in 0..20 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
}
