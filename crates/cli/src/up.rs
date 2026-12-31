//! Status of the background services: web, work and review.

use conyard_engine::{process, services};
use std::path::Path;

/// One line per running service, plus `not running` for a kind without one,
/// sorted by kind and worker.
pub fn lines(conyard_home: &Path, started: impl Fn(u32) -> Option<String>) -> Vec<String> {
    let alive = services::read(conyard_home, &started);
    let mut out: Vec<(String, String)> = alive
        .iter()
        .map(|s| {
            let name = match &s.worker {
                Some(w) => format!("{} {w}", s.kind),
                None => s.kind.clone(),
            };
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
