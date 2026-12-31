//! Status of the background services: web, work and review.

use conyard_engine::{process, services};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// How long `down` waits for all programs to end together.
const WAIT: Duration = Duration::from_secs(30);

/// What `conyard status` and `conyard down` call a program.
fn name_of(s: &services::Service) -> String {
    match &s.worker {
        Some(w) => format!("{} {w}", s.kind),
        None => s.kind.clone(),
    }
}

/// One line per running service, plus `not running` for a kind without one,
/// sorted by kind and worker.
pub fn lines(conyard_home: &Path, started: impl Fn(u32) -> Option<String>) -> Vec<String> {
    let alive = services::read(conyard_home, &started);
    let mut out: Vec<(String, String)> = alive
        .iter()
        .map(|s| {
            let name = name_of(s);
            (name.clone(), format!("{name}: running since {}", s.started))
        })
        .collect();
    for kind in services::KINDS {
        if !alive.iter().any(|s| s.kind == kind) {
            out.push((kind.into(), format!("{kind}: not running")));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|(_, l)| l).collect()
}

/// The status lines for this machine, using the real process start times.
pub fn status(conyard_home: &Path) -> Vec<String> {
    lines(conyard_home, process::started)
}

/// Sends one program one interrupt, and nothing else.
pub fn interrupt(pid: u32) {
    let _ = std::process::Command::new("/bin/kill")
        .args(["-INT", &pid.to_string()])
        .status();
}

/// Ends every running background program: one line for each and true when all
/// ended, or `Nothing is running.`. Each program is looked at once more right
/// before it gets one interrupt, so a process id that was given to another program
/// before that look gets none.
pub fn down(
    conyard_home: &Path,
    started: impl Fn(u32) -> Option<String>,
    send: impl Fn(u32),
    now: impl Fn() -> Instant,
) -> (Vec<String>, bool) {
    let alive = services::read(conyard_home, &started);
    if alive.is_empty() {
        return (vec!["Nothing is running.".into()], true);
    }
    let mut waiting: Vec<services::Service> = Vec::new();
    for s in &alive {
        if services::running(s, &started) {
            send(s.pid);
            waiting.push(s.clone());
        }
    }
    let deadline = now() + WAIT;
    while !waiting.is_empty() && now() < deadline {
        thread::sleep(Duration::from_millis(100));
        waiting.retain(|s| services::running(s, &started));
    }
    let out = alive
        .iter()
        .map(|s| {
            let name = name_of(s);
            if waiting.iter().any(|w| w.pid == s.pid) {
                format!("{name}: still running, it ends after its current step")
            } else {
                format!("{name}: ended")
            }
        })
        .collect();
    (out, waiting.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(kind: &str, worker: Option<&str>, pid: u32, started: &str) -> services::Service {
        services::Service {
            kind: kind.into(),
            worker: worker.map(str::to_string),
            pid,
            started: started.into(),
        }
    }

    #[test]
    fn nothing_remembered_says_not_running() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            status(home.path()),
            [
                "review: not running",
                "web: not running",
                "work: not running"
            ]
        );
    }

    #[test]
    fn one_running_service_shows_since_when() {
        let home = tempfile::tempdir().unwrap();
        services::save(
            home.path(),
            service(services::WEB, None, 11, "Mon Dec 29 10:00:00 2026"),
        )
        .unwrap();
        services::save(
            home.path(),
            service(
                services::WORK,
                Some("own-coder"),
                22,
                "Mon Dec 29 11:00:00 2026",
            ),
        )
        .unwrap();
        let started = |pid| match pid {
            11 => Some("Mon Dec 29 10:00:00 2026".into()),
            22 => Some("Mon Dec 29 11:00:00 2026".into()),
            _ => None,
        };
        assert_eq!(
            lines(home.path(), started),
            [
                "review: not running",
                "web: running since Mon Dec 29 10:00:00 2026",
                "work own-coder: running since Mon Dec 29 11:00:00 2026"
            ]
        );
    }

    #[test]
    fn a_process_id_that_was_reused_gets_no_signal() {
        let home = tempfile::tempdir().unwrap();
        services::save(
            home.path(),
            service(services::WEB, None, 11, "Mon Dec 29 10:00:00 2026"),
        )
        .unwrap();
        // The first look, from `read`, sees the program. The second one finds another
        // program in its place, so it gets no signal.
        let looked = std::cell::Cell::new(0);
        let started = |pid: u32| {
            looked.set(looked.get() + 1);
            (pid == 11).then(|| match looked.get() {
                1 => "Mon Dec 29 10:00:00 2026".into(),
                _ => "Mon Dec 29 12:00:00 2026".into(),
            })
        };
        let sent = std::cell::RefCell::new(Vec::new());
        let (lines, all_ended) = down(
            home.path(),
            started,
            |pid| sent.borrow_mut().push(pid),
            Instant::now,
        );
        assert!(sent.borrow().is_empty());
        assert_eq!(lines, ["web: ended"]);
        assert!(all_ended);
    }

    #[test]
    fn a_program_that_does_not_end_is_named() {
        let home = tempfile::tempdir().unwrap();
        services::save(
            home.path(),
            service(services::WORK, Some("own-coder"), 22, "start"),
        )
        .unwrap();
        // Each look at the clock is ten seconds later, so the wait is over at once.
        let ticks = std::cell::Cell::new(0u64);
        let now = || {
            ticks.set(ticks.get() + 1);
            Instant::now() + Duration::from_secs(10 * ticks.get())
        };
        let sent = std::cell::RefCell::new(Vec::new());
        let started = |pid: u32| (pid == 22).then(|| "start".to_string());
        let (lines, all_ended) = down(home.path(), started, |pid| sent.borrow_mut().push(pid), now);
        assert_eq!(*sent.borrow(), [22]);
        assert_eq!(
            lines,
            ["work own-coder: still running, it ends after its current step"]
        );
        assert!(!all_ended);
    }

    #[test]
    fn a_remembered_process_that_is_gone_reads_as_not_running() {
        let home = tempfile::tempdir().unwrap();
        services::save(
            home.path(),
            service(services::WEB, None, 11, "Mon Dec 29 10:00:00 2026"),
        )
        .unwrap();
        let not_running = [
            "review: not running",
            "web: not running",
            "work: not running",
        ];
        assert_eq!(lines(home.path(), |_| None), not_running);
        let reused = |pid| (pid == 11).then(|| "Mon Dec 29 12:00:00 2026".into());
        assert_eq!(lines(home.path(), reused), not_running);
    }
}
