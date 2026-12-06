mod common;

use common::*;
use rc_engine::*;

fn approved_only(c: &mut HostConfig, _: &mut SyntheticOptions) {
    c.approved_only = true;
}

fn permanent(identity: &Identity) -> impl FnOnce(&mut ViewerOptions) + '_ {
    |o| {
        o.password = Some("secret!".into());
        o.identity = Some(identity.clone());
        o.reconnect = false;
    }
}

async fn next_request(host: &mut Host) -> String {
    next_matching(&mut host.events, T, "approval request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await
}

async fn started(host: &mut Host) -> HostSession {
    next_matching(&mut host.events, T, "session started", |e| match e {
        HostEvent::SessionStarted(s) => Some(s.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_permanent_password_from_a_new_device_asks_first() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, approved_only).await;
    let laptop = Identity::ephemeral();

    let mut v = connect(&relay, &host.id, permanent(&laptop));
    let request = next_request(&mut host).await;
    let incoming = host.service.incoming(&request).unwrap();
    assert!(!incoming.known_device);
    let sas = match wait_status(&mut v, SessionStatus::AwaitingApproval).await {
        SessionEvent::Status { sas, .. } => sas,
        _ => unreachable!(),
    };
    assert_eq!(sas.as_deref(), Some(incoming.sas.as_str()));
    let view_only = Permissions {
        control: false,
        ..Permissions::default()
    };
    assert!(host.service.respond(&request, true, Some(view_only)));
    wait_status(&mut v, SessionStatus::Connected).await;
    let s = started(&mut host).await;
    assert_eq!(s.auth_mode, AuthMode::PermanentPassword);
    assert_eq!(s.permissions, view_only);
    let approved = host.service.approved_devices();
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].fingerprint, laptop.fingerprint());
    assert_eq!(approved[0].name, "Test Viewer");
    v.session.disconnect();
    v.session.wait_ended().await;

    // Approved now: the password alone is enough.
    let mut v = connect(&relay, &host.id, permanent(&laptop));
    wait_status(&mut v, SessionStatus::Connected).await;
    assert!(started(&mut host).await.known_device);
    v.session.disconnect();
    v.session.wait_ended().await;

    // Forgotten: asked again, and a decline ends it.
    assert!(host.service.forget_approved_device(&laptop.fingerprint()));
    assert!(host.service.approved_devices().is_empty());
    let mut v = connect(&relay, &host.id, permanent(&laptop));
    let request = next_request(&mut host).await;
    assert!(host.service.respond(&request, false, None));
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::Denied);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_rule_the_password_is_enough() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let device = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, permanent(&device));
    wait_status(&mut v, SessionStatus::Connected).await;
    assert!(!started(&mut host).await.known_device);
    assert!(host.service.approved_devices().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_time_password_is_not_affected() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, approved_only).await;
    let otp = host.service.one_time_password().unwrap();
    let mut v = connect(&relay, &host.id, |o| o.password = Some(otp));
    wait_status(&mut v, SessionStatus::Connected).await;
}
