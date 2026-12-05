mod common;

use common::*;
use rc_engine::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_time_and_permanent_password() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let otp = host.service.one_time_password().unwrap();

    // one-time password, case-insensitive
    let mut v = connect(&relay, &host.id, |o| o.password = Some(otp.to_uppercase()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let details = next_matching(&mut v.events, T, "host details", |e| match e {
        SessionEvent::Host(h) => Some(h.clone()),
        _ => None,
    })
    .await;
    assert_eq!(details.auth_mode, AuthMode::OneTimePassword);
    assert_eq!(details.name, "Test Host");
    assert_eq!(details.displays.len(), 1);
    assert_eq!(details.fingerprint, host.service.identity().fingerprint());
    let started = next_matching(&mut host.events, T, "session started", |e| match e {
        HostEvent::SessionStarted(s) => Some(s.clone()),
        _ => None,
    })
    .await;
    assert_eq!(started.auth_mode, AuthMode::OneTimePassword);
    assert_eq!(started.viewer_name, "Test Viewer");
    assert_eq!(host.service.sessions().len(), 1);
    v.session.disconnect();
    let (code, _) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByMe);
    next_matching(&mut host.events, T, "session ended", |e| match e {
        HostEvent::SessionEnded { reason, .. } => {
            let _: () = assert_eq!(reason, "closed-by-viewer");
            Some(())
        }
        _ => None,
    })
    .await;
    assert!(host.service.sessions().is_empty());

    // permanent password, exact match
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    wait_status(&mut v, SessionStatus::Connected).await;
    let snap = v.session.snapshot();
    assert_eq!(snap.status, SessionStatus::Connected);
    let frame = next_frame(&mut v).await;
    let h = video::parse_header(&frame).unwrap();
    assert!(h.key, "the first frame is a key frame");
    let info = synthetic_frame_info(&frame[h.payload_offset..]).unwrap();
    assert_eq!((info.width, info.height), (640, 360));
    assert_eq!(
        v.session.snapshot().host.unwrap().auth_mode,
        AuthMode::PermanentPassword
    );

    // host ends the session
    let sid = host.service.sessions()[0].session_id.clone();
    assert!(host.service.disconnect(&sid));
    let (code, _) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost);
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_password_then_lockout() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    for i in 0..5 {
        let mut v = connect(&relay, &host.id, |o| o.password = Some(format!("wrong{i}")));
        let (code, _) = wait_closed(&mut v).await;
        let expect = if i < 4 {
            CloseCode::WrongPassword
        } else {
            CloseCode::LockedOut
        };
        assert_eq!(code, expect, "attempt {i}");
    }
    // locked out: even the right password is refused
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::LockedOut);
    assert!(reason.contains("min"), "{reason}");
    // approval requests are not passwords and still reach the user
    let mut v = connect(&relay, &host.id, |_| {});
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    v.session.disconnect();
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approval_accept_with_matching_sas_and_deny() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;

    let mut v = connect(&relay, &host.id, |_| {});
    let viewer_sas = match wait_status(&mut v, SessionStatus::AwaitingApproval).await {
        SessionEvent::Status { sas, .. } => sas.expect("sas while awaiting approval"),
        _ => unreachable!(),
    };
    assert_eq!(viewer_sas.len(), 6);
    let request_id = next_matching(&mut host.events, T, "incoming request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    let req = host.service.incoming(&request_id).unwrap();
    assert_eq!(req.sas, viewer_sas, "both sides show the same code");
    assert_eq!(req.viewer_name, "Test Viewer");
    assert_eq!(
        v.session.snapshot().sas.as_deref(),
        Some(viewer_sas.as_str())
    );
    let perms = Permissions {
        control: false,
        clipboard: false,
        files: true,
        audio: false,
    };
    assert!(host.service.respond(&request_id, true, Some(perms)));
    assert!(
        !host.service.respond(&request_id, true, None),
        "answered only once"
    );
    wait_status(&mut v, SessionStatus::Connected).await;
    let details = next_matching(&mut v.events, T, "host details", |e| match e {
        SessionEvent::Host(h) => Some(h.clone()),
        _ => None,
    })
    .await;
    assert_eq!(details.auth_mode, AuthMode::Approved);
    assert_eq!(details.permissions, perms);
    let s = &host.service.sessions()[0];
    assert_eq!(
        (s.session_id.as_str(), s.auth_mode, s.permissions),
        (request_id.as_str(), AuthMode::Approved, perms)
    );
    v.session.disconnect();
    wait_closed(&mut v).await;

    // deny
    let mut v = connect(&relay, &host.id, |_| {});
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let request_id = next_matching(&mut host.events, T, "incoming request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert!(host.service.respond(&request_id, false, None));
    let (code, _) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::Denied);

    // the viewer gives up while waiting: the prompt is cancelled
    let mut v = connect(&relay, &host.id, |_| {});
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let request_id = next_matching(&mut host.events, T, "incoming request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    v.session.disconnect();
    let cancelled = next_matching(&mut host.events, T, "incoming cancelled", |e| match e {
        HostEvent::IncomingCancelled { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert_eq!(cancelled, request_id);
    assert!(host.service.incoming(&request_id).is_none());
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn accept_modes() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |c, _| c.accept_mode = AcceptMode::PasswordOnly).await;
    let mut v = connect(&relay, &host.id, |_| {});
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::PasswordRequired);
    // retry with a password in the same session
    v.session.retry_with_password("secret!".into());
    wait_status(&mut v, SessionStatus::Connected).await;
    v.session.disconnect();
    wait_closed(&mut v).await;

    let mut cfg = host.service.config();
    cfg.accept_mode = AcceptMode::Off;
    host.service.set_config(cfg);
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::Denied);

    // one-time password disabled: only the permanent password works
    let mut cfg = host.service.config();
    cfg.accept_mode = AcceptMode::Ask;
    cfg.one_time_password = false;
    host.service.set_config(cfg);
    assert!(host.service.one_time_password().is_none());
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approval_times_out() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |c, _| {
        c.approval_timeout = std::time::Duration::from_millis(500)
    })
    .await;
    let mut v = connect(&relay, &host.id, |_| {});
    wait_status(&mut v, SessionStatus::AwaitingApproval).await;
    let rid = next_matching(&mut host.events, T, "request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    let (code, _) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::Timeout);
    next_matching(&mut host.events, T, "cancelled", |e| match e {
        HostEvent::IncomingCancelled { request_id } if *request_id == rid => Some(()),
        _ => None,
    })
    .await;
    assert!(!host.service.respond(&rid, true, None));
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_time_password_works_once() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, |_, _| {}).await;
    let otp = host.service.one_time_password().unwrap();
    let mut first = connect(&relay, &host.id, |o| o.password = Some(otp.clone()));
    wait_status(&mut first, SessionStatus::Connected).await;
    let new = host.service.one_time_password().unwrap();
    assert_ne!(new, otp, "rotated after use");
    next_matching(&mut host.events, T, "state changed", |e| {
        matches!(e, HostEvent::StateChanged).then_some(())
    })
    .await;
    // the old password no longer works
    let mut again = connect(&relay, &host.id, |o| o.password = Some(otp.clone()));
    assert_eq!(wait_closed(&mut again).await.0, CloseCode::WrongPassword);
    // the running session is not affected
    while first.video.try_recv().is_ok() {}
    next_frame(&mut first).await;
    assert_eq!(first.session.snapshot().status, SessionStatus::Connected);
    // the new one works (once)
    let mut second = connect(&relay, &host.id, |o| o.password = Some(new.clone()));
    wait_status(&mut second, SessionStatus::Connected).await;
    assert_ne!(host.service.one_time_password().unwrap(), new);
    assert_eq!(host.service.sessions().len(), 2);

    // two viewers racing with the same one-time password: exactly one gets in
    let otp = host.service.one_time_password().unwrap();
    let mut a = connect(&relay, &host.id, |o| o.password = Some(otp.clone()));
    let mut b = connect(&relay, &host.id, |o| o.password = Some(otp.clone()));
    let mut outcomes = Vec::new();
    for v in [&mut a, &mut b] {
        outcomes.push(
            next_matching(&mut v.events, T, "outcome", |e| match e {
                SessionEvent::Status {
                    status: SessionStatus::Connected,
                    ..
                } => Some(None),
                SessionEvent::Status {
                    status: SessionStatus::Closed,
                    code,
                    ..
                } => Some(*code),
                _ => None,
            })
            .await,
        );
    }
    outcomes.sort_by_key(|o| o.is_some());
    assert_eq!(outcomes, [None, Some(CloseCode::WrongPassword)]);
    host.service.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn parallel_wrong_passwords_respect_the_limit() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut viewers: Vec<_> = (0..20)
        .map(|i| {
            connect(&relay, &host.id, |o| {
                o.password = Some(format!("guess-{i}"))
            })
        })
        .collect();
    let mut codes = Vec::new();
    for v in viewers.iter_mut() {
        codes.push(wait_closed(v).await.0);
    }
    let wrong = codes
        .iter()
        .filter(|c| **c == CloseCode::WrongPassword)
        .count();
    let locked = codes.iter().filter(|c| **c == CloseCode::LockedOut).count();
    assert_eq!(wrong + locked, 20, "{codes:?}");
    assert!(
        wrong <= 4,
        "at most 5 guesses are evaluated, the 5th locks: {codes:?}"
    );
    // the limit is reached: even the right password is refused now
    let mut v = connect(&relay, &host.id, |o| o.password = Some("secret!".into()));
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::LockedOut);
    host.service.shutdown().await;
}
