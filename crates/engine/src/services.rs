//! Which background processes of Conyard it started, in `services.json` of the Conyard home.
//! The start time is kept because process ids are reused (PLAN section 10).

use serde::{Deserialize, Serialize};
use std::{fs, path::Path, path::PathBuf};

const FILE: &str = "services.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub pid: u32,
    pub started: String,
}

fn file(conyard_home: &Path) -> PathBuf {
    conyard_home.join(FILE)
}

/// All remembered services, ordered by name. A missing or broken file counts as empty.
pub fn read(conyard_home: &Path) -> Vec<Service> {
    let Ok(text) = fs::read_to_string(file(conyard_home)) else {
        return vec![];
    };
    let Ok(services) = serde_json::from_str::<Vec<Service>>(&text) else {
        return vec![];
    };
    services
}

/// One service by name, or None when it is not remembered.
pub fn find(conyard_home: &Path, name: &str) -> Option<Service> {
    read(conyard_home).into_iter().find(|s| s.name == name)
}

/// Saves one service by name, replacing an earlier record of the same name.
/// The whole file is written to a temporary file and then renamed into place.
pub fn save(conyard_home: &Path, service: Service) -> Result<(), String> {
    let mut all: Vec<Service> = read(conyard_home)
        .into_iter()
        .filter(|s| s.name != service.name)
        .collect();
    all.push(service);
    all.sort_by(|a, b| a.name.cmp(&b.name));
    write(conyard_home, &all)
}

/// Forgets one service by name. Forgetting a name that is not there is fine.
pub fn forget(conyard_home: &Path, name: &str) -> Result<(), String> {
    let all: Vec<Service> = read(conyard_home)
        .into_iter()
        .filter(|s| s.name != name)
        .collect();
    write(conyard_home, &all)
}

/// True only when the process id exists and its start time is unchanged.
pub fn running(service: &Service, started_now: impl Fn(u32) -> Option<String>) -> bool {
    started_now(service.pid).is_some_and(|now| now == service.started)
}

fn write(conyard_home: &Path, services: &[Service]) -> Result<(), String> {
    let path = file(conyard_home);
    let text = serde_json::to_string_pretty(services).map_err(|e| e.to_string())?;
    let tmp = conyard_home.join(format!("{FILE}.new"));
    fs::create_dir_all(conyard_home)
        .and_then(|()| fs::write(&tmp, text))
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("cannot save {}: {e}", path.display())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str, pid: u32, started: &str) -> Service {
        Service {
            name: name.into(),
            pid,
            started: started.into(),
        }
    }

    #[test]
    fn save_and_read_by_name() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        assert!(read(path).is_empty());

        save(path, service("check", 11, "Mon Dec 29 10:00:00 2026")).unwrap();
        save(path, service("board", 22, "Mon Dec 29 11:00:00 2026")).unwrap();
        assert_eq!(
            read(path)
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["board", "check"]
        );
        assert_eq!(
            find(path, "check"),
            Some(service("check", 11, "Mon Dec 29 10:00:00 2026"))
        );

        // Saving the same name replaces the old record instead of adding a second one.
        save(path, service("check", 33, "Mon Dec 29 12:00:00 2026")).unwrap();
        assert_eq!(read(path).len(), 2);
        assert_eq!(find(path, "check").unwrap().pid, 33);
        assert!(!home.path().join("services.json.new").exists());
    }

    #[test]
    fn forget_leaves_the_other_services() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        save(path, service("check", 11, "start one")).unwrap();
        save(path, service("board", 22, "start two")).unwrap();

        forget(path, "check").unwrap();
        assert_eq!(find(path, "check"), None);
        assert_eq!(read(path), vec![service("board", 22, "start two")]);
        forget(path, "check").unwrap();
        forget(path, "board").unwrap();
        assert!(read(path).is_empty());
        assert_eq!(fs::read_to_string(path.join(FILE)).unwrap(), "[]");
    }

    #[test]
    fn a_reused_process_id_is_not_the_same_service() {
        let s = service("check", 11, "Mon Dec 29 10:00:00 2026");
        let now = |pid| (pid == 11).then(|| "Mon Dec 29 10:00:00 2026".into());
        assert!(running(&s, now));
        assert!(!running(&s, |_| None));
        assert!(!running(&s, |_| Some("Mon Dec 29 12:00:00 2026".into())));
    }

    #[test]
    fn a_broken_file_counts_as_empty() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        fs::write(path.join(FILE), "{not json").unwrap();
        assert!(read(path).is_empty());
        assert_eq!(find(path, "check"), None);

        save(path, service("check", 11, "start one")).unwrap();
        assert_eq!(read(path), vec![service("check", 11, "start one")]);
    }
}
