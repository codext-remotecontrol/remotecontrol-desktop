mod common;

use std::time::Duration;

use common::*;
use rc_engine::*;

fn with_password(o: &mut ViewerOptions) {
    o.password = Some("secret!".into());
    o.presence_every = Duration::from_millis(200);
}

async fn host_features(v: &mut Viewer) -> Vec<String> {
    next_matching(&mut v.events, T, "host features", |e| match e {
        SessionEvent::Host(h) if !h.features.is_empty() => Some(h.features.clone()),
        _ => None,
    })
    .await
}

async fn action_result(v: &mut Viewer, name: &str) -> Option<String> {
    next_matching(&mut v.events, T, &format!("{name} result"), |e| match e {
        SessionEvent::Action { action, error } if action == name => Some(error.clone()),
        _ => None,
    })
    .await
}

async fn session_id(host: &mut Host) -> String {
    next_matching(&mut host.events, T, "session started", |e| match e {
        HostEvent::SessionStarted(s) => Some(s.session_id.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_waits_for_the_computer_and_reconnects() {
    let relay = TestRelay::start().await;
    let identity = Identity::ephemeral();
    let mut host = start_host_as(&relay, identity.clone(), |c, _| c.autostart = true, |_| {}).await;
    let mut v = connect(&relay, &host.id, with_password);
    let features = host_features(&mut v).await;
    for f in ["restart", "lock", "autostart"] {
        assert!(
            features.iter().any(|x| x == f),
            "{f} missing in {features:?}"
        );
    }
    let first = session_id(&mut host).await;

    v.session.command(SessionCommand::Restart);
    assert_eq!(action_result(&mut v, "restart").await, None);
    let power = host.handles.power.clone();
    wait_until(T, move || *power.lock() == [PowerAction::Restart]).await;

    // The computer goes down (the app quits, ending its sessions) and comes back a moment later.
    host.service.shutdown().await;
    wait_status(&mut v, SessionStatus::Restarting).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(v.session.snapshot().status, SessionStatus::Restarting);
    let mut again = start_host_as(&relay, identity, |c, _| c.autostart = true, |_| {}).await;
    wait_status(&mut v, SessionStatus::Connected).await;
    let second = session_id(&mut again).await;
    assert_ne!(first, second);
    next_frame(&mut v).await;
    v.session.disconnect();
    v.session.wait_ended().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_that_never_comes_back_gives_up() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, |o| {
        with_password(o);
        o.restart_wait = Duration::from_secs(2);
    });
    host_features(&mut v).await;
    v.session.command(SessionCommand::Restart);
    assert_eq!(action_result(&mut v, "restart").await, None);
    host.service.shutdown().await;
    wait_status(&mut v, SessionStatus::Restarting).await;
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::Timeout);
    assert!(reason.contains("restart"), "{reason}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_and_lock_need_the_control_permission() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, with_password);
    let features = host_features(&mut v).await;
    assert!(!features.iter().any(|f| f == "autostart"), "{features:?}");
    let sid = session_id(&mut host).await;

    host.service.set_permissions(
        &sid,
        Permissions {
            control: false,
            ..Permissions::default()
        },
    );
    next_matching(&mut v.events, T, "permissions", |e| match e {
        SessionEvent::Permissions { permissions } if !permissions.control => Some(()),
        _ => None,
    })
    .await;
    v.session.command(SessionCommand::Restart);
    assert_eq!(
        action_result(&mut v, "restart").await.as_deref(),
        Some("permission denied")
    );
    v.session.command(SessionCommand::LockScreen);
    assert_eq!(
        action_result(&mut v, "lock").await.as_deref(),
        Some("permission denied")
    );
    assert!(host.handles.power.lock().is_empty());

    host.service.set_permissions(&sid, Permissions::default());
    v.session.command(SessionCommand::LockScreen);
    assert_eq!(action_result(&mut v, "lock").await, None);
    assert_eq!(*host.handles.power.lock(), [PowerAction::Lock]);
    // A lock does not end the session.
    assert_eq!(v.session.snapshot().status, SessionStatus::Connected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn locks_when_the_last_session_ends() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |c, _| c.lock_on_session_end = true).await;
    let mut a = connect(&relay, &host.id, with_password);
    wait_status(&mut a, SessionStatus::Connected).await;
    let mut b = connect(&relay, &host.id, with_password);
    wait_status(&mut b, SessionStatus::Connected).await;

    a.session.disconnect();
    next_matching(&mut host.events, T, "first session ended", |e| {
        matches!(e, HostEvent::SessionEnded { .. }).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        host.handles.power.lock().is_empty(),
        "locked while a session remains"
    );

    b.session.disconnect();
    let power = host.handles.power.clone();
    wait_until(T, move || *power.lock() == [PowerAction::Lock]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_lock_at_the_end_unless_asked() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, with_password);
    wait_status(&mut v, SessionStatus::Connected).await;
    v.session.disconnect();
    next_matching(&mut host.events, T, "session ended", |e| {
        matches!(e, HostEvent::SessionEnded { .. }).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(host.handles.power.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_viewer_can_lock_the_computer_when_it_leaves() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, with_password);
    host_features(&mut v).await;
    v.session
        .command(SessionCommand::LockOnDisconnect { enabled: true });
    v.session.disconnect();
    v.session.wait_ended().await;
    next_matching(&mut host.events, T, "session ended", |e| {
        matches!(e, HostEvent::SessionEnded { .. }).then_some(())
    })
    .await;
    let power = host.handles.power.clone();
    wait_until(T, move || *power.lock() == [PowerAction::Lock]).await;
}
