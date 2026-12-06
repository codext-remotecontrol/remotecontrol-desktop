//! Per-generator results and their aggregation over all generators of a run.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::hist::Hist;

/// Timeline grid of the samples (wall clock), so samples of all generators line up.
pub const SAMPLE_MS: u64 = 5000;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Sample {
    /// Unix ms, a multiple of `SAMPLE_MS`.
    pub t: u64,
    pub hosts: i64,
    pub session_hosts: i64,
    pub sessions: i64,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    /// Resident memory (MiB) and CPU time used so far (s) of the generator process (Linux).
    #[serde(default)]
    pub rss_mb: f64,
    #[serde(default)]
    pub cpu_s: f64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub shard: u32,
    pub url: String,
    pub config: serde_json::Value,
    /// The generator's public IP and the Cloudflare location serving it (`/cdn-cgi/trace`), per destination address.
    #[serde(default)]
    pub trace: Vec<(String, String, String)>,
    pub started_ms: u64,
    pub ramp_start_ms: u64,
    pub hold_start_ms: u64,
    pub hold_end_ms: u64,
    pub ended_ms: u64,
    pub target_hosts: u64,
    pub target_sessions: u64,
    /// Idle hosts connected before the hold window and still on the same socket at its end.
    pub hosts_survived_hold: u64,
    /// Sessions paired before the hold window and still on the same sockets at its end.
    pub sessions_survived_hold: u64,
    pub counts: BTreeMap<String, u64>,
    pub hists: BTreeMap<String, Hist>,
    pub timeline: Vec<Sample>,
    /// (unix ms, kind) of every failed attempt and dropped connection (at most `MAX_EVENTS`).
    #[serde(default, alias = "drops")]
    pub events: Vec<(u64, String)>,
    /// (unix ms, kind) of the mass reconnects.
    #[serde(default)]
    pub waves: Vec<(u64, String)>,
}

const MAX_EVENTS: usize = 300_000;

#[derive(Default)]
pub struct Metrics {
    hists: Mutex<BTreeMap<String, Hist>>,
    counts: Mutex<BTreeMap<String, u64>>,
    pub hosts: AtomicI64,
    pub session_hosts: AtomicI64,
    pub sessions: AtomicI64,
    pub bytes_sent: AtomicU64,
    pub bytes_recv: AtomicU64,
    pub frames_sent: AtomicU64,
    pub frames_recv: AtomicU64,
    pub acks_recv: AtomicU64,
    events: Mutex<Vec<(u64, String)>>,
}

impl Metrics {
    pub fn count(&self, key: impl AsRef<str>) {
        let mut c = self.counts.lock();
        match c.get_mut(key.as_ref()) {
            Some(v) => *v += 1,
            None => {
                c.insert(key.as_ref().to_owned(), 1);
            }
        }
    }

    pub fn hist(&self, key: &str, ms: f64) {
        let mut h = self.hists.lock();
        match h.get_mut(key) {
            Some(v) => v.record(ms),
            None => h.entry(key.to_owned()).or_default().record(ms),
        }
    }

    pub fn sample(&self, t: u64) -> Sample {
        Sample {
            t,
            hosts: self.hosts.load(Ordering::Relaxed),
            session_hosts: self.session_hosts.load(Ordering::Relaxed),
            sessions: self.sessions.load(Ordering::Relaxed),
            bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            bytes_recv: self.bytes_recv.load(Ordering::Relaxed),
            rss_mb: 0.0,
            cpu_s: 0.0,
        }
    }

    pub fn counts(&self) -> BTreeMap<String, u64> {
        let mut c = self.counts.lock().clone();
        for (k, v) in [
            ("frames.sent", &self.frames_sent),
            ("frames.recv", &self.frames_recv),
            ("frames.acked", &self.acks_recv),
            ("bytes.sent", &self.bytes_sent),
            ("bytes.recv", &self.bytes_recv),
        ] {
            c.insert(k.into(), v.load(Ordering::Relaxed));
        }
        c
    }

    /// Counts a failure or drop and keeps when it happened.
    pub fn event(&self, key: &str) {
        self.count(key);
        let mut d = self.events.lock();
        if d.len() < MAX_EVENTS {
            d.push((crate::run::now_ms(), key.to_owned()));
        }
    }

    pub fn events(&self) -> Vec<(u64, String)> {
        self.events.lock().clone()
    }

    pub fn count_of(&self, key: &str) -> u64 {
        self.counts.lock().get(key).copied().unwrap_or(0)
    }

    pub fn hists(&self) -> BTreeMap<String, Hist> {
        self.hists.lock().clone()
    }
}

#[derive(Debug, Serialize)]
pub struct HistSummary {
    pub n: u64,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl From<&Hist> for HistSummary {
    fn from(h: &Hist) -> Self {
        let r = |v: f64| (v * 10.0).round() / 10.0;
        HistSummary {
            n: h.n,
            mean: r(h.mean()),
            p50: r(h.quantile(0.5)),
            p95: r(h.quantile(0.95)),
            p99: r(h.quantile(0.99)),
            max: r(h.max),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub generators: usize,
    pub url: String,
    /// Cloudflare location -> generators it served.
    pub colos: BTreeMap<String, Vec<u32>>,
    /// Public IPs used by more than one generator.
    pub shared_ips: Vec<String>,
    pub hold_start_ms: u64,
    pub hold_end_ms: u64,
    pub target_hosts: u64,
    pub target_sessions: u64,
    pub peak_hosts: i64,
    pub peak_control_sockets: i64,
    pub peak_sessions: i64,
    pub peak_sockets: i64,
    /// Longest stretch (s) with idle hosts >= `goal_hosts` and sessions >= `goal_sessions` at the same time.
    pub goal_hosts: u64,
    pub goal_sessions: u64,
    pub goal_held_s: u64,
    pub hosts_survived_hold: u64,
    pub sessions_survived_hold: u64,
    pub host_connect_success: f64,
    pub session_pair_success: f64,
    pub presence_success: f64,
    /// Bytes the generators received from the relay during the hold window (almost all host -> viewer frames).
    pub hold_relayed_mbit_per_s: f64,
    pub counts: BTreeMap<String, u64>,
    pub latency_ms: BTreeMap<String, HistSummary>,
    /// Seconds (unix) with dropped connections and how many, over all generators.
    pub drops_per_second: Vec<(u64, u64)>,
    /// Failures and drops per minute (unix ms of the minute) and kind.
    pub events_per_minute: Vec<(u64, BTreeMap<String, u64>)>,
    /// Stretches (unix ms) with hosts and sessions at or above the goal.
    pub goal_stretches: Vec<(u64, u64)>,
    pub waves: Vec<WaveSummary>,
    pub resources: Vec<Resources>,
    pub timeline: Vec<Sample>,
}

#[derive(Debug, Serialize)]
pub struct WaveSummary {
    pub n: usize,
    pub at_ms: u64,
    pub kind: String,
    pub dropped: u64,
    pub recovered: u64,
    /// Per host, from the drop to online again.
    pub recover_ms: HistSummary,
    /// Last sample before the wave (the sample at the wave's own instant may already miss some hosts).
    pub hosts_before: i64,
    pub hosts_min: i64,
    /// From the wave until the idle hosts are back to the count before it (5 s samples).
    pub back_after_s: Option<u64>,
    /// All wave hosts are offline at once for at least the first backoff (1 s), shorter than a sample, so the
    /// lowest count and the time below the goal come from the per-host recovery times, not from the samples.
    pub hosts_lowest: i64,
    /// `None`: the recovered wave hosts alone never brought the count back to the goal.
    pub below_goal_ms: Option<f64>,
}

fn wave_summary(
    n: usize,
    at: u64,
    kind: &str,
    timeline: &[Sample],
    counts: &BTreeMap<String, u64>,
    hists: &BTreeMap<String, Hist>,
    goal_hosts: u64,
) -> WaveSummary {
    let before = timeline.iter().rfind(|s| s.t < at).map_or(0, |s| s.hosts);
    let after: Vec<&Sample> = timeline
        .iter()
        .filter(|s| s.t >= at && s.t <= at + 600_000)
        .collect();
    let dropped = counts
        .get(&format!("wave{n}.dropped"))
        .copied()
        .unwrap_or(0);
    let recover = hists
        .get(&format!("wave{n}.recover_ms"))
        .cloned()
        .unwrap_or_default();
    let lowest = before - dropped as i64;
    let short = goal_hosts as i64 - lowest;
    let below_goal_ms = if short <= 0 || dropped == 0 {
        Some(0.0)
    } else if short as u64 > recover.n {
        None
    } else {
        Some((recover.quantile(short as f64 / dropped as f64) * 10.0).round() / 10.0)
    };
    WaveSummary {
        n,
        at_ms: at,
        kind: kind.to_owned(),
        dropped,
        recovered: counts
            .get(&format!("wave{n}.recovered"))
            .copied()
            .unwrap_or(0),
        recover_ms: HistSummary::from(&recover),
        hosts_before: before,
        hosts_min: after.iter().map(|s| s.hosts).min().unwrap_or(before),
        back_after_s: after
            .iter()
            .find(|s| s.hosts >= before)
            .map(|s| (s.t - at) / 1000),
        hosts_lowest: lowest,
        below_goal_ms,
    }
}

#[derive(Debug, Serialize)]
pub struct Resources {
    pub shard: u32,
    pub max_rss_mb: f64,
    /// CPU cores used, highest 5 s sample and mean over the run.
    pub max_cpu: f64,
    pub mean_cpu: f64,
}

fn collect(path: &Path, out: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    if path.is_dir() {
        for e in std::fs::read_dir(path)? {
            collect(&e?.path(), out)?;
        }
    } else if path.extension().is_some_and(|e| e == "json")
        && !path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("summary"))
    {
        out.push(path.to_owned());
    }
    Ok(())
}

pub fn aggregate(
    paths: &[PathBuf],
    goal_hosts: u64,
    goal_sessions: u64,
) -> anyhow::Result<Summary> {
    let mut files = Vec::new();
    for p in paths {
        collect(p, &mut files)?;
    }
    let mut reports = Vec::new();
    for f in &files {
        let r: Report = serde_json::from_slice(&std::fs::read(f)?)
            .map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?;
        reports.push(r);
    }
    anyhow::ensure!(!reports.is_empty(), "no results found");

    let mut counts = BTreeMap::<String, u64>::new();
    let mut hists = BTreeMap::<String, Hist>::new();
    let mut grid = BTreeMap::<u64, Sample>::new();
    for r in &reports {
        for (k, v) in &r.counts {
            *counts.entry(k.clone()).or_default() += v;
        }
        for (k, h) in &r.hists {
            hists.entry(k.clone()).or_default().merge(h);
        }
        for s in &r.timeline {
            let g = grid.entry(s.t).or_insert(Sample {
                t: s.t,
                ..Sample::default()
            });
            g.hosts += s.hosts;
            g.session_hosts += s.session_hosts;
            g.sessions += s.sessions;
            g.bytes_sent += s.bytes_sent;
            g.bytes_recv += s.bytes_recv;
        }
    }
    let timeline: Vec<Sample> = grid.into_values().collect();
    let mut colos = BTreeMap::<String, Vec<u32>>::new();
    let mut ips = BTreeMap::<String, std::collections::BTreeSet<u32>>::new();
    for r in &reports {
        for (_, ip, colo) in &r.trace {
            let gens = colos.entry(colo.clone()).or_default();
            if !gens.contains(&r.shard) {
                gens.push(r.shard);
            }
            ips.entry(ip.clone()).or_default().insert(r.shard);
        }
    }
    let shared_ips = ips
        .into_iter()
        .filter(|(_, g)| g.len() > 1)
        .map(|(ip, _)| ip)
        .collect();
    let mut per_second = BTreeMap::<u64, u64>::new();
    let mut per_minute = BTreeMap::<u64, BTreeMap<String, u64>>::new();
    for r in &reports {
        for (t, kind) in &r.events {
            if kind.contains(".drop.") {
                *per_second.entry(t / 1000).or_default() += 1;
            }
            *per_minute
                .entry(t / 60_000 * 60_000)
                .or_default()
                .entry(kind.clone())
                .or_default() += 1;
        }
    }
    let mut goal_stretches: Vec<(u64, u64)> = Vec::new();
    for s in &timeline {
        if s.hosts as u64 >= goal_hosts && s.sessions as u64 >= goal_sessions {
            match goal_stretches.last_mut() {
                Some(last) if last.1 + SAMPLE_MS == s.t => last.1 = s.t,
                _ => goal_stretches.push((s.t, s.t)),
            }
        }
    }
    let waves = reports
        .iter()
        .find(|r| !r.waves.is_empty())
        .map(|r| {
            r.waves
                .iter()
                .enumerate()
                .map(|(i, (at, kind))| {
                    wave_summary(i + 1, *at, kind, &timeline, &counts, &hists, goal_hosts)
                })
                .collect()
        })
        .unwrap_or_default();
    let resources = reports
        .iter()
        .map(|r| {
            let cpu: Vec<f64> = r
                .timeline
                .windows(2)
                .filter(|w| w[1].t > w[0].t && w[1].cpu_s >= w[0].cpu_s)
                .map(|w| (w[1].cpu_s - w[0].cpu_s) / ((w[1].t - w[0].t) as f64 / 1000.0))
                .collect();
            Resources {
                shard: r.shard,
                max_rss_mb: r.timeline.iter().map(|s| s.rss_mb).fold(0.0, f64::max),
                max_cpu: (cpu.iter().copied().fold(0.0, f64::max) * 100.0).round() / 100.0,
                mean_cpu: if cpu.is_empty() {
                    0.0
                } else {
                    (cpu.iter().sum::<f64>() / cpu.len() as f64 * 100.0).round() / 100.0
                },
            }
        })
        .collect();

    let mut goal_held = 0u64;
    let mut run_start: Option<u64> = None;
    let mut prev_t = 0u64;
    for s in &timeline {
        let ok = s.hosts as u64 >= goal_hosts && s.sessions as u64 >= goal_sessions;
        if ok && run_start.is_some() && s.t != prev_t + SAMPLE_MS {
            run_start = None;
        }
        if ok {
            let st = *run_start.get_or_insert(s.t);
            goal_held = goal_held.max((s.t - st) / 1000);
        } else {
            run_start = None;
        }
        prev_t = s.t;
    }

    let hold_start = reports.iter().map(|r| r.hold_start_ms).max().unwrap_or(0);
    let hold_end = reports.iter().map(|r| r.hold_end_ms).min().unwrap_or(0);
    let in_hold: Vec<&Sample> = timeline
        .iter()
        .filter(|s| s.t >= hold_start && s.t <= hold_end)
        .collect();
    let mbit = match (in_hold.first(), in_hold.last()) {
        (Some(a), Some(b)) if b.t > a.t => {
            (b.bytes_recv - a.bytes_recv) as f64 * 8.0 / ((b.t - a.t) as f64 / 1000.0) / 1e6
        }
        _ => 0.0,
    };
    let rate = |ok: &str, attempt: &str| {
        let a = counts.get(attempt).copied().unwrap_or(0);
        if a == 0 {
            0.0
        } else {
            counts.get(ok).copied().unwrap_or(0) as f64 / a as f64
        }
    };
    let presence_total: u64 = counts
        .iter()
        .filter(|(k, _)| k.starts_with("presence."))
        .filter(|(k, _)| k.as_str() == "presence.ok" || k.starts_with("presence.fail."))
        .map(|(_, v)| v)
        .sum();
    Ok(Summary {
        generators: reports.len(),
        url: reports[0].url.clone(),
        colos,
        shared_ips,
        hold_start_ms: hold_start,
        hold_end_ms: hold_end,
        target_hosts: reports.iter().map(|r| r.target_hosts).sum(),
        target_sessions: reports.iter().map(|r| r.target_sessions).sum(),
        peak_hosts: timeline.iter().map(|s| s.hosts).max().unwrap_or(0),
        peak_control_sockets: timeline
            .iter()
            .map(|s| s.hosts + s.session_hosts)
            .max()
            .unwrap_or(0),
        peak_sessions: timeline.iter().map(|s| s.sessions).max().unwrap_or(0),
        peak_sockets: timeline
            .iter()
            .map(|s| s.hosts + s.session_hosts + 2 * s.sessions)
            .max()
            .unwrap_or(0),
        goal_hosts,
        goal_sessions,
        goal_held_s: goal_held,
        hosts_survived_hold: reports.iter().map(|r| r.hosts_survived_hold).sum(),
        sessions_survived_hold: reports.iter().map(|r| r.sessions_survived_hold).sum(),
        host_connect_success: rate("host.ok", "host.attempt"),
        session_pair_success: rate("session.ok", "session.attempt"),
        presence_success: if presence_total == 0 {
            0.0
        } else {
            counts.get("presence.ok").copied().unwrap_or(0) as f64 / presence_total as f64
        },
        hold_relayed_mbit_per_s: (mbit * 10.0).round() / 10.0,
        counts,
        latency_ms: hists
            .iter()
            .map(|(k, h)| (k.clone(), HistSummary::from(h)))
            .collect(),
        drops_per_second: per_second.into_iter().collect(),
        events_per_minute: per_minute.into_iter().collect(),
        goal_stretches,
        waves,
        resources,
        timeline,
    })
}

pub fn markdown(s: &Summary) -> String {
    let mut o = String::new();
    let pct = |v: f64| format!("{:.3} %", v * 100.0);
    let _ = writeln!(o, "## Relay load test: {}\n", s.url);
    let _ = writeln!(o, "| | |\n|---|---|");
    let _ = writeln!(o, "| Generators | {} |", s.generators);
    let colos: Vec<String> = s.colos.iter().map(|(c, g)| format!("{c} {g:?}")).collect();
    let _ = writeln!(
        o,
        "| Cloudflare locations (generators) | {} |",
        colos.join(", ")
    );
    let _ = writeln!(
        o,
        "| Public IPs shared by generators | {} |",
        s.shared_ips.len()
    );
    let _ = writeln!(
        o,
        "| Idle hosts (target / peak concurrent) | {} / {} |",
        s.target_hosts, s.peak_hosts
    );
    let _ = writeln!(
        o,
        "| Control sockets incl. session hosts (peak) | {} |",
        s.peak_control_sockets
    );
    let _ = writeln!(
        o,
        "| Active sessions (target / peak) | {} / {} |",
        s.target_sessions, s.peak_sessions
    );
    let _ = writeln!(o, "| WebSockets open (peak) | {} |", s.peak_sockets);
    let _ = writeln!(
        o,
        "| Held >= {} hosts and >= {} sessions | {} s |",
        s.goal_hosts, s.goal_sessions, s.goal_held_s
    );
    let hold_s = s.hold_end_ms.saturating_sub(s.hold_start_ms) / 1000;
    let _ = writeln!(
        o,
        "| Hosts up for the whole hold window ({hold_s} s) | {} |",
        s.hosts_survived_hold
    );
    let _ = writeln!(
        o,
        "| Sessions up for the whole hold window | {} |",
        s.sessions_survived_hold
    );
    let _ = writeln!(
        o,
        "| Host connect+auth success | {} |",
        pct(s.host_connect_success)
    );
    let _ = writeln!(
        o,
        "| Session pairing success | {} |",
        pct(s.session_pair_success)
    );
    let _ = writeln!(o, "| Presence success | {} |", pct(s.presence_success));
    let _ = writeln!(
        o,
        "| Traffic out of the relay during hold | {} Mbit/s |",
        s.hold_relayed_mbit_per_s
    );
    let utc = |ms: u64| {
        let s = ms / 1000;
        format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60)
    };
    let stretches: Vec<String> = s
        .goal_stretches
        .iter()
        .filter(|(a, b)| b > a)
        .map(|(a, b)| format!("{}-{} ({} s)", utc(*a), utc(*b), (b - a) / 1000))
        .collect();
    let _ = writeln!(
        o,
        "| At or above the goal (UTC, 5 s samples) | {} |",
        stretches.join(", ")
    );
    if !s.waves.is_empty() {
        let _ = writeln!(
            o,
            "\n| Wave | at (UTC) | kind | hosts dropped / back | hosts before / lowest sample / lowest | back to before | below {} hosts | recovery p50 / p95 / p99 / max (ms) |\n|---|---|---|---|---|---|---|---|",
            s.goal_hosts
        );
        for w in &s.waves {
            let back = w
                .back_after_s
                .map_or("no".to_string(), |b| format!("{b} s"));
            let below = w
                .below_goal_ms
                .map_or("not back".to_string(), |b| format!("{b} ms"));
            let r = &w.recover_ms;
            let _ = writeln!(
                o,
                "| {} | {} | {} | {} / {} | {} / {} / {} | {back} | {below} | {} / {} / {} / {} |",
                w.n,
                utc(w.at_ms),
                w.kind,
                w.dropped,
                w.recovered,
                w.hosts_before,
                w.hosts_min,
                w.hosts_lowest,
                r.p50,
                r.p95,
                r.p99,
                r.max
            );
        }
    }
    if !s.resources.is_empty() {
        let rss = s.resources.iter().map(|r| r.max_rss_mb).fold(0.0, f64::max);
        let cpu = s.resources.iter().map(|r| r.max_cpu).fold(0.0, f64::max);
        let mean = s.resources.iter().map(|r| r.mean_cpu).sum::<f64>() / s.resources.len() as f64;
        let _ = writeln!(
            o,
            "\nGenerators: highest RSS {rss:.0} MiB, highest CPU {cpu:.2} cores (5 s sample), mean CPU {mean:.2} cores."
        );
    }
    let _ = writeln!(
        o,
        "\n| Latency (ms) | n | p50 | p95 | p99 | max |\n|---|---|---|---|---|---|"
    );
    for (k, h) in &s.latency_ms {
        let _ = writeln!(
            o,
            "| {k} | {} | {} | {} | {} | {} |",
            h.n, h.p50, h.p95, h.p99, h.max
        );
    }
    let mut bursts = s.drops_per_second.clone();
    bursts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if !bursts.is_empty() {
        let _ = writeln!(
            o,
            "\n| Drops in one second (largest) | connections |\n|---|---|"
        );
        for (t, n) in bursts.iter().take(10) {
            let _ = writeln!(o, "| unix {t} | {n} |");
        }
    }
    if !s.events_per_minute.is_empty() {
        let _ = writeln!(o, "\n| Minute (UTC) | failures and drops |\n|---|---|");
        for (m, kinds) in &s.events_per_minute {
            let mut k: Vec<(&String, &u64)> = kinds.iter().collect();
            k.sort_by(|a, b| b.1.cmp(a.1));
            let list: Vec<String> = k.iter().take(4).map(|(k, v)| format!("{k} {v}")).collect();
            let _ = writeln!(o, "| {} | {} |", utc(*m), list.join(", "));
        }
    }
    let _ = writeln!(o, "\n| Counter | value |\n|---|---|");
    for (k, v) in &s.counts {
        let _ = writeln!(o, "| {k} | {v} |");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shaped like soak run 47621688640: the wave fires on the sample grid and recovery takes about 2 s, so the
    // sample at the wave already misses some hosts and no sample sees the dip.
    #[test]
    fn wave_against_the_sample_before_it_and_minutes_past_the_first_hour() {
        let at = 1_796_545_265_000;
        let sample = |t: u64, hosts: i64| Sample {
            t,
            hosts,
            sessions: 10,
            ..Sample::default()
        };
        let mut recover = Hist::default();
        for ms in 1..=200 {
            recover.record(ms as f64 * 10.0);
        }
        let report = Report {
            waves: vec![(at, "close".into())],
            hold_start_ms: at - 3_600_000,
            hold_end_ms: at + 3_600_000,
            counts: BTreeMap::from([
                ("wave1.dropped".into(), 200),
                ("wave1.recovered".into(), 200),
            ]),
            hists: BTreeMap::from([("wave1.recover_ms".into(), recover)]),
            timeline: vec![
                sample(at - 5000, 1000),
                sample(at, 990),
                sample(at + 5000, 1000),
            ],
            events: (0..90)
                .map(|m| (at - 3_600_000 + m * 60_000, "host.drop.x".into()))
                .collect(),
            ..Report::default()
        };
        let dir = std::env::temp_dir().join(format!("rc-loadtest-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("result-0.json"),
            serde_json::to_vec(&report).unwrap(),
        )
        .unwrap();
        let summary = |goal| aggregate(std::slice::from_ref(&dir), goal, 1).unwrap();

        let w = summary(900).waves.remove(0);
        assert_eq!(
            (w.hosts_before, w.hosts_min, w.hosts_lowest),
            (1000, 990, 800)
        );
        assert_eq!(w.back_after_s, Some(5));
        let below = w.below_goal_ms.unwrap();
        assert!((1000.0..=1021.0).contains(&below), "{below}");
        assert_eq!(summary(800).waves[0].below_goal_ms, Some(0.0));
        assert_eq!(summary(1100).waves[0].below_goal_ms, None);

        let md = markdown(&summary(900));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(md.matches("host.drop.x 1 |").count(), 90);
        assert!(md.contains("| 1000 / 990 / 800 | 5 s | "), "{md}");
    }
}
