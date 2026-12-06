//! Conformance tests for `docs/PROTOCOL.md` section 1. Every test runs against the in-process relay, or
//! against `RC_RELAY_URL` when set:
//!
//! ```sh
//! cargo test -p rc-relay
//! RC_RELAY_URL=wss://rc-relay.codext.de cargo test -p rc-relay --test conformance
//! ```

mod common;

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD};
use bytes::Bytes;
use common::*;
use futures_util::{SinkExt, StreamExt};
use rc_proto::IdentityKey;
use rc_proto::relay::{ClientMsg, Presence, ServerMsg, close};
use tokio_tungstenite::tungstenite::Message;

fn pattern(n: usize, seed: u32) -> Bytes {
    let mut b: Vec<u8> = (0..n)
        .map(|i| {
            (i as u32)
                .wrapping_mul(31)
                .wrapping_add(seed.wrapping_mul(7)) as u8
        })
        .collect();
    if n >= 4 {
        b[..4].copy_from_slice(&seed.to_be_bytes());
    }
    b.into()
}

async fn presence(relay: &Relay, ids: &[&str]) -> serde_json::Map<String, serde_json::Value> {
    let r = http(relay, "GET", &format!("/v1/presence?ids={}", ids.join(","))).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.headers.get("access-control-allow-origin").unwrap(), "*");
    serde_json::from_slice(&r.body).unwrap()
}

fn entry(p: &serde_json::Map<String, serde_json::Value>, id: &str) -> Presence {
    serde_json::from_value(p[id].clone()).unwrap()
}

#[tokio::test]
async fn health_cors_and_404() {
    let relay = relay().await;
    let r = http(&relay, "GET", "/v1/health").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.headers.get("access-control-allow-origin").unwrap(), "*");
    let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["ok"], true);
    let version = body["version"].as_str().unwrap_or_default();
    assert!(
        version.split('.').count() == 3 && version.split('.').all(|p| p.parse::<u32>().is_ok()),
        "{body}"
    );
    assert_eq!(body.as_object().map(|o| o.len()), Some(2), "{body}");

    for p in ["/", "/v1", "/v2/health", "/v1/healthz"] {
        assert_eq!(http(&relay, "GET", p).await.status, 404, "{p}");
    }
    let r = http(&relay, "OPTIONS", "/v1/presence").await;
    assert_eq!(r.status, 204);
    assert_eq!(r.headers.get("access-control-allow-origin").unwrap(), "*");
    assert_eq!(
        http(&relay, "GET", "/v1/host?id=123456789").await.status,
        426
    );
}

#[tokio::test]
async fn invalid_id_is_a_bad_request() {
    let relay = relay().await;
    for p in [
        "/v1/host?id=012345678",
        "/v1/connect?id=12345",
        "/v1/accept?id=abc&sid=0&sig=x",
        "/v1/host",
    ] {
        Client::open(&relay, p)
            .await
            .expect_error("bad_request", close::BAD_REQUEST)
            .await;
    }
}

#[tokio::test]
async fn claims_an_id_and_keeps_it() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (host, claimed) = host_online(&relay, &id, &key).await;
    assert!(claimed);
    host.close().await;
    let (host, claimed) = host_online(&relay, &id, &key).await;
    assert!(!claimed);
    host.close().await;
}

#[tokio::test]
async fn different_key_gets_id_taken() {
    let relay = relay().await;
    let id = new_id();
    host_online(&relay, &id, &IdentityKey::generate())
        .await
        .0
        .close()
        .await;
    let mut host = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut host).await;
    host.send(&auth(&relay, &id, &nonce, &IdentityKey::generate()))
        .await;
    host.expect_error("id_taken", close::ID_TAKEN).await;
}

#[tokio::test]
async fn fresh_nonce_per_socket() {
    let relay = relay().await;
    let id = new_id();
    let mut a = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let mut b = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let (na, nb) = (challenge(&mut a).await, challenge(&mut b).await);
    assert_eq!(B64.decode(&na).unwrap().len(), 32);
    assert_ne!(na, nb);
}

#[tokio::test]
async fn bad_auth_is_refused() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let other_id = if id == "987654321" {
        "123456789"
    } else {
        "987654321"
    };
    type Case<'a> = Box<dyn Fn(&str) -> String + 'a>;
    let cases: Vec<Case> = vec![
        Box::new(|n| serde_json::to_string(&auth(&relay, &id, &format!("{n}x"), &key)).unwrap()),
        Box::new(|n| serde_json::to_string(&auth(&relay, other_id, n, &key)).unwrap()),
        Box::new(|_| "not json".into()),
        Box::new(|_| r#"{"t":"hello"}"#.into()),
        Box::new(|_| r#"{"t":"auth","key":1,"sig":2,"name":"x","os":"x","ver":"x"}"#.into()),
        Box::new(|n| {
            let ClientMsg::Auth {
                key: k,
                sig,
                name,
                os,
                ver,
            } = auth(&relay, &id, n, &key)
            else {
                unreachable!()
            };
            serde_json::to_string(&ClientMsg::Auth {
                key: k[4..].into(),
                sig,
                name,
                os,
                ver,
            })
            .unwrap()
        }),
        Box::new(|n| {
            let ClientMsg::Auth {
                key: k,
                name,
                os,
                ver,
                ..
            } = auth(&relay, &id, n, &key)
            else {
                unreachable!()
            };
            serde_json::to_string(&ClientMsg::Auth {
                key: k,
                sig: "%%%".into(),
                name,
                os,
                ver,
            })
            .unwrap()
        }),
        Box::new(|n| {
            let ClientMsg::Auth { key: k, sig, .. } = auth(&relay, &id, n, &key) else {
                unreachable!()
            };
            serde_json::json!({ "t": "auth", "key": k, "sig": sig }).to_string()
        }),
    ];
    for (i, make) in cases.iter().enumerate() {
        let mut host = Client::open(&relay, &format!("/v1/host?id={id}")).await;
        let nonce = challenge(&mut host).await;
        host.text(make(&nonce)).await;
        assert_eq!(
            host.msg().await,
            ServerMsg::Error {
                code: "bad_auth".into(),
                message: None
            },
            "case {i}"
        );
        assert_eq!(host.closed().await.code, close::BAD_AUTH, "case {i}");
    }
    // Nothing got claimed by the failed attempts.
    let (host, claimed) = host_online(&relay, &id, &key).await;
    assert!(claimed);
    host.close().await;
}

#[tokio::test]
async fn small_order_keys_are_refused() {
    // The 8-torsion points of Ed25519 and a non-canonical twin: with R = identity and S = 0 the signature
    // verifies for every message under a non-strict check.
    let keys = [
        "0100000000000000000000000000000000000000000000000000000000000000",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
        "0000000000000000000000000000000000000000000000000000000000000080",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    ];
    let relay = relay().await;
    let id = new_id();
    let mut sig = [0u8; 64];
    sig[0] = 1;
    for hex in keys {
        let key: Vec<u8> = (0..32)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let mut host = Client::open(&relay, &format!("/v1/host?id={id}")).await;
        challenge(&mut host).await;
        host.send(&ClientMsg::Auth {
            key: B64.encode(&key),
            sig: B64.encode(sig),
            name: "x".into(),
            os: "linux".into(),
            ver: "2".into(),
        })
        .await;
        host.expect_error("bad_auth", close::BAD_AUTH).await;
    }
}

#[tokio::test]
async fn auth_times_out() {
    let relay = relay().await;
    let mut host = Client::open(&relay, &format!("/v1/host?id={}", new_id())).await;
    challenge(&mut host).await;
    let t0 = Instant::now();
    host.expect_error("bad_auth", close::BAD_AUTH).await;
    assert!(
        t0.elapsed() >= relay.auth_timeout - Duration::from_millis(300),
        "{:?}",
        t0.elapsed()
    );
}

#[tokio::test]
async fn newer_control_socket_replaces_older() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut a, _) = host_online(&relay, &id, &key).await;
    let (mut b, claimed) = host_online(&relay, &id, &key).await;
    assert!(!claimed);
    let c = a.closed().await;
    assert_eq!((c.code, c.reason.as_str()), (close::REPLACED, "replaced"));
    let mut viewer = Client::open(&relay, &format!("/v1/connect?id={id}&name=V&os=linux")).await;
    wait_sid(&mut viewer).await;
    incoming(&mut b).await;
}

#[tokio::test]
async fn ping_gets_pong() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let mut host = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut host).await;
    host.send(&ClientMsg::Ping).await;
    assert_eq!(host.msg().await, ServerMsg::Pong);
    host.send(&auth(&relay, &id, &nonce, &key)).await;
    assert!(matches!(host.msg().await, ServerMsg::Ok { .. }));
    host.send(&ClientMsg::Ping).await;
    assert_eq!(host.msg().await, ServerMsg::Pong);
    host.text(r#"{ "t": "ping" }"#).await;
    assert_eq!(host.msg().await, ServerMsg::Pong);

    let (mut viewer, mut hs) = pair(&relay, &id, &key, &mut host).await;
    viewer.send(&ClientMsg::Ping).await;
    assert_eq!(viewer.msg().await, ServerMsg::Pong);
    hs.send(&ClientMsg::Ping).await;
    assert_eq!(hs.msg().await, ServerMsg::Pong);
}

#[tokio::test]
async fn offline_host() {
    let relay = relay().await;
    Client::open(
        &relay,
        &format!("/v1/connect?id={}&name=V&os=linux", new_id()),
    )
    .await
    .expect_error("offline", close::OFFLINE)
    .await;
    let id = new_id();
    let (host, _) = host_online(&relay, &id, &IdentityKey::generate()).await;
    host.close().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Client::open(&relay, &format!("/v1/connect?id={id}&name=V&os=linux"))
        .await
        .expect_error("offline", close::OFFLINE)
        .await;
}

#[tokio::test]
async fn waiting_and_incoming() {
    let relay = relay().await;
    let id = new_id();
    let (mut host, _) = host_online(&relay, &id, &IdentityKey::generate()).await;
    let mut viewer = Client::open(
        &relay,
        &format!("/v1/connect?id={id}&name=Anna%27s%20PC%20%C3%BC&os=windows"),
    )
    .await;
    let sid = wait_sid(&mut viewer).await;
    assert!(
        sid.len() == 16
            && sid
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{sid}"
    );
    let (sid2, name, os, country) = incoming(&mut host).await;
    assert_eq!(
        (sid2.as_str(), name.as_str(), os.as_str()),
        (sid.as_str(), "Anna's PC ü", "windows")
    );
    if relay.is_local() {
        assert_eq!(country, None);
    } else if let Some(c) = country {
        assert_eq!(c.len(), 2, "{c}");
    }
    let long = "x".repeat(200);
    let _v2 = Client::open(
        &relay,
        &format!("/v1/connect?id={id}&name={long}&os={long}"),
    )
    .await;
    let (_, name, os, _) = incoming(&mut host).await;
    assert_eq!((name.chars().count(), os.chars().count()), (64, 32));
}

#[tokio::test]
async fn forwards_binary_both_ways_in_order() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let (viewer, hs) = pair(&relay, &id, &key, &mut host).await;
    let sizes = [
        1,
        2,
        3,
        17,
        1024,
        65536,
        131072,
        MAX_FRAME - 1,
        MAX_FRAME,
        0,
    ];
    let size = |i: usize| sizes[i % sizes.len()];
    let n = 120;
    let (mut vtx, mut vrx) = viewer.split();
    let (mut htx, mut hrx) = hs.split();
    let send_v = async {
        for i in 0..n {
            vtx.send(Message::Binary(pattern(size(i), i as u32)))
                .await
                .unwrap();
        }
    };
    let send_h = async {
        for i in 0..n {
            htx.send(Message::Binary(pattern(size(i + 3), 1000 + i as u32)))
                .await
                .unwrap();
        }
    };
    let recv_h = async {
        for i in 0..n {
            match tokio::time::timeout(WAIT, hrx.next()).await.unwrap() {
                Some(Ok(Message::Binary(b))) => {
                    assert!(b == pattern(size(i), i as u32), "viewer frame {i}")
                }
                m => panic!("host got {m:?}"),
            }
        }
    };
    let recv_v = async {
        for i in 0..n {
            match tokio::time::timeout(WAIT, vrx.next()).await.unwrap() {
                Some(Ok(Message::Binary(b))) => {
                    assert!(b == pattern(size(i + 3), 1000 + i as u32), "host frame {i}")
                }
                m => panic!("viewer got {m:?}"),
            }
        }
    };
    tokio::join!(send_v, send_h, recv_h, recv_v);

    // Text frames other than ping are not forwarded.
    vtx.send(Message::text("hello")).await.unwrap();
    vtx.send(Message::Binary(Bytes::from_static(&[9])))
        .await
        .unwrap();
    match tokio::time::timeout(WAIT, hrx.next()).await.unwrap() {
        Some(Ok(Message::Binary(b))) => assert_eq!(&b[..], &[9]),
        m => panic!("host got {m:?}"),
    }
}

#[tokio::test]
async fn sessions_of_one_host_are_independent() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let (mut v1, mut h1) = pair(&relay, &id, &key, &mut host).await;
    let (mut v2, mut h2) = pair(&relay, &id, &key, &mut host).await;
    v1.binary_send(vec![1]).await;
    v2.binary_send(vec![2]).await;
    assert_eq!(&h1.binary().await[..], &[1]);
    assert_eq!(&h2.binary().await[..], &[2]);
    h1.close().await;
    assert_eq!(v1.closed().await.code, close::PEER_LEFT);
    h2.binary_send(vec![3]).await;
    assert_eq!(&v2.binary().await[..], &[3]);
}

#[tokio::test]
async fn viewer_times_out_without_host() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let mut viewer = Client::open(&relay, &format!("/v1/connect?id={id}&name=V&os=linux")).await;
    let sid = wait_sid(&mut viewer).await;
    incoming(&mut host).await;
    let t0 = Instant::now();
    viewer.expect_error("timeout", close::TIMEOUT).await;
    assert!(
        t0.elapsed() >= relay.session_timeout - Duration::from_millis(300),
        "{:?}",
        t0.elapsed()
    );
    Client::open(
        &relay,
        &format!(
            "/v1/accept?id={id}&sid={sid}&sig={}",
            accept_sig(&relay, &id, &sid, &key)
        ),
    )
    .await
    .expect_error("bad_auth", close::BAD_AUTH)
    .await;
}

#[tokio::test]
async fn bad_accepts_are_refused() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let other = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let mut viewer = Client::open(&relay, &format!("/v1/connect?id={id}&name=V&os=linux")).await;
    let sid = wait_sid(&mut viewer).await;
    incoming(&mut host).await;
    let zero = "0000000000000000";
    let bad = [
        format!(
            "/v1/accept?id={id}&sid={sid}&sig={}",
            accept_sig(&relay, &id, &sid, &other)
        ),
        format!(
            "/v1/accept?id={id}&sid={sid}&sig={}",
            accept_sig(&relay, &id, zero, &key)
        ),
        format!(
            "/v1/accept?id={id}&sid={sid}&sig={}",
            URL_SAFE_NO_PAD.encode([0u8; 64])
        ),
        format!("/v1/accept?id={id}&sid={sid}&sig="),
        format!("/v1/accept?id={id}&sid={sid}"),
        format!(
            "/v1/accept?id={id}&sid={zero}&sig={}",
            accept_sig(&relay, &id, zero, &key)
        ),
        format!(
            "/v1/accept?id={id}&sid=xyz&sig={}",
            accept_sig(&relay, &id, "xyz", &key)
        ),
    ];
    for p in &bad {
        Client::open(&relay, p)
            .await
            .expect_error("bad_auth", close::BAD_AUTH)
            .await;
    }
    // Still waiting: the right signature pairs.
    let ok = format!(
        "/v1/accept?id={id}&sid={sid}&sig={}",
        accept_sig(&relay, &id, &sid, &key)
    );
    let mut hs = Client::open(&relay, &ok).await;
    assert_eq!(hs.msg().await, ServerMsg::Paired);
    assert_eq!(viewer.msg().await, ServerMsg::Paired);
    // A sid pairs only once.
    Client::open(&relay, &ok)
        .await
        .expect_error("bad_auth", close::BAD_AUTH)
        .await;
    // Unclaimed id.
    let nobody = new_id();
    Client::open(
        &relay,
        &format!(
            "/v1/accept?id={nobody}&sid={sid}&sig={}",
            accept_sig(&relay, &nobody, &sid, &key)
        ),
    )
    .await
    .expect_error("bad_auth", close::BAD_AUTH)
    .await;
    hs.close().await;
}

#[tokio::test]
async fn peer_left_closes_the_other_side() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let (mut v, h) = pair(&relay, &id, &key, &mut host).await;
    h.close().await;
    let c = v.closed().await;
    assert_eq!((c.code, c.reason.as_str()), (close::PEER_LEFT, "peer_left"));
    let (v, mut h) = pair(&relay, &id, &key, &mut host).await;
    v.close().await;
    let c = h.closed().await;
    assert_eq!((c.code, c.reason.as_str()), (close::PEER_LEFT, "peer_left"));
    host.send(&ClientMsg::Ping).await;
    assert_eq!(host.msg().await, ServerMsg::Pong);
}

#[tokio::test]
async fn frames_above_256_kib_are_refused() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let (mut v, mut h) = pair(&relay, &id, &key, &mut host).await;
    v.binary_send(vec![7u8; MAX_FRAME]).await;
    assert_eq!(h.binary().await.len(), MAX_FRAME);
    v.binary_send(vec![7u8; MAX_FRAME + 1]).await;
    assert_eq!(v.closed().await.code, close::BAD_REQUEST);
    assert_eq!(h.closed().await.code, close::PEER_LEFT);
    host.binary_send(vec![0u8; MAX_FRAME + 1]).await;
    assert_eq!(host.closed().await.code, close::BAD_REQUEST);
}

/// A viewer from `ip` connects and leaves again before the host accepts.
async fn knock(relay: &Relay, host: &mut Client, id: &str, ip: Option<&str>) {
    let mut v = Client::open_with(relay, &format!("/v1/connect?id={id}&name=V&os=linux"), ip).await;
    wait_sid(&mut v).await;
    incoming(host).await;
    v.close().await;
}

async fn expect_limited(relay: &Relay, id: &str, ip: Option<&str>) {
    Client::open_with(relay, &format!("/v1/connect?id={id}&name=V&os=linux"), ip)
        .await
        .expect_error("rate_limited", close::RATE_LIMITED)
        .await;
}

#[tokio::test]
async fn rate_limit_per_ip_and_id() {
    let relay = relay().await;
    let id = new_id();
    let (mut host, _) = host_online(&relay, &id, &IdentityKey::generate()).await;
    let ip = Some("203.0.113.1");
    for _ in 0..10 {
        knock(&relay, &mut host, &id, ip).await;
    }
    expect_limited(&relay, &id, ip).await;
    if !relay.is_local() {
        return;
    }
    // Other IPs still get through.
    knock(&relay, &mut host, &id, Some("203.0.113.2")).await;
    // Only the last X-Forwarded-For entry counts; earlier ones are client-supplied.
    for i in 0..10 {
        knock(
            &relay,
            &mut host,
            &id,
            Some(&format!("198.51.100.{i}, 203.0.113.50")),
        )
        .await;
    }
    expect_limited(&relay, &id, Some("198.51.100.99, 203.0.113.50")).await;
    // IPv6 clients count per /48.
    for i in 0..10 {
        knock(
            &relay,
            &mut host,
            &id,
            Some(&format!("2001:db8:1:{i:x}::1")),
        )
        .await;
    }
    expect_limited(&relay, &id, Some("2001:db8:1:ffff::1")).await;
    knock(&relay, &mut host, &id, Some("2001:db8:2::1")).await;
}

#[tokio::test]
async fn at_most_ten_viewers_wait_per_id() {
    let relay = relay().await;
    if !relay.is_local() {
        eprintln!("skipped: needs X-Forwarded-For, only the in-process relay trusts it");
        return;
    }
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let mut waiting = Vec::new();
    for i in 0..10 {
        let ip = format!("203.0.113.{i}");
        let mut v = Client::open_with(
            &relay,
            &format!("/v1/connect?id={id}&name=V&os=linux"),
            Some(&ip),
        )
        .await;
        wait_sid(&mut v).await;
        let (sid, ..) = incoming(&mut host).await;
        waiting.push((v, sid));
    }
    expect_limited(&relay, &id, Some("203.0.113.99")).await;
    // Accepting one frees its slot.
    let (mut v, sid) = waiting.pop().unwrap();
    let mut hs = Client::open(
        &relay,
        &format!(
            "/v1/accept?id={id}&sid={sid}&sig={}",
            accept_sig(&relay, &id, &sid, &key)
        ),
    )
    .await;
    assert_eq!(hs.msg().await, ServerMsg::Paired);
    assert_eq!(v.msg().await, ServerMsg::Paired);
    knock(&relay, &mut host, &id, Some("203.0.113.98")).await;
}

#[tokio::test]
async fn per_ip_limits_over_all_ids() {
    if !relay().await.is_local() {
        return;
    }
    let limits = rc_relay::Limits {
        connects_per_min: 3,
        sockets_per_min: 4,
        presence_per_min: 2,
        ..local_config().limits
    };
    let relay = start(
        rc_relay::Config {
            limits,
            ..local_config()
        },
        None,
    )
    .await;
    let ip = Some("203.0.113.7");
    for _ in 0..3 {
        Client::open_with(
            &relay,
            &format!("/v1/connect?id={}&name=V&os=linux", new_id()),
            ip,
        )
        .await
        .expect_error("offline", close::OFFLINE)
        .await;
    }
    expect_limited(&relay, &new_id(), ip).await;
    // Host and accept sockets share one budget.
    for _ in 0..3 {
        let mut h = Client::open_with(&relay, &format!("/v1/host?id={}", new_id()), ip).await;
        challenge(&mut h).await;
    }
    Client::open_with(
        &relay,
        &format!("/v1/accept?id={}&sid=0000000000000000&sig=x", new_id()),
        ip,
    )
    .await
    .expect_error("bad_auth", close::BAD_AUTH)
    .await;
    Client::open_with(&relay, &format!("/v1/host?id={}", new_id()), ip)
        .await
        .expect_error("rate_limited", close::RATE_LIMITED)
        .await;
    let xff = [("x-forwarded-for", "203.0.113.7")];
    assert_eq!(
        http_with(&relay, "GET", "/v1/presence?ids=123456789", &xff)
            .await
            .status,
        200
    );
    assert_eq!(
        http_with(&relay, "GET", "/v1/presence?ids=123456789", &xff)
            .await
            .status,
        200
    );
    let r = http_with(&relay, "GET", "/v1/presence?ids=123456789", &xff).await;
    assert_eq!(r.status, 429);
    // Other IPs are unaffected.
    let other = [("x-forwarded-for", "203.0.113.8")];
    assert_eq!(
        http_with(&relay, "GET", "/v1/presence?ids=123456789", &other)
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn new_ids_per_ip_are_limited() {
    if !relay().await.is_local() {
        return;
    }
    let limits = rc_relay::Limits {
        new_ids_per_hour: 2,
        ..local_config().limits
    };
    let relay = start(
        rc_relay::Config {
            limits,
            ..local_config()
        },
        None,
    )
    .await;
    let key = IdentityKey::generate();
    let first = new_id();
    for id in [first.clone(), new_id()] {
        host_online(&relay, &id, &key).await.0.close().await;
    }
    let id = new_id();
    let mut h = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut h).await;
    h.send(&auth(&relay, &id, &nonce, &key)).await;
    h.expect_error("rate_limited", close::RATE_LIMITED).await;
    // Coming back with an id it already holds is fine.
    let (_h, claimed) = host_online(&relay, &first, &key).await;
    assert!(!claimed);
}

#[tokio::test]
async fn refusals_linger() {
    if !relay().await.is_local() {
        return;
    }
    let limits = rc_relay::Limits {
        linger: Duration::from_millis(600),
        ..local_config().limits
    };
    let relay = start(
        rc_relay::Config {
            limits,
            ..local_config()
        },
        None,
    )
    .await;
    let t0 = Instant::now();
    let mut c = Client::open(
        &relay,
        &format!("/v1/accept?id={}&sid=0000000000000000&sig=x", new_id()),
    )
    .await;
    c.expect_error("bad_auth", close::BAD_AUTH).await;
    assert!(
        t0.elapsed() >= Duration::from_millis(550),
        "{:?}",
        t0.elapsed()
    );
    // Offline is not a refusal of the client and answers at once.
    let t0 = Instant::now();
    Client::open(
        &relay,
        &format!("/v1/connect?id={}&name=V&os=linux", new_id()),
    )
    .await
    .expect_error("offline", close::OFFLINE)
    .await;
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "{:?}",
        t0.elapsed()
    );
}

#[tokio::test]
async fn connection_caps() {
    if !relay().await.is_local() {
        return;
    }
    let limits = rc_relay::Limits {
        sockets_per_ip: 2,
        ..local_config().limits
    };
    let relay = start(
        rc_relay::Config {
            limits,
            ..local_config()
        },
        None,
    )
    .await;
    let a = Client::open(&relay, &format!("/v1/host?id={}", new_id())).await;
    let _b = Client::open(&relay, &format!("/v1/host?id={}", new_id())).await;
    let path = format!("/v1/host?id={}", new_id());
    assert_eq!(Client::try_open(&relay, &path, &[]).await.err(), Some(429));
    // Another IP has its own budget.
    assert!(
        Client::try_open(&relay, &path, &[("x-forwarded-for", "203.0.113.9")])
            .await
            .is_ok()
    );
    a.close().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(Client::try_open(&relay, &path, &[]).await.is_ok());

    let limits = rc_relay::Limits {
        max_connections: 1,
        ..local_config().limits
    };
    let relay = start(
        rc_relay::Config {
            limits,
            ..local_config()
        },
        None,
    )
    .await;
    let _only = Client::open(&relay, &format!("/v1/host?id={}", new_id())).await;
    let url = format!("{}/v1/host?id={}", relay.url, new_id());
    let second = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::connect_async(url),
    )
    .await
    .unwrap();
    assert!(second.is_err());
}

#[tokio::test]
async fn browsers_are_refused() {
    let relay = relay().await;
    let origin = [("origin", "https://example.com")];
    let id = new_id();
    assert_eq!(
        Client::try_open(&relay, &format!("/v1/host?id={id}"), &origin)
            .await
            .err(),
        Some(403)
    );
    assert_eq!(
        Client::try_open(
            &relay,
            &format!("/v1/connect?id={id}&name=V&os=linux"),
            &origin
        )
        .await
        .err(),
        Some(403)
    );
    assert_eq!(
        http_with(&relay, "GET", &format!("/v1/presence?ids={id}"), &origin)
            .await
            .status,
        403
    );
    let r = http_with(&relay, "GET", "/v1/health", &origin).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.headers.get("access-control-allow-origin").unwrap(), "*");
}

#[tokio::test]
async fn signatures_are_bound_to_the_relay() {
    let relay = relay().await;
    let id = new_id();
    let key = IdentityKey::generate();
    let mut h = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut h).await;
    h.send(&ClientMsg::Auth {
        key: key.public_b64(),
        sig: key.sign_b64(&rc_proto::keys::relay_auth_message(
            "other-relay.example.com",
            &id,
            &nonce,
        )),
        name: "x".into(),
        os: "linux".into(),
        ver: "2".into(),
    })
    .await;
    h.expect_error("bad_auth", close::BAD_AUTH).await;

    let (mut host, _) = host_online(&relay, &id, &key).await;
    let mut v = Client::open(&relay, &format!("/v1/connect?id={id}&name=V&os=linux")).await;
    let sid = wait_sid(&mut v).await;
    incoming(&mut host).await;
    let other = URL_SAFE_NO_PAD.encode(key.sign(&rc_proto::keys::relay_accept_message(
        "other-relay.example.com",
        &id,
        &sid,
    )));
    Client::open(&relay, &format!("/v1/accept?id={id}&sid={sid}&sig={other}"))
        .await
        .expect_error("bad_auth", close::BAD_AUTH)
        .await;

    if !relay.is_local() {
        return;
    }
    // Behind a proxy that rewrites Host, --public-host names the relay.
    let config = rc_relay::Config {
        public_host: Some("Relay.Example.com".into()),
        ..local_config()
    };
    let proxied = start(config, None).await;
    let mut h = Client::open(&proxied, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut h).await;
    h.send(&auth(&proxied, &id, &nonce, &key)).await;
    h.expect_error("bad_auth", close::BAD_AUTH).await;
    let mut h = Client::open(&proxied, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut h).await;
    h.send(&ClientMsg::Auth {
        key: key.public_b64(),
        sig: key.sign_b64(&rc_proto::keys::relay_auth_message(
            "relay.example.com",
            &id,
            &nonce,
        )),
        name: "x".into(),
        os: "linux".into(),
        ver: "2".into(),
    })
    .await;
    assert_eq!(h.msg().await, ServerMsg::Ok { claimed: true });
}

#[tokio::test]
async fn needs_a_data_dir_unless_ephemeral() {
    let config = rc_relay::Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        ..rc_relay::Config::default()
    };
    assert!(rc_relay::start(config).await.is_err());
    assert!(rc_relay::start(rc_relay::Config::ephemeral()).await.is_ok());
}

#[tokio::test]
async fn presence_reports_hosts() {
    let relay = relay().await;
    let id = new_id();
    let unknown = new_id();
    let t0 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let (host, _) = host_online(&relay, &id, &IdentityKey::generate()).await;
    let p = presence(&relay, &[&id, &unknown, "bogus"]).await;
    let me = entry(&p, &id);
    assert!(me.online);
    // last_seen is the start of the UTC day (allow for clock skew against a remote relay).
    let day = me.last_seen.unwrap();
    assert_eq!(day % 86_400_000, 0);
    assert!(
        day + 86_400_000 + 60_000 >= t0 && day <= t0 + 60_000,
        "{day} {t0}"
    );
    assert_eq!(
        entry(&p, &unknown),
        Presence {
            online: false,
            last_seen: None
        }
    );
    assert_eq!(
        p["bogus"],
        serde_json::json!({ "online": false, "last_seen": null })
    );
    host.close().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let me = entry(&presence(&relay, &[&id]).await, &id);
    assert!(!me.online);
    assert!(me.last_seen.is_some());

    let ids: Vec<String> = (0..100).map(|i| (100_000_000 + i).to_string()).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    assert_eq!(presence(&relay, &refs).await.len(), 100);
    let mut more = refs.clone();
    more.push("999999999");
    assert_eq!(
        http(
            &relay,
            "GET",
            &format!("/v1/presence?ids={}", more.join(","))
        )
        .await
        .status,
        400
    );
    assert!(presence(&relay, &[]).await.is_empty());
}

#[tokio::test]
async fn state_survives_restart() {
    let relay = relay().await;
    if !relay.is_local() {
        return;
    }
    drop(relay);
    let dir = tempfile::tempdir().unwrap();
    let config = || rc_relay::Config {
        data_dir: Some(dir.path().to_owned()),
        ..local_config()
    };
    let id = new_id();
    let key = IdentityKey::generate();

    let relay = start(config(), None).await;
    let (host, claimed) = host_online(&relay, &id, &key).await;
    assert!(claimed);
    host.close().await;
    relay.local.unwrap().shutdown().await;

    let relay = start(config(), None).await;
    let last_seen = entry(&presence(&relay, &[&id]).await, &id).last_seen;
    assert!(last_seen.is_some());
    let (_host, claimed) = host_online(&relay, &id, &key).await;
    assert!(!claimed);
    let mut other = Client::open(&relay, &format!("/v1/host?id={id}")).await;
    let nonce = challenge(&mut other).await;
    other
        .send(&auth(&relay, &id, &nonce, &IdentityKey::generate()))
        .await;
    other.expect_error("id_taken", close::ID_TAKEN).await;
}

#[tokio::test]
async fn serves_tls() {
    if std::env::var("RC_RELAY_URL").is_ok_and(|u| !u.is_empty()) {
        return;
    }
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (cert_path, key_path) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&cert_path, cert.cert.pem()).unwrap();
    std::fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
    let config = rc_relay::Config {
        tls: Some(rc_relay::TlsFiles {
            cert: cert_path,
            key: key_path,
        }),
        ..local_config()
    };
    let relay = start(config, Some(cert.cert.der().clone())).await;
    assert!(relay.url.starts_with("wss://127.0.0.1:"));

    let r = http(&relay, "GET", "/v1/health").await;
    assert_eq!(r.status, 200);
    let id = new_id();
    let key = IdentityKey::generate();
    let (mut host, _) = host_online(&relay, &id, &key).await;
    let (mut v, mut h) = pair(&relay, &id, &key, &mut host).await;
    v.binary_send(vec![1, 2, 3]).await;
    assert_eq!(&h.binary().await[..], &[1, 2, 3]);
}
