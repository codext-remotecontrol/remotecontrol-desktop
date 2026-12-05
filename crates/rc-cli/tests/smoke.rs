//! Runs the real `rc-cli` binary: a synthetic host and viewers against the in-test relay and against rc-relay.

#[path = "../../rc-engine/tests/common/relay.rs"]
#[allow(dead_code)]
mod relay;

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_rc-cli");

struct Kill(std::process::Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn run(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    tokio::task::spawn_blocking(move || {
        let out = Command::new(BIN)
            .args(&args)
            .env("RC_LOG", "warn")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_test_relay() {
    let relay = relay::TestRelay::start().await;
    let r = relay.clone();
    smoke(&relay.url, &relay.http_url, move |id| r.host_online(id)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_rc_relay() {
    let relay = rc_relay::start(rc_relay::Config::ephemeral())
        .await
        .unwrap();
    let url = relay.url();
    let http = format!("http://{}", relay.local_addr());
    let check = url.clone();
    smoke(&url, &http, move |id| {
        let rt = tokio::runtime::Handle::current();
        let ids = [id.to_string()];
        tokio::task::block_in_place(|| rt.block_on(rc_engine::relay::presence(&check, &ids)))
            .map(|p| p.get(id).is_some_and(|p| p.online))
            .unwrap_or(false)
    })
    .await;
    relay.shutdown().await;
}

async fn smoke(url: &str, http_url: &str, host_online: impl Fn(&str) -> bool) {
    let data = std::env::temp_dir().join(format!(
        "rc-cli-smoke-{}-{}",
        std::process::id(),
        url.rsplit(':').next().unwrap_or("")
    ));
    let mut child = Command::new(BIN)
        .args([
            "host",
            "--synthetic",
            "--relay",
            url,
            "--password",
            "pw-123",
            "--no-direct",
        ])
        .args(["--data", data.to_str().unwrap()])
        .env("RC_LOG", "warn")
        .env("RC_NO_HW_ENCODER", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let _host = Kill(child);
    let (id, otp) = tokio::task::spawn_blocking(move || {
        let mut lines = BufReader::new(stdout).lines();
        let mut id = None;
        let mut otp = None;
        while id.is_none() || otp.is_none() {
            let line = lines.next().expect("host output").unwrap();
            if let Some(v) = line.strip_prefix("ID: ") {
                id = Some(v.replace(' ', ""));
            } else if let Some(v) = line.strip_prefix("One-time password: ") {
                otp = Some(v.to_string());
            }
        }
        std::thread::spawn(move || for _ in lines {});
        (id.unwrap(), otp.unwrap())
    })
    .await
    .unwrap();
    assert_eq!(id.len(), 9);
    assert_eq!(otp.len(), 6);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !host_online(&id) {
        assert!(
            std::time::Instant::now() < deadline,
            "host did not come online"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (code, out, err) = run(&[
        "connect",
        &id,
        "--password",
        "pw-123",
        "--relay",
        url,
        "--frames",
        "30",
        "--synthetic",
    ])
    .await;
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("frames=")
            && out.contains("fps=")
            && out.contains("rtt_ms=")
            && out.contains("path=relay"),
        "{out}"
    );
    assert!(out.contains("encoder=openh264"), "real H.264: {out}");

    let (code, out, err) = run(&[
        "connect",
        &id,
        "--password",
        &otp,
        "--relay",
        url,
        "--frames",
        "5",
        "--synthetic",
        "--native",
    ])
    .await;
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(
        out.contains("decoded=640x360"),
        "the picture decodes: {out}"
    );

    let (code, _, err) = run(&[
        "connect",
        &id,
        "--password",
        "nope",
        "--relay",
        url,
        "--frames",
        "5",
        "--synthetic",
    ])
    .await;
    assert_eq!(code, 2);
    assert!(err.contains("WrongPassword"), "{err}");

    // the host only accepts password sessions
    let (code, _, err) = run(&[
        "connect",
        &id,
        "--relay",
        url,
        "--frames",
        "5",
        "--synthetic",
    ])
    .await;
    assert_eq!(code, 2);
    assert!(err.contains("PasswordRequired"), "{err}");

    let (code, out, _) = run(&["relay-check", "--relay", http_url]).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("ok"), "{out}");
    let (code, _, _) = run(&["relay-check", "--relay", "ws://127.0.0.1:1"]).await;
    assert_eq!(code, 1);
    let (code, _, _) = run(&["connect", "12", "--relay", url]).await;
    assert_eq!(code, 1);
    let _ = std::fs::remove_dir_all(&data);
}
