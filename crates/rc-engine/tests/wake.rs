mod common;

use common::*;
use rc_engine::*;

fn with_password(o: &mut ViewerOptions) {
    o.password = Some("secret!".into());
}

async fn wake_info(v: &mut Viewer) -> Vec<String> {
    next_matching(&mut v.events, T, "wake info", |e| match e {
        SessionEvent::WakeInfo { macs } => Some(macs.clone()),
        _ => None,
    })
    .await
}

async fn host_features(v: &mut Viewer) -> Vec<String> {
    next_matching(&mut v.events, T, "host features", |e| match e {
        SessionEvent::Host(h) if !h.features.is_empty() => Some(h.features.clone()),
        _ => None,
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_viewer_learns_the_hosts_mac_addresses() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, _| {}).await;
    let mut v = connect(&relay, &host.id, with_password);
    let features = host_features(&mut v).await;
    assert!(
        features.iter().any(|f| f == "wake-info"),
        "wake-info missing in {features:?}"
    );
    let expected: Vec<String> = SYNTHETIC_MACS
        .iter()
        .map(|m| wake::format_mac(*m))
        .collect();
    assert_eq!(expected, ["00:00:5e:00:53:01", "00:00:5e:00:53:02"]);
    assert_eq!(wake_info(&mut v).await, expected);
    v.session.disconnect();
    v.session.wait_ended().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unusable_addresses_from_a_host_are_dropped() {
    let relay = TestRelay::start().await;
    let good = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x07];
    let host = start_host(&relay, |_, s| {
        let mut macs = vec![
            [0; 6],
            [0x01, 0x00, 0x5e, 0x00, 0x00, 0xfb],
            [0xff; 6],
            good,
            good,
        ];
        macs.extend((0..40u8).map(|i| [0x00, 0x00, 0x5e, 0x00, 0x53, 0x80 + i]));
        s.wake_macs = macs;
    })
    .await;
    let mut v = connect(&relay, &host.id, with_password);
    let macs = wake_info(&mut v).await;
    assert_eq!(macs.len(), wake::MAX_MACS);
    assert_eq!(macs[0], "00:00:5e:00:53:07");
    assert_eq!(macs[1], "00:00:5e:00:53:80");
    v.session.disconnect();
    v.session.wait_ended().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_without_adapters_sends_an_empty_list() {
    let relay = TestRelay::start().await;
    let host = start_host(&relay, |_, s| s.wake_macs.clear()).await;
    let mut v = connect(&relay, &host.id, with_password);
    assert!(wake_info(&mut v).await.is_empty());
    v.session.disconnect();
    v.session.wait_ended().await;
}
