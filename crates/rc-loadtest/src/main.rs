//! Relay load generator. `run` drives one generator and writes its results as JSON; `aggregate` merges the
//! results of all generators of a run. Method and numbers: docs/SCALING.md.

mod hist;
mod net;
mod report;
mod run;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Load generator for the RemoteControl relay")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum Cmd {
    /// Open idle hosts and active sessions against a relay, hold them, write the results.
    Run(run::RunArgs),
    /// Merge result files (or directories of them) into one summary.
    Aggregate {
        paths: Vec<PathBuf>,
        /// Idle hosts that count as "held".
        #[arg(long, default_value_t = 100_000)]
        goal_hosts: u64,
        /// Active sessions that count as "held" (at the same time as the hosts).
        #[arg(long, default_value_t = 1_000)]
        goal_sessions: u64,
        /// Summary JSON (with the merged timeline).
        #[arg(long)]
        json: Option<PathBuf>,
    },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Run(args) => tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?
            .block_on(run::run(args)),
        Cmd::Aggregate {
            paths,
            goal_hosts,
            goal_sessions,
            json,
        } => {
            let summary = report::aggregate(&paths, goal_hosts, goal_sessions)?;
            if let Some(p) = json {
                std::fs::write(p, serde_json::to_vec_pretty(&summary)?)?;
            }
            print!("{}", report::markdown(&summary));
            Ok(())
        }
    }
}
