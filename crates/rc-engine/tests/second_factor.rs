mod common;

use std::time::Duration;

use common::raw::RawViewer;
use common::*;
use rc_engine::*;
use rc_proto::msg::Msg;

const SECRET: &[u8] = b"an example secret!!!";

fn with_code(c: &mut HostConfig, _: &mut SyntheticOptions) {
    c.second_factor = Some(SECRET.to_vec());
}

fn code_now() -> String {
    totp::code(SECRET, totp::unix_now())
}

fn permanent(identity: &Identity) -> impl FnOnce(&mut ViewerOptions) + '_ {
    |o| {
        o.password = Some("secret!".into());
        o.identity = Some(identity.clone());
        o.reconnect = false;
    }
}

async fn wait_code_prompt(v: &mut Viewer) -> Option<String> {
    match wait_status(v, SessionStatus::AwaitingCode).await {
        SessionEvent::Status { reason, .. } => reason,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_permanent_password_also_needs_the_code() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, with_code).await;
    assert!(host.service.state().second_factor);
    let me = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, permanent(&me));
    assert_eq!(wait_code_prompt(&mut v).await, None);

    v.session.command(SessionCommand::SecondFactor {
        code: "000000".into(),
        trust: false,
    });
    let wrong = if code_now() == "000000" {
        None
    } else {
        Some("wrong-code".to_string())
    };
    assert_eq!(wait_code_prompt(&mut v).await, wrong);
    assert!(
        host.service.sessions().is_empty(),
        "no session before the right code"
    );

    v.session.command(SessionCommand::SecondFactor {
        code: code_now(),
        trust: false,
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    next_frame(&mut v).await;
    let started = next_matching(&mut host.events, T, "session started", |e| match e {
        HostEvent::SessionStarted(s) => Some(s.auth_mode),
        _ => None,
    })
    .await;
    assert_eq!(started, AuthMode::PermanentPassword);
    assert_eq!(host.service.state().trusted_devices, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_time_password_and_approval_need_no_code() {
    let relay = TestRelay::start().await;
    let mut host = start_host(&relay, with_code).await;
    let otp = host.service.one_time_password().unwrap();
    let mut v = connect(&relay, &host.id, |o| o.password = Some(otp));
    wait_status(&mut v, SessionStatus::Connected).await;

    let mut v2 = connect(&relay, &host.id, |_| {});
    let request = next_matching(&mut host.events, T, "request", |e| match e {
        HostEvent::IncomingRequest { request_id } => Some(request_id.clone()),
        _ => None,
    })
    .await;
    assert!(host.service.respond(&request, true, None));
    wait_status(&mut v2, SessionStatus::Connected).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_trusted_device_skips_the_code_until_forgotten() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, with_code).await;
    let me = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, permanent(&me));
    wait_code_prompt(&mut v).await;
    v.session.command(SessionCommand::SecondFactor {
        code: code_now(),
        trust: true,
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    assert_eq!(host.service.state().trusted_devices, 1);
    v.session.disconnect();
    v.session.wait_ended().await;

    // The same device again: no code.
    let mut v = connect(&relay, &host.id, permanent(&me));
    wait_status(&mut v, SessionStatus::Connected).await;
    v.session.disconnect();
    v.session.wait_ended().await;

    // Another device with the same password is asked.
    let other = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, permanent(&other));
    wait_code_prompt(&mut v).await;
    v.session.disconnect();
    v.session.wait_ended().await;

    host.service.forget_trusted_devices();
    assert_eq!(host.service.state().trusted_devices, 0);
    let mut v = connect(&relay, &host.id, permanent(&me));
    wait_code_prompt(&mut v).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_works_once() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, with_code).await;
    let code = code_now();
    let (a, b) = (Identity::ephemeral(), Identity::ephemeral());
    let mut va = connect(&relay, &host.id, permanent(&a));
    wait_code_prompt(&mut va).await;
    va.session.command(SessionCommand::SecondFactor {
        code: code.clone(),
        trust: false,
    });
    wait_status(&mut va, SessionStatus::Connected).await;

    let mut vb = connect(&relay, &host.id, permanent(&b));
    wait_code_prompt(&mut vb).await;
    vb.session
        .command(SessionCommand::SecondFactor { code, trust: false });
    assert_eq!(
        wait_code_prompt(&mut vb).await.as_deref(),
        Some("wrong-code")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_used_code_stays_used_after_a_restart() {
    let relay = TestRelay::start().await;
    let dir = tempfile::tempdir().unwrap();
    let identity = Identity::load_or_create(dir.path()).unwrap();
    let host = start_host_as(&relay, identity.clone(), with_code, |_| {}).await;
    let code = code_now();
    let me = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, permanent(&me));
    wait_code_prompt(&mut v).await;
    v.session.command(SessionCommand::SecondFactor {
        code: code.clone(),
        trust: false,
    });
    wait_status(&mut v, SessionStatus::Connected).await;
    v.session.disconnect();
    v.session.wait_ended().await;
    host.service.shutdown().await;

    let again = start_host_as(&relay, identity, with_code, |_| {}).await;
    let mut v = connect(&relay, &again.id, permanent(&me));
    wait_code_prompt(&mut v).await;
    v.session
        .command(SessionCommand::SecondFactor { code, trust: false });
    assert_eq!(
        wait_code_prompt(&mut v).await.as_deref(),
        Some("wrong-code")
    );
    assert!(again.service.sessions().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_codes_count_like_wrong_passwords() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, with_code).await;
    let me = Identity::ephemeral();
    let mut v = connect(&relay, &host.id, permanent(&me));
    wait_code_prompt(&mut v).await;
    let right = code_now();
    let wrong = if right == "111111" {
        "222222"
    } else {
        "111111"
    };
    for _ in 0..4 {
        v.session.command(SessionCommand::SecondFactor {
            code: wrong.into(),
            trust: false,
        });
        assert_eq!(
            wait_code_prompt(&mut v).await.as_deref(),
            Some("wrong-code")
        );
    }
    v.session.command(SessionCommand::SecondFactor {
        code: wrong.into(),
        trust: false,
    });
    let (code, reason) = wait_closed(&mut v).await;
    assert_eq!(code, CloseCode::ClosedByHost);
    assert!(reason.contains("Too many"), "{reason}");
    assert!(host.service.sessions().is_empty());

    // The limit holds for passwords too now.
    let mut v = connect(&relay, &host.id, permanent(&me));
    assert_eq!(wait_closed(&mut v).await.0, CloseCode::LockedOut);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_that_cannot_enter_a_code_is_told_why() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, with_code).await;
    // Like a 2.0 viewer: it never says it can enter a code.
    let (mut raw, first) = RawViewer::connect(&relay.url, &host.id, "secret!").await;
    assert_eq!(first, Msg::SecondFactorRequired { wrong: false });
    let bye = loop {
        match raw.recv(Duration::from_secs(10)).await {
            Some(Msg::Bye { reason }) => break reason,
            Some(_) => {}
            None => panic!("no bye"),
        }
    };
    assert!(
        bye.starts_with("error: ") && bye.contains("authenticator"),
        "{bye}"
    );
    assert!(host.service.sessions().is_empty());
}
