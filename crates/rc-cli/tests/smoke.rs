//! Runs the real `rc-cli` binary: a synthetic host and viewers against the in-test relay.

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
async fn host_connect_and_relay_check() {
    let relay = relay::TestRelay::start().await;
    let data = std::env::temp_dir().join(format!("rc-cli-smoke-{}", std::process::id()));
    let mut child = Command::new(BIN)
        .args([
            "host",
            "--synthetic",
            "--relay",
            &relay.url,
            "--password",
            "pw-123",
            "--no-direct",
        ])
        .args(["--data", data.to_str().unwrap()])
        .env("RC_LOG", "warn")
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
    while !relay.host_online(&id) {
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
        &relay.url,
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
    assert!(out.contains("encoder=synthetic"), "{out}");

    let (code, out, err) = run(&[
        "connect",
        &id,
        "--password",
        &otp,
        "--relay",
        &relay.url,
        "--frames",
        "5",
        "--synthetic",
        "--native",
    ])
    .await;
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");

    let (code, _, err) = run(&[
        "connect",
        &id,
        "--password",
        "nope",
        "--relay",
        &relay.url,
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
        &relay.url,
        "--frames",
        "5",
        "--synthetic",
    ])
    .await;
    assert_eq!(code, 2);
    assert!(err.contains("PasswordRequired"), "{err}");

    let (code, out, _) = run(&["relay-check", "--relay", &relay.http_url]).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("ok"), "{out}");
    let (code, _, _) = run(&["relay-check", "--relay", "ws://127.0.0.1:1"]).await;
    assert_eq!(code, 1);
    let (code, _, _) = run(&["connect", "12", "--relay", &relay.url]).await;
    assert_eq!(code, 1);
    let _ = std::fs::remove_dir_all(&data);
}
