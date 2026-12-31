//! Which background programs of Conyard are running, one file per program in
//! `services/` of the Conyard home, named by its process id (PLAN section 10).
//! The start time is kept because process ids are reused.

use serde::{Deserialize, Serialize};
use std::{fs, path::Path, path::PathBuf};

const DIR: &str = "services";
pub const WEB: &str = "web";
pub const WORK: &str = "work";
pub const REVIEW: &str = "review";
pub const KINDS: [&str; 3] = [WEB, WORK, REVIEW];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub kind: String,
    pub worker: Option<String>,
    pub pid: u32,
    pub started: String,
}

fn dir(conyard_home: &Path) -> PathBuf {
    conyard_home.join(DIR)
}

/// The file of one program. It is written once, when the program starts.
pub(crate) fn file(conyard_home: &Path, pid: u32) -> PathBuf {
    dir(conyard_home).join(pid.to_string())
}

/// All running services, sorted by kind and worker. Files of programs that
/// are gone are removed; a broken file is skipped.
pub fn read(conyard_home: &Path, started: impl Fn(u32) -> Option<String>) -> Vec<Service> {
    let Ok(entries) = fs::read_dir(dir(conyard_home)) else {
        return vec![];
    };
    let mut all = Vec::new();
    for entry in entries.flatten() {
        // A file that is still being written has another name and is no program yet.
        if (entry.file_name().to_str()).is_none_or(|name| name.parse::<u32>().is_err()) {
            continue;
        }
        let path = entry.path();
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(service) = serde_json::from_str::<Service>(&text) else {
            continue;
        };
        if running(&service, &started) {
            all.push(service);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
    all.sort_by(|a, b| (&a.kind, &a.worker, a.pid).cmp(&(&b.kind, &b.worker, b.pid)));
    all
}

/// Saves one service in its own file, so programs starting at the same moment
/// do not overwrite each other.
pub fn save(conyard_home: &Path, service: Service) -> Result<(), String> {
    let path = file(conyard_home, service.pid);
    let text = serde_json::to_string_pretty(&service).map_err(|e| e.to_string())?;
    let tmp = dir(conyard_home).join(format!(".{}.new", service.pid));
    fs::create_dir_all(dir(conyard_home))
        .and_then(|()| fs::write(&tmp, text))
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("cannot save {}: {e}", path.display())
        })
}

/// Forgets one service, leaving a file of a reused process id alone.
pub fn forget(conyard_home: &Path, service: &Service) -> Result<(), String> {
    let path = file(conyard_home, service.pid);
    let current = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Service>(&text).ok());
    if current
        .as_ref()
        .is_some_and(|s| s.started != service.started)
    {
        return Ok(());
    }
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!("cannot forget {}: {e}", path.display()));
    }
    Ok(())
}

/// True only when the process id exists and its start time is unchanged.
pub fn running(service: &Service, started_now: impl Fn(u32) -> Option<String>) -> bool {
    started_now(service.pid).is_some_and(|now| now == service.started)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(kind: &str, worker: Option<&str>, pid: u32, started: &str) -> Service {
        Service {
            kind: kind.into(),
            worker: worker.map(str::to_string),
            pid,
            started: started.into(),
        }
    }

    fn now<'a>(map: &'a [(u32, &'a str)]) -> impl Fn(u32) -> Option<String> + 'a {
        move |pid| {
            map.iter()
                .find(|(p, _)| *p == pid)
                .map(|(_, s)| (*s).into())
        }
    }

    #[test]
    fn save_and_read_by_name() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        assert!(read(path, |_| None).is_empty());
        let web = service(WEB, None, 11, "start one");
        let work = service(WORK, Some("own-coder"), 22, "start two");
        save(path, web.clone()).unwrap();
        save(path, work.clone()).unwrap();
        assert_eq!(
            read(path, now(&[(11, "start one"), (22, "start two")])),
            vec![web.clone(), work.clone()]
        );
        assert!(!dir(path).join(".22.new").exists());
        fs::copy(file(path, 22), dir(path).join(".22.new")).unwrap();
        let both = now(&[(11, "start one"), (22, "start two")]);
        assert_eq!(read(path, both).len(), 2, "a half-written file counts once");
        fs::remove_file(dir(path).join(".22.new")).unwrap();
        // Same pid replaces the old record instead of adding another file.
        save(path, service(WORK, None, 22, "start three")).unwrap();
        assert_eq!(
            read(path, now(&[(11, "start one"), (22, "start three")])).len(),
            2
        );
        assert_eq!(fs::read_dir(dir(path)).unwrap().count(), 2);
    }

    #[test]
    fn forget_leaves_the_other_services() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let check = service(WEB, None, 11, "start one");
        let board = service(WORK, None, 22, "start two");
        save(path, check.clone()).unwrap();
        save(path, board.clone()).unwrap();
        forget(path, &check).unwrap();
        // Looked at before `read`, which would clean up as well.
        assert!(!file(path, 11).exists() && file(path, 22).exists());
        assert_eq!(read(path, now(&[(22, "start two")])), vec![board.clone()]);
        forget(path, &check).unwrap();
        forget(path, &board).unwrap();
        assert!(read(path, |_| None).is_empty());
        assert_eq!(fs::read_dir(dir(path)).unwrap().count(), 0);
    }

    #[test]
    fn a_reused_process_id_is_not_the_same_service() {
        let s = service(WEB, None, 11, "Mon Dec 29 10:00:00 2026");
        let now = |pid| (pid == 11).then(|| "Mon Dec 29 10:00:00 2026".into());
        assert!(running(&s, now));
        assert!(!running(&s, |_| None));
        assert!(!running(&s, |_| Some("Mon Dec 29 12:00:00 2026".into())));
    }

    #[test]
    fn a_broken_file_counts_as_empty() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        fs::create_dir_all(dir(path)).unwrap();
        fs::write(file(path, 11), "{not json").unwrap();
        assert!(read(path, |_| Some("start one".into())).is_empty());

        let s = service(WEB, None, 11, "start one");
        save(path, s.clone()).unwrap();
        assert_eq!(read(path, now(&[(11, "start one")])), vec![s.clone()]);
        // A gone process or a reused process id is removed when read.
        assert!(read(path, now(&[(11, "start two")])).is_empty());
        assert!(!file(path, 11).exists());
        save(path, s.clone()).unwrap();
        save(path, service(WORK, None, 11, "start two")).unwrap();
        forget(path, &s).unwrap();
        assert_eq!(
            read(path, now(&[(11, "start two")])),
            vec![service(WORK, None, 11, "start two")]
        );
    }
}
