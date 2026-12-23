//! The app and the login screen host take turns under one identity; the viewer follows.

mod common;

use std::time::{Duration, Instant};

use common::*;
use rc_engine::*;

fn with_password(o: &mut ViewerOptions) {
    o.password = Some("secret!".into());
    o.presence_every = Duration::from_millis(100);
}

fn login_screen(c: &mut HostConfig, _: &mut SyntheticOptions) {
    c.login_screen = true;
    c.accept_mode = AcceptMode::PasswordOnly;
    c.one_time_password = false;
    c.default_permissions = Permissions {
        control: true,
        clipboard: false,
        files: false,
        audio: false,
    };
}

async fn details(v: &mut Viewer) -> HostDetails {
    next_matching(&mut v.events, T, "host details", |e| match e {
        SessionEvent::Host(h) if !h.features.is_empty() => Some(h.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_viewer_follows_a_logout_and_a_login() {
    let relay = TestRelay::start().await;
    let me = Identity::ephemeral();
    let app = start_host_as(&relay, me.clone(), |_, _| {}, |_| {}).await;
    let mut v = connect(&relay, &app.id, with_password);
    assert!(details(&mut v).await.features.iter().any(|f| f == "lock"));

    v.session.command(SessionCommand::Quality {
        quality: Quality::Balanced,
        max_fps: 15,
    });
    let h = app.handles.clone();
    wait_until(T, move || {
        h.capturers_opened
            .lock()
            .last()
            .is_some_and(|o| o.fps == 15)
    })
    .await;

    // Switched to the login screen: the app steps back, the other host comes up.
    app.service.set_paused(true);
    wait_status(&mut v, SessionStatus::Switching).await;
    let s = app.service.clone();
    wait_until(T, move || s.relay_status().status == RelayState::Offline).await;
    let login = start_host_as(&relay, me, login_screen, |_| {}).await;
    wait_status(&mut v, SessionStatus::Connected).await;
    let host = details(&mut v).await;
    assert!(host.features.iter().any(|f| f == "login-screen"));
    assert!(!host.features.iter().any(|f| f == "lock"));
    assert!(app.service.sessions().is_empty());
    let shared = login.service.sessions()[0].permissions;
    assert!(shared.control && !shared.files && !shared.clipboard && !shared.audio);
    next_frame(&mut v).await;
    let h = login.handles.clone();
    wait_until(T, move || {
        h.capturers_opened
            .lock()
            .last()
            .is_some_and(|o| o.fps == 15)
    })
    .await;

    // Logged in again.
    login.service.hand_over().await;
    wait_status(&mut v, SessionStatus::Switching).await;
    app.service.set_paused(false);
    wait_status(&mut v, SessionStatus::Connected).await;
    assert_eq!(app.service.sessions().len(), 1);
    v.session.disconnect();
    v.session.wait_ended().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_host_stays_offline_until_it_resumes() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    host.service.set_paused(true);
    host.service.set_paused(true);
    let s = host.service.clone();
    wait_until(T, move || s.relay_status().status == RelayState::Offline).await;
    host.service.reconnect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(host.service.relay_status().status, RelayState::Offline);
    let mut v = connect(&relay, &host.id, with_password);
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::Offline);

    let resumed = Instant::now();
    host.service.set_paused(false);
    let s = host.service.clone();
    wait_until(T, move || s.relay_status().status == RelayState::Online).await;
    assert!(resumed.elapsed() < Duration::from_secs(2));

    host.service.set_paused(true);
    tokio::time::timeout(Duration::from_secs(5), host.service.shutdown())
        .await
        .expect("a paused host shuts down");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replaced_host_does_not_take_the_id_back() {
    let relay = TestRelay::start().await;
    let me = Identity::ephemeral();
    let app = start_host_as(&relay, me.clone(), |_, _| {}, |_| {}).await;
    let login = start_host_as(&relay, me, login_screen, |_| {}).await;
    let s = app.service.clone();
    wait_until(T, move || s.relay_status().status == RelayState::Error).await;
    for _ in 0..5 {
        app.service.set_paused(false);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(app.service.relay_status().status, RelayState::Error);
    assert_eq!(login.service.relay_status().status, RelayState::Online);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_that_does_not_come_back_gives_up() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| {
        with_password(o);
        o.handover_wait = Duration::from_secs(1);
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    host.service.hand_over().await;
    wait_status(&mut v, SessionStatus::Switching).await;
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::Timeout);
    assert!(!reason.contains("restart"), "{reason}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_login_screen_refuses_what_nobody_can_approve() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |c, s| {
        login_screen(c, s);
        c.approved_only = true;
    })
    .await;
    let mut v = connect(&relay, &host.id, |_| {});
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::PasswordRequired);
    let mut v = connect(&relay, &host.id, with_password);
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost);
    assert!(reason.contains("approve"), "{reason}");
    assert!(host.service.pending_requests().is_empty());
}
