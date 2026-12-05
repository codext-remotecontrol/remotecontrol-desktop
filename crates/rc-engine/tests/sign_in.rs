mod common;

use common::raw::{RawHost, Ws};
use common::*;
use rc_engine::*;
use rc_proto::cipher::Role;
use rc_proto::handshake::{HostAuthOutcome, Os as POs, PeerInfo};
use rc_proto::msg::{Msg, Permissions as PPermissions};
use rc_proto::{AuthMode as PAuthMode, HostHandshake, PasswordSlot};

async fn next_request(host: &mut Host) -> String {
    next_matching(&mut host.events, T, "incoming request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await
}

fn as_device(identity: &Identity) -> impl FnOnce(&mut ViewerOptions) + '_ {
    move |o| {
        o.identity = Some(identity.clone());
        o.reconnect = false;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approval_requests_are_limited() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let a = Identity::ephemeral();
    let mut v1 = connect(&relay, &host.id, as_device(&a));
    wait_status(&mut v1, SessionStatus::AwaitingApproval).await;
    let first = next_request(&mut host).await;

    // one open request per viewer key
    let mut again = connect(&relay, &host.id, as_device(&a));
    let (code, reason) = wait_closed(&mut again).await;
    assert_eq!(
        (code, reason.as_str()),
        (CloseCode::Network, "the computer is busy")
    );

    // three open requests in total
    let others: Vec<Identity> = (0..3).map(|_| Identity::ephemeral()).collect();
    let mut waiting = Vec::new();
    for o in &others[..2] {
        let mut v = connect(&relay, &host.id, as_device(o));
        wait_status(&mut v, SessionStatus::AwaitingApproval).await;
        next_request(&mut host).await;
        waiting.push(v);
    }
    let mut fourth = connect(&relay, &host.id, as_device(&others[2]));
    assert_eq!(wait_closed(&mut fourth).await.0, CloseCode::Network);
    assert_eq!(host.service.state().pending.len(), 3);

    // declined: the same key may not ask again for a while, others may
    assert!(host.service.respond(&first, false, None));
    assert_eq!(wait_closed(&mut v1).await.0, CloseCode::Denied);
    let mut retry = connect(&relay, &host.id, as_device(&a));
    assert_eq!(wait_closed(&mut retry).await.0, CloseCode::Denied);
    let mut fresh = connect(&relay, &host.id, as_device(&others[2]));
    wait_status(&mut fresh, SessionStatus::AwaitingApproval).await;
    assert_eq!(host.service.state().pending.len(), 3);
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_host_sees_who_the_viewer_is() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let me = Identity::ephemeral();

    let mut v = connect(&relay, &host.id, |o| {
        as_device(&me)(o);
        o.own_device_id = Some(me.id());
        o.name = "Eve\u{202E}gnp.exe\u{7}".into();
    });
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_request(&mut host).await;
    let req = host.service.incoming(&rid).unwrap();
    assert_eq!(
        req.viewer_name, "Evegnp.exe",
        "no control or bidi characters"
    );
    assert_eq!(req.viewer_fingerprint, me.fingerprint());
    assert_eq!(req.viewer_device_id.as_deref(), Some(me.id().as_str()));
    assert!(!req.known_device, "never approved before");
    assert!(host.service.respond(&rid, true, None));
    wait_status(&mut v, SessionStatus::Connected).await;
    let s = &host.service.sessions()[0];
    assert_eq!(
        (s.viewer_fingerprint.as_str(), s.known_device),
        (me.fingerprint().as_str(), false)
    );
    v.session.disconnect();
    wait_closed(&mut v).await;

    // the same device again: known now
    let mut v = connect(&relay, &host.id, |o| {
        as_device(&me)(o);
        o.own_device_id = Some(me.id());
    });
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_request(&mut host).await;
    assert!(host.service.incoming(&rid).unwrap().known_device);
    assert!(host.service.respond(&rid, false, None));
    wait_closed(&mut v).await;

    // another key claiming the same device id is not
    let impostor = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, |o| {
        as_device(&impostor)(o);
        o.own_device_id = Some(me.id());
    });
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_request(&mut host).await;
    let req = host.service.incoming(&rid).unwrap();
    assert!(!req.known_device);
    assert_eq!(req.viewer_fingerprint, impostor.fingerprint());
    host.service.shutdown().await;
}

/// The raw host answers the handshake; `password` is its permanent password. Returns the session socket and the
/// keys the handshake produced.
async fn raw_sign_in(host: &mut RawHost, password: Option<&str>) -> (Ws, HostAuthOutcome) {
    let mut ws = host.accept().await;
    let hello = RawHost::recv(&mut ws).await;
    let info = PeerInfo {
        name: "raw host".into(),
        os: POs::Linux,
        app_version: "2.0.0".into(),
        device_id: Some(host.id.clone()),
    };
    let (pending, sh) = HostHandshake::respond(&host.key, info, &hello, [None, password]).unwrap();
    RawHost::send(&mut ws, sh).await;
    let auth = RawHost::recv(&mut ws).await;
    (ws, pending.on_client_auth(&auth).unwrap().outcome)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_viewer_refuses_a_host_that_breaks_the_rules() {
    let relay = TestRelay::start().await;
    let mut host = RawHost::register(&relay.url).await;
    let known = KnownHosts::in_memory();

    // signed in with the password, but claims the session was approved
    let mut v = connect(&relay, &host.id, |o| {
        o.password = Some("pw".into());
        o.known_hosts = known.clone();
        o.reconnect = false;
    });
    let (mut ws, outcome) = raw_sign_in(&mut host, Some("pw")).await;
    let HostAuthOutcome::Password {
        slot: PasswordSlot::Permanent,
        keys,
    } = outcome
    else {
        panic!("expected a password session, got {outcome:?}")
    };
    let (mut sealer, _) = keys.split(Role::Host);
    let ok = Msg::AuthOk {
        mode: PAuthMode::Approved,
        permissions: PPermissions::default(),
    };
    RawHost::send_sealed(&mut ws, &mut sealer, ok).await;
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost, "{reason}");
    assert!(known.get(&host.id).is_none(), "nothing pinned");

    // an approval without showing the code first
    let mut v = connect(&relay, &host.id, |o| {
        o.known_hosts = known.clone();
        o.reconnect = false;
    });
    let (mut ws, outcome) = raw_sign_in(&mut host, None).await;
    let HostAuthOutcome::NeedsApproval { keys } = outcome else {
        panic!("expected an approval request, got {outcome:?}")
    };
    let (mut sealer, _) = keys.split(Role::Host);
    let ok = Msg::AuthOk {
        mode: PAuthMode::Approved,
        permissions: PPermissions::default(),
    };
    RawHost::send_sealed(&mut ws, &mut sealer, ok).await;
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost, "{reason}");
    assert!(known.get(&host.id).is_none(), "nothing pinned");

    // played by the rules: code shown, then approved; now the key is pinned
    let mut v = connect(&relay, &host.id, |o| {
        o.known_hosts = known.clone();
        o.reconnect = false;
    });
    let (mut ws, outcome) = raw_sign_in(&mut host, None).await;
    let HostAuthOutcome::NeedsApproval { keys } = outcome else {
        panic!("expected an approval request, got {outcome:?}")
    };
    let (mut sealer, _) = keys.split(Role::Host);
    RawHost::send_sealed(&mut ws, &mut sealer, Msg::AwaitingApproval).await;
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let ok = Msg::AuthOk {
        mode: PAuthMode::Approved,
        permissions: PPermissions::default(),
    };
    RawHost::send_sealed(&mut ws, &mut sealer, ok).await;
    wait_status(&mut v, SessionStatus::Connected).await;
    assert_eq!(known.get(&host.id), Some(host.key.public()));
}
