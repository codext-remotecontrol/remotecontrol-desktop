//! The host at the login screen (docs/SERVICE.md): no windows, system rights, view and control only.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use rc_engine as engine;
use rc_media::{Captured, Capturer, DisplayInfo, InputInjector, MediaError, MouseButton};
use rc_service::awake::KeepAwake;
use rc_service::{Handoff, Layout, Stop};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TICK: Duration = Duration::from_millis(200);
/// Settings change while another user's screen is locked or switched; look for that every few seconds.
const TICKS_PER_CHECK: u32 = 15;
const LAST_CODE_STEP: &str = "last_code_step";
/// The app's files the host reads besides its settings.
pub const VIEWER_FILES: [&str; 3] = ["known_viewers.json", "trusted_viewers.json", LAST_CODE_STEP];

pub fn run(stop: Stop) -> ExitCode {
    crate::init_logging();
    if let Ok(handoff) = rc_service::read_handoff()
        && rc_service::update_from(&handoff.app, VERSION)
    {
        return ExitCode::SUCCESS;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build();
    match runtime {
        Ok(rt) => {
            rt.block_on(host(stop));
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!("runtime: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn host(stop: Stop) {
    let mut current: Option<(Handoff, engine::HostService)> = None;
    let mut awake: Option<KeepAwake> = None;
    let mut ticks = 0;
    while !stop.requested() {
        if ticks % TICKS_PER_CHECK == 0 {
            let handoff = rc_service::read_handoff();
            if let Ok(h) = &handoff {
                match &awake {
                    Some(awake) => awake.set(h.keep_awake),
                    None => {
                        let before = h.lid_before.as_deref();
                        awake = Some(KeepAwake::for_service(h.keep_awake, before));
                    }
                }
            }
            // A change to these is no reason to end sessions.
            let handoff = handoff.map(|h| Handoff {
                keep_awake: false,
                lid_before: None,
                ..h
            });
            let wanted = handoff.and_then(usable);
            let unchanged = matches!((&current, &wanted), (Some((a, _)), Ok(b)) if a == b);
            if !unchanged {
                if let Some((_, service)) = current.take() {
                    service.shutdown().await;
                }
                match wanted.and_then(|h| Ok((start(&h)?, h))) {
                    Ok((service, handoff)) => current = Some((handoff, service)),
                    Err(e) => {
                        tracing::warn!("not hosting the login screen: {e}");
                        rc_service::write_report(false, Some(e.to_string()));
                    }
                }
            }
        }
        if let (Some(awake), Some((_, service))) = (&awake, &current) {
            awake.set_in_use(!service.sessions().is_empty());
        }
        ticks += 1;
        tokio::time::sleep(TICK).await;
    }
    if let Some((_, service)) = current {
        service.hand_over().await;
    }
    if let Some(awake) = awake {
        awake.stop(rc_service::owner_follows());
    }
}

fn usable(handoff: Handoff) -> rc_service::Result<Handoff> {
    let why = if !handoff.accept {
        "Incoming sessions are turned off"
    } else if handoff.permanent_password.is_none() {
        "No permanent password is set"
    } else {
        return Ok(handoff);
    };
    Err(rc_service::Error::Failed(why.into()))
}

fn start(handoff: &Handoff) -> rc_service::Result<engine::HostService> {
    let bad = |what: &str| rc_service::Error::Failed(format!("{what} is damaged"));
    let state = Layout::system().state();
    let file = |name: &str| rc_service::write_state(name, contents(handoff, name).as_bytes());
    for name in &VIEWER_FILES[..2] {
        file(name)?;
    }
    // A code works once, whichever of the two hosts saw it.
    let step = |s: &str| s.trim().parse::<u64>().unwrap_or(0);
    let seen = std::fs::read_to_string(state.join(LAST_CODE_STEP)).unwrap_or_default();
    if step(contents(handoff, LAST_CODE_STEP)) > step(&seen) {
        file(LAST_CODE_STEP)?;
    }
    let identity = serde_json::json!({ "id": handoff.device_id, "key": handoff.identity_key });
    rc_service::write_state("identity.json", identity.to_string().as_bytes())?;
    let identity = engine::Identity::load_or_create(&state).map_err(|_| bad("the identity"))?;
    if identity.id() != handoff.device_id {
        return Err(bad("the identity"));
    }
    let second_factor = match &handoff.second_factor {
        Some(s) => Some(crate::second_factor::decode(s).ok_or_else(|| bad("the authenticator"))?),
        None => None,
    };
    let cfg = engine::HostConfig {
        relay_url: handoff
            .relay_url
            .clone()
            .unwrap_or_else(|| rc_proto::DEFAULT_RELAY.to_string()),
        device_name: handoff.device_name.clone(),
        accept_mode: engine::AcceptMode::PasswordOnly,
        one_time_password: false,
        permanent_password: handoff.permanent_password.clone(),
        default_permissions: engine::Permissions {
            control: true,
            clipboard: false,
            files: false,
            audio: false,
        },
        direct: engine::DirectConfig {
            enabled: handoff.direct_connections,
            ..Default::default()
        },
        app_version: VERSION.to_string(),
        // With an encrypted disk, someone has to unlock it before anything can start.
        autostart: !rc_service::notes().contains(&rc_service::Note::DiskEncryption),
        second_factor,
        approved_only: handoff.approved_devices_only,
        login_screen: true,
        ..Default::default()
    };
    Ok(engine::HostService::start(
        identity,
        platform(),
        cfg,
        Arc::new(|event| {
            if let engine::HostEvent::IdChanged { .. } = event {
                tracing::error!("the relay gave this computer's id to another key");
            }
        }),
    ))
    .inspect(|service| {
        tokio::spawn(report(service.clone()));
    })
}

fn contents<'a>(handoff: &'a Handoff, name: &str) -> &'a str {
    let file = handoff.viewer_files.iter().find(|(n, _)| n == name);
    file.map_or("", |(_, body)| body)
}

/// Keeps the status the app shows up to date while the host runs.
async fn report(service: engine::HostService) {
    let mut last = None;
    let mut code_step = service.last_code_step();
    loop {
        let step = service.last_code_step();
        if step != code_step {
            rc_service::write_code_step(step);
            code_step = step;
        }
        let relay = service.relay_status();
        let permission = rc_media::permission(rc_media::PermissionKind::ScreenRecording);
        let online = relay.status == engine::RelayState::Online;
        let error = if permission == rc_media::PermissionState::Denied {
            Some("Screen recording is not allowed".to_string())
        } else {
            relay.error
        };
        let now = Some((online, error.clone()));
        if now != last {
            rc_service::write_report(online, error);
            last = now;
        }
        if relay.status == engine::RelayState::Offline && service.is_shut_down() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn platform() -> engine::Platform {
    let mut p = engine::Platform::system();
    let to_media = |e: rc_service::Error| match e {
        rc_service::Error::Unsupported(why) => MediaError::Unsupported(why),
        e => MediaError::Other(anyhow::anyhow!("{e}")),
    };
    p.restart = Arc::new(move || rc_service::restart_computer().map_err(to_media));
    p.lock_screen = Arc::new(|| Err(MediaError::Unsupported("nobody is logged in")));
    let open = p.open_capturer.clone();
    p.open_capturer = Arc::new(move |opts| Ok(Box::new(LoginPicture(open(opts)?))));
    let open = p.open_injector.clone();
    p.open_injector = Arc::new(move || Ok(Box::new(LoginInput(open()?))));
    p
}

/// The desktop that follows the login screen, maybe not that of the owner, is there before this host has ended.
fn at_login() -> rc_media::Result<()> {
    match rc_service::at_login_screen() {
        true => Ok(()),
        false => Err(MediaError::Other(anyhow::anyhow!("someone is logged in"))),
    }
}

struct LoginPicture(Box<dyn Capturer>);

impl Capturer for LoginPicture {
    fn display(&self) -> u32 {
        self.0.display()
    }

    fn size(&self) -> (u32, u32) {
        self.0.size()
    }

    fn next(&mut self, timeout: Duration) -> rc_media::Result<Captured<'_>> {
        let captured = self.0.next(timeout)?;
        at_login()?;
        Ok(captured)
    }
}

/// Ctrl+Alt+Del goes through the service, everything else straight to the login screen.
struct LoginInput(Box<dyn InputInjector>);

impl InputInjector for LoginInput {
    fn mouse_move(&mut self, display: &DisplayInfo, x: f32, y: f32) -> rc_media::Result<()> {
        at_login()?;
        self.0.mouse_move(display, x, y)
    }

    fn mouse_button(&mut self, button: MouseButton, down: bool) -> rc_media::Result<()> {
        at_login()?;
        self.0.mouse_button(button, down)
    }

    fn wheel(&mut self, dx: f32, dy: f32) -> rc_media::Result<()> {
        at_login()?;
        self.0.wheel(dx, dy)
    }

    fn key(&mut self, code: &str, down: bool) -> rc_media::Result<()> {
        at_login()?;
        self.0.key(code, down)
    }

    fn text(&mut self, text: &str) -> rc_media::Result<()> {
        at_login()?;
        self.0.text(text)
    }

    fn release_all(&mut self) -> rc_media::Result<()> {
        self.0.release_all()
    }

    fn secure_attention(&mut self) -> rc_media::Result<()> {
        rc_service::secure_attention()
            .map_err(|e| MediaError::Other(anyhow::anyhow!("Ctrl+Alt+Del: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_a_password_and_open_doors() {
        let ready = Handoff {
            accept: true,
            permanent_password: Some("secret".into()),
            ..Default::default()
        };
        assert!(usable(ready.clone()).is_ok());
        let closed = Handoff {
            accept: false,
            ..ready.clone()
        };
        assert!(usable(closed).is_err());
        let open = Handoff {
            permanent_password: None,
            ..ready
        };
        assert!(usable(open).is_err());
    }
}
