//! One attempt at one task, from the untouched code to a verdict.

use crate::{
    check::{self, Report},
    intake::{Contract, TaskKind},
    lock::{self, Lock},
    login,
    project::{Config, Project, TestFormat},
    queue::{Claim, State},
    runner::{self, LocalProvider, OpenCode, Progress, Stop},
    settings::{self, Cli, Settings, Worker},
    verify::{Accepted, Verdict, Verifier},
    workspace::Workspace,
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The folders and settings every command needs.
pub struct Place {
    pub home: PathBuf,
    pub conyard_home: PathBuf,
    pub settings: Settings,
}

impl Place {
    pub fn find() -> Result<Self, String> {
        let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?);
        let home = home.canonicalize().map_err(|e| e.to_string())?;
        let conyard_home = settings::conyard_home(&home);
        fs::create_dir_all(&conyard_home)
            .and_then(|()| fs::set_permissions(&conyard_home, fs::Permissions::from_mode(0o700)))
            .map_err(|e| format!("cannot use {}: {e}", conyard_home.display()))?;
        let settings = Settings::load(&conyard_home)?;
        Ok(Place {
            home,
            conyard_home,
            settings,
        })
    }

    /// The named worker, or the first one that can run tasks. Never swaps silently.
    pub fn worker(&self, name: Option<&str>) -> Result<&Worker, String> {
        let able = |w: &Worker| w.cli == Cli::Opencode;
        // A machine of the user costs nothing, but it may be off. Then the next one works.
        let awake = |w: &Worker| !w.local || self.local_answers(w);
        match name {
            Some(name) => {
                let worker = self.settings.approved(name)?;
                if !able(worker) {
                    return Err(format!("{} cannot run tasks yet", worker.name));
                }
                if !awake(worker) {
                    return Err(format!("{} does not answer. Is it running?", worker.name));
                }
                Ok(worker)
            }
            None => self
                .settings
                .workers
                .iter()
                .find(|w| able(w) && awake(w))
                .ok_or_else(|| {
                    "no approved model can work now. Choose one with `conyard setup`".into()
                }),
        }
    }

    fn local_answers(&self, worker: &Worker) -> bool {
        LocalProvider::read(&self.home, &worker.model).is_ok_and(|p| p.answers(&self.home))
    }

    pub fn run_dir(&self, task: i64, n: i64) -> PathBuf {
        let runs = self.conyard_home.join("runs");
        runs.join(task.to_string()).join(n.to_string())
    }

    pub fn work_dir(&self, task: i64, n: i64) -> PathBuf {
        let work = self.conyard_home.join("work");
        work.join(task.to_string()).join(n.to_string())
    }

    pub fn locks_hold(&self) -> Result<(), String> {
        locks_hold(&self.home, &self.conyard_home, &new_id())
    }
}

/// Why an attempt ended without a proven result.
pub enum Halt {
    /// One plain reason or question for the user.
    Ask(String),
    /// Conyard is stopping, or the task was cancelled.
    Told,
}

pub struct Done {
    pub outcome: Result<Accepted, Halt>,
    pub progress: Progress,
}

/// Runs one attempt. An error means Conyard itself failed.
pub fn execute(
    place: &Place,
    project: &Project,
    claim: &Claim,
    worker: &Worker,
    step: &dyn Fn(State) -> Result<(), String>,
    told_to_stop: &(dyn Fn() -> bool + Sync),
) -> Result<Done, String> {
    let start = Instant::now();
    let contract = &claim.task.contract;
    let run_dir = place.run_dir(claim.task.id, claim.n);
    fs::create_dir_all(&run_dir).map_err(|e| format!("cannot create the run folder: {e}"))?;
    println!("Task {}: {}", claim.task.id, contract.goal);
    if contract.hard {
        println!("Note: this task is marked hard, and choosing Opus for it comes in M3.");
    }
    let ws = Workspace::new(
        &place.work_dir(claim.task.id, claim.n),
        &project.root,
        &project.main_ref,
        &project.base_sha,
    )?;
    if worker.local {
        // In the CLI's private folder, so its login never lies between the project's files.
        let config = ws.private.join("config/opencode");
        let providers = LocalProvider::read(&place.home, &worker.model)?.config();
        let text = json!({ "providers": providers }).to_string();
        fs::create_dir_all(&config)
            .and_then(|()| fs::write(config.join("opencode.json"), text))
            .map_err(|e| format!("cannot set up the local model: {e}"))?;
    }
    let mut progress = Progress::default();
    let outcome = attempt(
        &Job {
            ws: &ws,
            home: &place.home,
            config: &project.config,
            contract,
            run_dir: &run_dir,
            program: match &worker.program {
                Some(p) => p
                    .canonicalize()
                    .map_err(|e| format!("{}: {e}", p.display()))?,
                None => runner::find_program("opencode")?,
            },
            model: &worker.model,
            local: worker.local,
            time_limit: Duration::from_secs(worker.time_limit_s),
            silence: Duration::from_secs(worker.silence_s),
            step,
            told_to_stop,
        },
        &mut progress,
    )?;
    let reason = match &outcome {
        Ok(_) => None,
        Err(Halt::Ask(why)) => Some(why.as_str()),
        Err(Halt::Told) => Some("stopped"),
    };
    let result = json!({
        "task": claim.task.id,
        "attempt": claim.n,
        "project": project.root,
        "base": project.base_sha,
        "worker": worker.name,
        "model": worker.model,
        "verified": reason.is_none(),
        "reason": reason,
        "flags": outcome.as_ref().map(|a| a.flags.clone()).unwrap_or_default(),
        "tokens_in": progress.tokens_in,
        "tokens_out": progress.tokens_out,
        "unknown_events": progress.unknown_events,
        "seconds": start.elapsed().as_secs(),
    });
    fs::write(run_dir.join("result.json"), format!("{result:#}\n"))
        .map_err(|e| format!("cannot save the result: {e}"))?;
    match &outcome {
        Ok(accepted) => print_accepted(accepted, &run_dir.join(PATCH), claim.task.id),
        Err(Halt::Ask(reason)) => println!("\nNEEDS YOU: {reason}"),
        Err(Halt::Told) => println!("\nStopped."),
    }
    println!(
        "\n{} · {} s · {} tokens in, {} out · {}",
        worker.name,
        start.elapsed().as_secs(),
        progress.tokens_in,
        progress.tokens_out,
        run_dir.display()
    );
    Ok(Done { outcome, progress })
}

pub const PATCH: &str = "changes.patch";

/// Runs a project's checks on a clean copy of its main branch, without an agent.
pub fn check(dir: &Path) -> Result<bool, String> {
    let place = Place::find()?;
    let project = open_enabled(dir, &place.conyard_home)?;
    place.locks_hold()?;
    let work = place.conyard_home.join("work").join(new_id()).join("1");
    let ws = Workspace::new(&work, &project.root, &project.main_ref, &project.base_sha)?;
    let files = ws.fresh(None)?;
    let report = check::run(
        &project.config,
        &place.home,
        &files,
        &ws.root.join("check-tmp"),
    )?;
    println!("{}", report.output.trim_end());
    let passed = report
        .tests
        .values()
        .filter(|s| **s == check::Status::Pass)
        .count();
    let verdict = if report.passed { "OK" } else { "FAILED" };
    println!("\n{verdict}: {passed} tests pass, {} s.", report.ms / 1000);
    Ok(report.passed)
}

pub fn open_enabled(dir: &Path, conyard_home: &Path) -> Result<Project, String> {
    let project = Project::open(dir)?;
    if !project.is_enabled(conyard_home)? {
        return Err(format!(
            "this project is new or its {} changed. Run `conyard enable` to see and approve its checks",
            crate::project::FILE
        ));
    }
    Ok(project)
}

struct Job<'a> {
    ws: &'a Workspace,
    home: &'a Path,
    config: &'a Config,
    contract: &'a Contract,
    run_dir: &'a Path,
    program: PathBuf,
    model: &'a str,
    local: bool,
    time_limit: Duration,
    silence: Duration,
    step: &'a dyn Fn(State) -> Result<(), String>,
    told_to_stop: &'a (dyn Fn() -> bool + Sync),
}

/// The outer error is Conyard's own; the inner one is why there is no result.
fn attempt(job: &Job, progress: &mut Progress) -> Result<Result<Accepted, Halt>, String> {
    let ask = |why: String| Ok(Err(Halt::Ask(why)));
    let baseline = baseline(job)?;
    if !baseline.passed {
        return ask(format!(
            "the checks already fail before any change, so nothing was started.\n{}",
            check::tail(&baseline.output, 1500)
        ));
    }
    if baseline.tests.is_empty() && job.config.test_format != TestFormat::None {
        return ask("no test names could be read. unittest and pytest need -v in the check".into());
    }
    println!(
        "Checks pass on the untouched code ({} tests).",
        baseline.tests.len()
    );

    // In the agent's private folder, the one place both sides can reach in every lock.
    let socket = job.ws.private.join("s");
    let mut env = runner::private_env(&job.ws.private)?;
    if !job.local {
        // Twice the time, because a rejected result gets a second turn.
        login::lend(
            &job.program,
            job.model,
            &env,
            &job.ws.private,
            job.time_limit * 2,
        )?;
    }
    let search = job.home.join(".local/share/opencode/bin/rg");
    if search.exists() {
        // Otherwise OpenCode would download it again for every attempt.
        env.push(("OPENCODE_RIPGREP_PATH", search));
    }
    env.push(check::socket_env(&socket));
    // The agent's one command is this same program under another name.
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    fs::copy(me, job.ws.bin.join(check::NAME)).map_err(|e| e.to_string())?;
    let mut path = job.ws.bin.clone().into_os_string();
    path.push(":/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin");
    env.push(("PATH", path.into()));
    let agent = OpenCode {
        program: job.program.clone(),
        model: job.model.to_string(),
        lock: Lock {
            kind: lock::Kind::Agent,
            home: job.home.into(),
            work: job.ws.files.clone(),
            tmp: job.ws.private.clone(),
            bin: job.ws.bin.clone(),
            program: job.program.clone(),
        },
        time_limit: job.time_limit,
        silence: job.silence,
        env,
        log_dir: job.run_dir.into(),
        told_to_stop: job.told_to_stop,
    };
    let verifier = Verifier {
        ws: job.ws,
        config: job.config,
        contract: job.contract,
        home: job.home,
        baseline: &baseline,
        run_dir: job.run_dir,
    };
    let config = runner::opencode_config(job.model);
    // Checks run on a copy, so what they write never lands in the result.
    let answer = || {
        let copy = job.ws.snapshot("asked")?;
        check::run(job.config, job.home, &copy, &job.ws.root.join("asked-tmp"))
    };

    let mut prompt = first_prompt(job)?;
    let mut last = String::new();
    for turn in 0..2 {
        if turn > 0 {
            (job.step)(State::Running)?;
        }
        job.ws.install_agent_config(&config)?;
        println!("{} is working (turn {}).", job.model, turn + 1);
        let stop = check::serve(&socket, answer, || {
            if turn == 0 {
                agent.start(&prompt, progress)
            } else {
                agent.resume(&prompt, progress)
            }
        })??;
        if stop != Stop::Finished {
            // Unfinished work is kept, but never offered as a result.
            let _ = job.ws.collect(&verifier.patch());
            return if stop == Stop::Told {
                Ok(Err(Halt::Told))
            } else {
                ask(stop.reason())
            };
        }
        (job.step)(State::Checking)?;
        match verifier.verify()? {
            Verdict::Accepted(accepted) => return Ok(Ok(accepted)),
            Verdict::Rejected(reason, output) => {
                println!("Rejected: {reason}.");
                prompt = format!(
                    "Your result was rejected: {reason}.\n{}\nFix this in the same files. The rules \
                     from the first message still apply.",
                    check::tail(&output, 6000)
                );
                last = reason;
                if (job.told_to_stop)() {
                    return Ok(Err(Halt::Told));
                }
            }
        }
        if progress.session.is_none() {
            break;
        }
    }
    let said = check::tail(progress.answer.trim(), 600);
    ask(format!(
        "{last}\nThe agent's last words, not checked: {said}"
    ))
}

fn baseline(job: &Job) -> Result<Report, String> {
    let files = job.ws.fresh(None)?;
    let tmp = job.ws.root.join("check-tmp");
    let report = check::run(job.config, job.home, &files, &tmp)?;
    let _ = fs::write(job.run_dir.join("check-baseline.log"), &report.output);
    Ok(report)
}

fn first_prompt(job: &Job) -> Result<String, String> {
    let c = job.contract;
    let mut text = format!("Goal: {}\nDone when: {}\n", c.goal, c.done_when);
    text += &format!("You may change only: {}\n", c.paths.join(", "));
    if !c.not.is_empty() {
        text += &format!("Leave alone: {}\n", c.not.join("; "));
    }
    if !job.config.tests.is_empty() {
        text += &format!(
            "New test files belong in: {}\n",
            job.config.tests.join(", ")
        );
    }
    if c.bug {
        text += "This is a bug fix. Add a new test, in a new test file, that fails on the old code \
                 and passes on the fixed code.\n";
    }
    if c.kind == TaskKind::Tests {
        text += "The new tests must fail when the behaviour above is broken.\n";
    }
    text += &format!(
        "\nHow to work here:\n\
         - You are in the project folder. Use relative paths and edit files directly. Do not use git.\n\
         - The only shell command is `{}`, without arguments. It runs the project's checks. Run it \
         after your edits and fix what fails.\n\
         - If a command is denied, do not try it again.\n\
         - Never edit, delete or skip an existing test. If one looks wrong, leave it, stop and say why.\n\
         - End with a short answer: what you changed and anything that is not certain.\n",
        check::NAME
    );
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let path = job.ws.files.join(name);
        // A link could point at a file the agent may not see.
        let plain = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        if plain && let Ok(rules) = fs::read_to_string(&path) {
            let rules: String = rules.chars().take(8000).collect();
            text += &format!("\nProject rules from {name}:\n{rules}\n");
        }
    }
    Ok(text)
}

fn locks_hold(home: &Path, conyard_home: &Path, id: &str) -> Result<(), String> {
    let test = |kind: lock::Kind| {
        let name = kind.name().replace(' ', "-");
        let dir = conyard_home.join("work").join(id).join(name);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let result = lock::self_test(kind, home, &dir);
        let _ = fs::remove_dir_all(&dir);
        result.map_err(|w| format!("the {} does not hold: {}", kind.name(), w.join("; ")))
    };
    thread::scope(|s| {
        let agent = s.spawn(|| test(lock::Kind::Agent));
        let check = test(lock::Kind::Check);
        agent
            .join()
            .unwrap_or_else(|_| Err("the lock test crashed".into()))
            .and(check)
    })
}

fn new_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}-{}", now.as_secs(), std::process::id())
}

/// The process id in a `<seconds>-<pid>` name made by `new_id`, or None for any other name.
pub fn work_id_pid(name: &str) -> Option<u32> {
    let (seconds, pid) = name.split_once('-')?;
    let seconds: u64 = seconds.parse().ok()?;
    let pid: u32 = pid.parse().ok()?;
    (format!("{seconds}-{pid}") == name).then_some(pid)
}

fn print_accepted(a: &Accepted, patch: &Path, id: i64) {
    let diff = fs::read(patch).unwrap_or_default();
    println!("\n{}", String::from_utf8_lossy(&diff).trim_end());
    println!(
        "\nVERIFIED: {} files changed, {} tests pass, checks took {} ms.",
        a.changes.len(),
        a.report
            .tests
            .values()
            .filter(|s| **s == check::Status::Pass)
            .count(),
        a.report.ms
    );
    for flag in &a.flags {
        println!("Look closer: {flag}.");
    }
    println!("To put it in your project: conyard apply {id}");
}
