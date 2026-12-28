mod check;
mod doctor;
mod intake;
mod lock;
mod process;
mod project;
mod publish;
mod queue;
mod router;
mod run;
mod runner;
mod settings;
mod verify;
mod web;
mod workspace;

use clap::{Parser, Subcommand};
use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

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
    /// Create the project's .conyard/ folder, without using a model
    Init {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Only show what would be written
        #[arg(long)]
        dry_run: bool,
    },
    /// Show a project's checks and approve them
    Enable {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Approve without asking
        #[arg(long)]
        yes: bool,
    },
    /// Run a project's checks in the lock, without an agent
    Check {
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Run one task and prove the result
    Run {
        /// The task file, see docs/task.example.toml
        task: PathBuf,
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// An approved worker
        #[arg(long)]
        worker: Option<String>,
    },
}

fn main() -> ExitCode {
    let name = std::env::args_os().next().map(PathBuf::from);
    if name.is_some_and(|n| n.file_name() == Some(check::NAME.as_ref())) {
        return ExitCode::from(check::client().clamp(0, 255) as u8);
    }
    let result = match Cli::parse().command {
        Command::Doctor { offline, worker } => doctor::run(offline, worker.as_deref()),
        Command::Init { project, dry_run } => project::init(&project, dry_run).map(|()| true),
        Command::Enable { project, yes } => enable(&project, yes),
        Command::Check { project } => run::check(&project),
        Command::Run {
            task,
            project,
            worker,
        } => run::run(&task, &project, worker.as_deref()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("conyard: {e}");
            ExitCode::from(2)
        }
    }
}

fn enable(dir: &Path, yes: bool) -> Result<bool, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let conyard_home = settings::conyard_home(Path::new(&home));
    let project = project::Project::open(dir)?;
    println!("{}", project.summary());
    if project.is_enabled(&conyard_home)? {
        println!("Already enabled.");
        return Ok(true);
    }
    if !yes {
        if !io::stdin().is_terminal() {
            return Err("run this in a terminal to answer, or add --yes".into());
        }
        print!("Allow Conyard to run these commands here? Type yes: ");
        io::stdout().flush().map_err(|e| e.to_string())?;
        let mut answer = String::new();
        io::stdin()
            .read_line(&mut answer)
            .map_err(|e| e.to_string())?;
        if answer.trim() != "yes" {
            println!("Nothing was enabled.");
            return Ok(false);
        }
    }
    project.enable(&conyard_home)?;
    println!(
        "Enabled. A change to {} needs approval again.",
        project::FILE
    );
    Ok(true)
}
