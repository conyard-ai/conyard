//! Status of the background services: the board (`web`) and the worker (`work`).

use conyard_engine::{process, services};
use std::path::Path;

const NAMES: [&str; 2] = ["web", "work"];

/// One line per background service, from the services remembered in `conyard_home`.
/// `started` answers when a process id began, or None when it is gone.
pub fn lines(conyard_home: &Path, started: impl Fn(u32) -> Option<String>) -> Vec<String> {
    let remembered = services::read(conyard_home);
    NAMES
        .iter()
        .map(|name| match remembered.iter().find(|s| s.name == *name) {
            Some(service) if services::running(service, &started) => {
                format!("{name}: running since {}", service.started)
            }
            _ => format!("{name}: not running"),
        })
        .collect()
}

/// The status lines for this machine, using the real process start times.
pub fn status(conyard_home: &Path) -> Vec<String> {
    lines(conyard_home, process::started)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str, pid: u32, started: &str) -> services::Service {
        services::Service {
            name: name.into(),
            pid,
            started: started.into(),
        }
    }

    #[test]
    fn nothing_remembered_says_not_running() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            lines(home.path(), |_| None),
            ["web: not running", "work: not running"]
        );
    }

    #[test]
    fn one_running_service_shows_since_when() {
        let home = tempfile::tempdir().unwrap();
        services::save(home.path(), service("web", 11, "Mon Dec 29 10:00:00 2026")).unwrap();
        let started = |pid| (pid == 11).then(|| "Mon Dec 29 10:00:00 2026".into());
        assert_eq!(
            lines(home.path(), started),
            [
                "web: running since Mon Dec 29 10:00:00 2026",
                "work: not running"
            ]
        );
    }

    #[test]
    fn a_remembered_process_that_is_gone_reads_as_not_running() {
        let home = tempfile::tempdir().unwrap();
        services::save(home.path(), service("work", 22, "Mon Dec 29 11:00:00 2026")).unwrap();
        assert_eq!(
            lines(home.path(), |_| None),
            ["web: not running", "work: not running"]
        );
        // A reused process id is not the same service.
        let reused = |pid| (pid == 22).then(|| "Mon Dec 29 12:00:00 2026".into());
        assert_eq!(
            lines(home.path(), reused),
            ["web: not running", "work: not running"]
        );
    }
}
