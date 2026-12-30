//! The app's side of the login screen service: hands it the settings and steps back while it hosts.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use parking_lot::Mutex;
use rc_engine as engine;
use rc_service::awake::KeepAwake;
use rc_service::{Handoff, Note, Session, Status};

use crate::backend::{BackendError, BackendResult};
use crate::login_host::VIEWER_FILES;
use crate::types::{Language, LoginScreen, LoginScreenNote, LoginScreenState};

const TICK: Duration = Duration::from_secs(1);

pub struct LoginScreenService {
    notes: Mutex<Vec<Note>>,
    keep_awake: AtomicBool,
    awake: Arc<KeepAwake>,
    /// What the service has; compared before writing again.
    published: Mutex<Option<Handoff>>,
}

/// The service belongs to this user and can take over.
pub fn is_on() -> bool {
    let status = rc_service::status();
    matches!(
        status,
        Status::On {
            foreign: false,
            running: true,
            ..
        }
    )
}

/// Let in by hand, so they could not sign in again at the lock screen; they stay until it is unlocked.
fn is_guest(s: &engine::HostSession) -> bool {
    s.auth_mode != engine::AuthMode::PermanentPassword
}

impl LoginScreenService {
    pub fn new(awake: Arc<KeepAwake>) -> Self {
        Self {
            notes: Mutex::default(),
            keep_awake: AtomicBool::default(),
            awake,
            published: Mutex::default(),
        }
    }

    pub fn state(&self) -> LoginScreen {
        let (state, reason, error) = match rc_service::status() {
            Status::Unsupported(why) => (LoginScreenState::Unsupported, Some(why.into()), None),
            Status::Off => (LoginScreenState::Off, None, None),
            Status::On { foreign: true, .. } => (LoginScreenState::Foreign, None, None),
            Status::On { running: false, .. } => (
                LoginScreenState::On,
                None,
                Some("The service is not running".into()),
            ),
            Status::On { report, .. } => (LoginScreenState::On, None, report.and_then(|r| r.error)),
        };
        let notes = self.notes.lock().clone();
        let notes = notes.iter().map(|n| match n {
            Note::DiskEncryption => LoginScreenNote::DiskEncryption,
            Note::WaylandLogin => LoginScreenNote::WaylandLogin,
        });
        LoginScreen {
            state,
            reason,
            notes: notes.collect(),
            error,
        }
    }

    /// Keeps the service's settings current and decides who hosts, until the app is gone. `changed` runs when the
    /// state shown to the user is a different one.
    pub fn watch(self: &Arc<Self>, host: engine::HostService, changed: impl Fn() + Send + 'static) {
        // Offline until it is clear who hosts: the login screen may be in use right now.
        if is_on() {
            host.pause(|_| false);
        }
        let hosting = host.clone();
        let me: Weak<Self> = Arc::downgrade(self);
        let runtime = tokio::runtime::Handle::current();
        let spawned = std::thread::Builder::new()
            .name("login-screen".into())
            .spawn(move || {
                let _runtime = runtime.enter();
                let mut shown = None;
                if let Some(me) = me.upgrade() {
                    me.tick(&host);
                    *me.notes.lock() = rc_service::notes();
                }
                while let Some(me) = me.upgrade() {
                    if host.is_shut_down() {
                        return;
                    }
                    me.tick(&host);
                    let state = me.state();
                    if shown.as_ref() != Some(&state) {
                        shown = Some(state);
                        changed();
                    }
                    drop(me);
                    std::thread::sleep(TICK);
                }
            });
        if let Err(e) = spawned {
            tracing::error!("login screen watcher: {e}");
            hosting.resume();
        }
    }

    fn tick(&self, host: &engine::HostService) {
        if !is_on() {
            *self.published.lock() = None;
            host.resume();
            return;
        }
        host.code_used(rc_service::last_code_step());
        let ready = self.publish(host);
        match rc_service::session() {
            Session::Background if ready => host.pause(|_| false),
            Session::LoginScreen if ready => host.pause(is_guest),
            _ => host.resume(),
        }
    }

    /// The host at the login screen keeps the computer awake, too.
    pub fn set_keep_awake(&self, on: bool) {
        self.keep_awake.store(on, Ordering::Relaxed);
    }

    /// The user quit the app, so the computer may sleep, at the login screen, too.
    pub fn app_quit(&self, host: &engine::HostService) {
        self.set_keep_awake(false);
        self.publish(host);
    }

    /// Returns whether the service can host with what it has.
    fn publish(&self, host: &engine::HostService) -> bool {
        let handoff = Handoff {
            keep_awake: self.keep_awake.load(Ordering::Relaxed),
            lid_before: self.awake.lid_before(),
            ..handoff(host)
        };
        let ready = handoff.accept && handoff.permanent_password.is_some();
        let mut published = self.published.lock();
        if published.as_ref() == Some(&handoff) {
            return ready;
        }
        match rc_service::publish(&handoff) {
            Ok(()) => {
                *published = Some(handoff);
                ready
            }
            Err(e) => {
                tracing::warn!("settings for the login screen: {e}");
                false
            }
        }
    }

    /// Asks for the administrator and installs the service. Blocks.
    pub fn enable(&self, host: &engine::HostService, language: Language) -> BackendResult<()> {
        if host.config().permanent_password.is_none() {
            return Err(BackendError::new(
                BackendError::PASSWORD_NEEDED,
                "Set a permanent password first",
            ));
        }
        rc_service::install(match language {
            Language::De => {
                "RemoteControl möchte diesen Computer schon vor der Anmeldung erreichbar machen."
            }
            _ => "RemoteControl wants to make this computer reachable before login.",
        })
        .map_err(to_backend)?;
        *self.notes.lock() = rc_service::notes();
        self.publish(host);
        Ok(())
    }

    pub fn disable(&self, language: Language) -> BackendResult<()> {
        rc_service::uninstall(match language {
            Language::De => {
                "RemoteControl möchte den Dienst entfernen, der diesen Computer vor der Anmeldung erreichbar macht."
            }
            _ => {
                "RemoteControl wants to remove the service that makes this computer reachable before login."
            }
        })
        .map_err(to_backend)
    }
}

pub fn to_backend(e: rc_service::Error) -> BackendError {
    match e {
        rc_service::Error::Cancelled => BackendError::new(BackendError::CANCELLED, "Cancelled"),
        rc_service::Error::Unsupported(why) => BackendError::unsupported(why),
        e => BackendError::internal(e.to_string()),
    }
}

fn handoff(host: &engine::HostService) -> Handoff {
    let cfg = host.config();
    let identity = host.identity();
    let dir = identity.data_dir().map(Path::to_path_buf);
    let read = |name: &str| {
        let body = std::fs::read_to_string(dir.as_ref()?.join(name)).ok()?;
        Some((name.to_string(), body))
    };
    Handoff {
        device_id: identity.id(),
        identity_key: B64.encode(identity.key().to_bytes()),
        device_name: cfg.device_name,
        relay_url: Some(cfg.relay_url),
        direct_connections: cfg.direct.enabled,
        permanent_password: cfg.permanent_password,
        second_factor: cfg
            .second_factor
            .as_deref()
            .map(crate::second_factor::encode),
        approved_devices_only: cfg.approved_only,
        accept: cfg.accept_mode != engine::AcceptMode::Off,
        viewer_files: VIEWER_FILES.iter().filter_map(|n| read(n)).collect(),
        app: app_path(),
        ..Default::default()
    }
}

/// What the service copies when the app was updated.
fn app_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    if cfg!(target_os = "macos") {
        return exe.ancestors().nth(3).unwrap_or(&exe).to_path_buf();
    }
    match std::env::var_os("APPIMAGE") {
        Some(image) if cfg!(target_os = "linux") => image.into(),
        _ => exe,
    }
}
