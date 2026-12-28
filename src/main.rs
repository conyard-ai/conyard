mod doctor;
mod intake;
mod lock;
mod process;
mod publish;
mod queue;
mod router;
mod runner;
mod settings;
mod verify;
mod web;

use clap::{Parser, Subcommand};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    version,
    about = "Gives coding tasks to the cheapest fitting model and proves the result"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check the tools, the locks and one tiny live call per approved worker
    Doctor {
        /// Skip the live model calls
        #[arg(long, conflicts_with = "worker")]
        offline: bool,
        /// Call only this worker, by its name or model
        #[arg(long)]
        worker: Option<String>,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Doctor { offline, worker } => match doctor::run(offline, worker.as_deref()) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(e) => {
                eprintln!("conyard: {e}");
                ExitCode::FAILURE
            }
        },
    }
}
