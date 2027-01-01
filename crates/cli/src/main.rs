//! The `conyard` command: reads the arguments and calls the engine.

mod health;
mod up;
mod usage;
mod worker;

use clap::{Parser, Subcommand};
use conyard_engine::{
    agent::desk,
    breaks, check, doctor, health as engine_health,
    ideas::IdeaState,
    keycmd, process, project, pull,
    queue::{Queue, State},
    reasons, review, run, services, settings, setup, work,
};
use conyard_web::server;
use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::signal::unix::{SignalKind, signal};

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
enum KeyAction {
    /// Store a key. It is typed hidden or piped in, never an argument
    Add {
        /// The first part of the names of its models
        #[arg(long)]
        provider: Option<String>,
        /// A name of your own. Without it: the provider
        #[arg(long)]
        name: Option<String>,
    },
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
    /// Show the health of Conyard
    Health {
        /// Also show what is fine
        #[arg(long)]
        all: bool,
    },
    /// Your own keys of model providers
    Key {
        #[command(subcommand)]
        action: KeyAction,
    },
    /// Choose which models may do your tasks
    Setup {
        /// Approve this model without asking; can be repeated
        #[arg(long)]
        model: Vec<String>,
    },
    /// Show one approved worker and set its switch, end date and budget
    ///
    /// Limits do not stop a worker yet once a task is running, but they stop it
    /// from starting another: an off, ended or over-budget worker leaves its
    /// task queued with the reason and looks again after a pause. A budget counts
    /// the use of the last 30 days.
    Worker {
        /// A worker from settings.toml
        name: String,
        /// Turn it off, with an optional reason
        #[arg(
            long,
            num_args = 0..=1,
            default_missing_value = "",
            value_name = "WHY",
            conflicts_with = "on"
        )]
        off: Option<String>,
        /// Turn it back on
        #[arg(long)]
        on: bool,
        /// End of that day in UTC, YYYY-MM-DD
        #[arg(long, value_name = "YYYY-MM-DD")]
        until: Option<String>,
        /// Most requests it may make
        #[arg(long, value_name = "N")]
        requests: Option<u64>,
        /// Most tokens it may use
        #[arg(long, value_name = "N")]
        tokens: Option<u64>,
        /// Remove all limits
        #[arg(long, conflicts_with_all = ["off", "on", "until", "requests", "tokens"])]
        clear: bool,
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
    /// Put a task in the queue
    Add {
        /// The task file, see docs/task.example.toml
        #[arg(required_unless_present = "issue")]
        task: Option<PathBuf>,
        /// Take the task from your own GitHub issue with this number
        #[arg(long, conflicts_with_all = ["task", "priority"])]
        issue: Option<u64>,
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// An approved worker
        #[arg(long)]
        worker: Option<String>,
        /// 0 is the most urgent, 3 can wait
        #[arg(long, short, default_value_t = 2, value_parser = clap::value_parser!(i64).range(0..=3))]
        priority: i64,
        /// Why the task is added even when its preparation has problems
        #[arg(long, value_name = "REASON")]
        anyway: Option<String>,
    },
    /// Work through the queue, most urgent first
    Work {
        /// Keep waiting for new tasks
        #[arg(long)]
        watch: bool,
        /// Open a pull request for every proven task
        #[arg(long)]
        publish: bool,
        /// Run only the tasks of this approved worker
        #[arg(long)]
        only: Option<String>,
    },
    /// Open a pull request for a proven task
    Publish { id: i64 },
    /// Let an approved model read a pull request and post what it finds
    Review {
        /// The pull request. Without it: all that carry the label ai-review
        number: Option<u64>,
        /// Keep waiting for the label
        #[arg(long, conflicts_with = "number")]
        watch: bool,
        /// Show the review instead of posting it
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// An approved worker
        #[arg(long)]
        worker: Option<String>,
    },
    /// Learn from GitHub which pull requests were merged or closed
    Sync,
    /// Show which labelled issues Conyard would take; it starts nothing
    Pull {
        /// Only the issues with this label
        #[arg(long)]
        label: Option<String>,
    },
    /// Stop the board, the workers and the reviewer cleanly
    ///
    /// A task that was running goes back into the queue when the next worker starts.
    Down,
    /// Show whether the board and the worker run in the background
    Status,
    /// List all tasks
    List {
        /// Show only tasks that are not merged, rejected or cancelled
        #[arg(long, conflicts_with = "reasons")]
        open: bool,
        /// Count why tasks stopped in the last 30 days
        #[arg(long)]
        reasons: bool,
    },
    /// Write an idea down, or mark one as done
    Idea {
        /// The idea, in your own words
        #[arg(required_unless_present = "done", conflicts_with = "done", num_args = 1..)]
        text: Vec<String>,
        /// Mark an idea as done
        #[arg(long, value_name = "NUMBER")]
        done: Option<i64>,
    },
    /// List the open ideas
    Ideas {
        /// Also show done and planned ideas, with their state
        #[arg(long)]
        all: bool,
    },
    /// Show one task and what happened to it
    Show { id: i64 },
    /// Put a proven patch into the project's files
    Apply { id: i64 },
    /// Break the changed lines of a proven task and report what no test noticed
    Break {
        id: i64,
        /// Most breaks to try
        #[arg(long, default_value_t = 5, value_name = "N")]
        max: usize,
    },
    /// Turn a proven patch down
    Reject { id: i64, why: Option<String> },
    /// Let a task that needs you run again
    Retry { id: i64 },
    /// Cancel a task, also while it runs
    Cancel { id: i64 },
    /// Show the live board in this terminal
    Board,
    /// Serve the local board on 127.0.0.1
    Web {
        /// Port on 127.0.0.1
        #[arg(long, default_value_t = 7700)]
        port: u16,
        /// Print the login token to the terminal
        #[arg(long)]
        show_token: bool,
    },
    /// Show what each worker used
    Usage {
        /// Print again every 5 seconds until Ctrl-C
        #[arg(long)]
        watch: bool,
    },
}

fn main() -> ExitCode {
    quiet_closed_pipe();
    let name = std::env::args_os().next().map(PathBuf::from);
    let is = |other: &str| {
        name.as_ref()
            .is_some_and(|n| n.file_name() == Some(other.as_ref()))
    };
    if is(check::NAME) {
        return ExitCode::from(check::client().clamp(0, 255) as u8);
    }
    if is(desk::NAME) {
        return ExitCode::from(desk::main().clamp(0, 255) as u8);
    }
    let result = match Cli::parse().command {
        Command::Doctor { offline, worker } => doctor::run(offline, worker.as_deref()),
        Command::Health { all } => health_cmd(all),
        Command::Setup { model } => setup::run(&model).map(|()| true),
        Command::Worker {
            name,
            off,
            on,
            until,
            requests,
            tokens,
            clear,
        } => worker::run(
            &name,
            off.as_deref(),
            on,
            until.as_deref(),
            requests,
            tokens,
            clear,
        ),
        Command::Init { project, dry_run } => project::init(&project, dry_run).map(|()| true),
        Command::Enable { project, yes } => enable(&project, yes),
        Command::Check { project } => run::check(&project),
        Command::Run {
            task,
            project,
            worker,
        } => work::run(&task, &project, worker.as_deref()),
        Command::Add {
            task,
            issue,
            project,
            worker,
            priority,
            anyway,
        } => {
            let anyway = anyway.as_deref();
            if anyway.is_some_and(|r| r.trim().is_empty()) {
                Err("--anyway needs a reason".into())
            } else {
                match (task, issue) {
                    (Some(task), _) => {
                        work::add(&task, &project, worker.as_deref(), priority, anyway)
                    }
                    (None, Some(issue)) => {
                        work::add_issue(issue, &project, worker.as_deref(), anyway)
                    }
                    (None, None) => Err("name a task file or an issue".into()),
                }
                .map(|()| true)
            }
        }
        Command::Work {
            watch,
            publish,
            only,
        } => service_run(services::WORK, only.as_deref(), watch, || {
            work::work(watch, publish, only.as_deref())
        }),
        Command::Publish { id } => work::publish(id).map(|()| true),
        Command::Review {
            number,
            watch,
            dry_run,
            project,
            worker,
        } => {
            let run = || review::run(number, watch, dry_run, &project, worker.as_deref());
            if watch {
                service_run(services::REVIEW, worker.as_deref(), true, run)
            } else {
                run()
            }
        }
        Command::Sync => work::sync().map(|()| true),
        Command::Pull { label } => pull::show(
            &PathBuf::from("."),
            &label.unwrap_or_else(|| pull::LABEL.into()),
        )
        .map(|()| true),
        Command::Down => down(),
        Command::Status => status(),
        Command::Key {
            action: KeyAction::Add { provider, name },
        } => keycmd::add(provider.as_deref(), name.as_deref()).map(|()| true),
        Command::List {
            open,
            reasons: show_reasons,
        } => if show_reasons {
            reasons::report().map(|lines| {
                for line in lines {
                    println!("{line}");
                }
            })
        } else if open {
            work::list_open()
        } else {
            work::list()
        }
        .map(|()| true),
        Command::Idea { text, done } => match done {
            Some(id) => idea_done(id),
            None => idea_add(&text.join(" ")),
        },
        Command::Ideas { all } => ideas(all),
        Command::Show { id } => work::show(id).map(|()| true),
        Command::Apply { id } => work::apply(id).map(|()| true),
        Command::Break { id, max } => breaks::run::run(id, max),
        Command::Reject { id, why } => {
            work::decide(id, State::Rejected, why.as_deref()).map(|()| true)
        }
        Command::Retry { id } => work::decide(id, State::Queued, None).map(|()| true),
        Command::Cancel { id } => work::decide(id, State::Cancelled, None).map(|()| true),
        Command::Board => board(),
        Command::Web { port, show_token } => {
            service_run(services::WEB, None, false, || web(port, show_token))
        }
        Command::Usage { watch } => usage_cmd(watch),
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

/// Remembers this background program while it runs. An end somebody asked for is
/// forgotten; a program that ends by itself, also after an error, stays noted as
/// ended. A write error is printed and stops nothing.
fn service_run(
    kind: &str,
    worker: Option<&str>,
    watches: bool,
    run: impl FnOnce() -> Result<bool, String>,
) -> Result<bool, String> {
    let service = std::env::var_os("HOME").and_then(|home| {
        let pid = std::process::id();
        Some((
            settings::conyard_home(Path::new(&home)),
            services::Service {
                kind: kind.into(),
                worker: worker.map(str::to_string),
                pid,
                started: process::started(pid)?,
            },
        ))
    });
    let Some((home, service)) = service else {
        return run();
    };
    if let Err(e) = services::save(&home, service.clone()) {
        eprintln!("conyard: {e}");
    }
    let result = run();
    let done = if end_wanted(watches, work::stopping(), result.is_ok()) {
        services::forget(&home, &service)
    } else {
        services::note_ended(&home, &service)
    };
    if let Err(e) = done {
        eprintln!("conyard: {e}");
    }
    result
}

/// Whether the end of a background program is one somebody asked for: it was
/// stopped, or it does not watch and ended well.
fn end_wanted(watches: bool, stopped: bool, ok: bool) -> bool {
    stopped || (ok && !watches)
}

/// When the reader of stdout goes away, `println!` panics with a broken pipe
/// error. That is a quiet ending, not a bug to report; other panics still go
/// through the usual hook.
fn quiet_closed_pipe() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !is_broken_pipe(info.payload()) {
            previous(info);
        }
    }));
}

fn is_broken_pipe(payload: &(dyn std::any::Any + Send)) -> bool {
    if let Some(err) = payload.downcast_ref::<io::Error>() {
        return err.kind() == io::ErrorKind::BrokenPipe;
    }
    let text = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    text.contains("Broken pipe") || text.contains("os error 32")
}

#[tokio::main]
async fn usage_cmd(watch: bool) -> Result<bool, String> {
    usage::run(watch).await
}

/// `conyard board`: the live board, until `q`.
#[tokio::main]
async fn board() -> Result<bool, String> {
    // Drawing needs keys and a screen. In a pipe it would write signs nobody can read.
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("the board needs a terminal. `conyard list` prints the tasks.".into());
    }
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let home = settings::conyard_home(Path::new(&home));
    // Ended from outside, or with its window closed, the program would leave the terminal
    // without echo. So it hears of that and leaves the normal way.
    let ended = Arc::new(AtomicBool::new(false));
    for kind in [SignalKind::terminate(), SignalKind::hangup()] {
        let mut signals = signal(kind).map_err(|e| format!("cannot listen for signals: {e}"))?;
        let ended = ended.clone();
        tokio::spawn(async move {
            signals.recv().await;
            ended.store(true, Ordering::Relaxed);
            // When its window is gone, reading a key never returns, and the board would
            // run on unseen for ever. By now a living terminal is in order again.
            tokio::time::sleep(Duration::from_secs(1)).await;
            std::process::exit(0);
        });
    }
    tokio::task::spawn_blocking(move || {
        conyard_tui::app::run(&home, &|| ended.load(Ordering::Relaxed))
    })
    .await
    .map_err(|e| format!("the board ended with an error: {e}"))?
    .map(|()| true)
}

#[tokio::main]
async fn web(port: u16, show_token: bool) -> Result<bool, String> {
    let home = run::Place::find()?.conyard_home;
    let token = server::token(&home)?;
    println!("Conyard web on http://127.0.0.1:{port}");
    println!(
        "Login token is in {}",
        home.join(server::auth::TOKEN_FILE).display()
    );
    if show_token {
        println!("Login token: {token}");
    }
    server::start(&home, port).await?;
    Ok(true)
}

fn idea_queue() -> Result<Queue, String> {
    Queue::open(&run::Place::find()?.conyard_home)
}

fn idea_add(text: &str) -> Result<bool, String> {
    let id = idea_queue()?.add_idea(text)?;
    println!("{id}");
    Ok(true)
}

fn idea_done(id: i64) -> Result<bool, String> {
    idea_queue()?.change_idea_state(id, IdeaState::Done)?;
    println!("Idea #{id} done.");
    Ok(true)
}

fn ideas(all: bool) -> Result<bool, String> {
    let list: Vec<_> = idea_queue()?
        .list_ideas()?
        .into_iter()
        .filter(|i| all || i.state == IdeaState::Open)
        .collect();
    if list.is_empty() {
        println!(
            "{}",
            if all {
                "No ideas yet."
            } else {
                "No open ideas."
            }
        );
        return Ok(true);
    }
    if all {
        println!("{:>4}  {:<7}  IDEA", "ID", "STATE");
        for idea in list {
            println!(
                "{:>4}  {:<7}  {}",
                idea.id,
                idea.state.name(),
                first_line(&idea.text)
            );
        }
    } else {
        for idea in list {
            println!("{:>4}  {}", idea.id, first_line(&idea.text));
        }
    }
    Ok(true)
}

/// Without control characters, which could move the cursor or clear the screen.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    line.chars().filter(|c| !c.is_control()).collect()
}

fn health_cmd(all: bool) -> Result<bool, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let conyard_home = settings::conyard_home(Path::new(&home));
    let lines = engine_health::lines(&engine_health::gather(&conyard_home));
    println!("{}", health::text(&lines, all));
    Ok(health::ok(&lines))
}

fn status() -> Result<bool, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let conyard_home = settings::conyard_home(Path::new(&home));
    for line in up::status(&conyard_home) {
        println!("{line}");
    }
    Ok(true)
}

/// `conyard down`: ends every background program and waits for it.
fn down() -> Result<bool, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    let conyard_home = settings::conyard_home(Path::new(&home));
    let (lines, all_ended) = up::down(&conyard_home, process::started, up::interrupt, Instant::now);
    for line in lines {
        println!("{line}");
    }
    Ok(all_ended)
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

#[cfg(test)]
mod tests {
    use super::end_wanted;

    #[test]
    fn an_end_somebody_asked_for() {
        // watches, stopped, ok -> wanted
        let cases = [
            (true, true, true, true),
            (true, true, false, true),
            (true, false, true, false),
            (true, false, false, false),
            (false, true, true, true),
            (false, true, false, true),
            (false, false, true, true),
            (false, false, false, false),
        ];
        for (watches, stopped, ok, wanted) in cases {
            assert_eq!(
                end_wanted(watches, stopped, ok),
                wanted,
                "watches {watches}, stopped {stopped}, ok {ok}"
            );
        }
    }
}
