//! Which background programs of Conyard are running, one file per program in
//! `services/` of the Conyard home, named by its process id (PLAN section 10).
//! The start time is kept because process ids are reused. A program that is gone
//! is renamed to `PID-START.ended` to remember an end nobody wanted; `forget` removes
//! the file for an end somebody asked for.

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

/// The file of a program that ended without anybody asking for it. The start time is part of
/// the name, so a reused process id never replaces the note of an older program.
fn ended_file(conyard_home: &Path, service: &Service) -> PathBuf {
    let started: String = (service.started.chars())
        .filter(char::is_ascii_alphanumeric)
        .collect();
    dir(conyard_home).join(format!("{}-{started}.ended", service.pid))
}

/// All readable records of programs that ended on their own.
fn ended_services(conyard_home: &Path) -> Vec<Service> {
    let Ok(entries) = fs::read_dir(dir(conyard_home)) else {
        return vec![];
    };
    entries
        .flatten()
        .filter(|e| (e.file_name().to_str()).is_some_and(|name| name.ends_with(".ended")))
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .filter_map(|text| serde_json::from_str::<Service>(&text).ok())
        .collect()
}

/// Ends nobody asked for, one for each kind and worker, sorted like `read`.
/// A broken file is skipped.
pub fn ended(conyard_home: &Path) -> Vec<Service> {
    let mut all = ended_services(conyard_home);
    all.sort_by(|a, b| (&a.kind, &a.worker, a.pid).cmp(&(&b.kind, &b.worker, b.pid)));
    all.dedup_by(|a, b| a.kind.eq(&b.kind) && a.worker.eq(&b.worker));
    all
}

/// All running services, sorted by kind and worker. Files of programs that
/// are gone are renamed to `PID-START.ended`; a broken file is skipped.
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
            let _ = fs::rename(&path, ended_file(conyard_home, &service));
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
        })?;
    for s in ended_services(conyard_home) {
        if s.kind == service.kind && s.worker == service.worker {
            let _ = fs::remove_file(ended_file(conyard_home, &s));
        }
    }
    Ok(())
}

/// Remembers one program as ended without anybody asking for it, leaving a file
/// of a reused process id alone.
pub fn note_ended(conyard_home: &Path, service: &Service) -> Result<(), String> {
    let path = file(conyard_home, service.pid);
    let current = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Service>(&text).ok());
    if !current
        .as_ref()
        .is_some_and(|s| s.started == service.started)
    {
        return Ok(());
    }
    let ended = ended_file(conyard_home, service);
    fs::rename(&path, &ended).map_err(|e| format!("cannot note ended {}: {e}", ended.display()))
}

/// Forgets the running program itself, for an end that leaves no time for more.
pub(crate) fn forget_self(conyard_home: &Path) {
    let _ = fs::remove_file(file(conyard_home, std::process::id()));
}

/// Forgets one service, leaving a file of a reused process id alone.
pub fn forget(conyard_home: &Path, service: &Service) -> Result<(), String> {
    // Its own note goes in any case, also when its process id belongs to another program now.
    let _ = fs::remove_file(ended_file(conyard_home, service));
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

    #[test]
    fn a_gone_program_is_remembered_as_ended() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let s = service(WORK, Some("own-coder"), 11, "start one");
        save(path, s.clone()).unwrap();
        assert_eq!(read(path, now(&[(11, "start one")])), vec![s.clone()]);
        assert!(read(path, |_| None).is_empty());
        fs::write(dir(path).join("99-x.ended"), "{not json").unwrap();
        assert_eq!(ended(path), vec![s.clone()]);
        assert!(!file(path, 11).exists() && ended_file(path, &s).exists());
    }

    #[test]
    fn saving_again_clears_the_same_kind_and_worker_only() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let work = service(WORK, Some("own-coder"), 11, "start one");
        let other = service(WORK, Some("other-coder"), 22, "start two");
        save(path, work.clone()).unwrap();
        save(path, other.clone()).unwrap();
        note_ended(path, &work).unwrap();
        note_ended(path, &other).unwrap();
        save(path, service(WORK, Some("own-coder"), 33, "start three")).unwrap();
        assert_eq!(ended(path), vec![other]);
    }

    #[test]
    fn forget_leaves_no_ended_record() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let s = service(WEB, None, 11, "start one");
        save(path, s.clone()).unwrap();
        forget(path, &s).unwrap();
        assert!(ended(path).is_empty());
        save(path, s.clone()).unwrap();
        note_ended(path, &s).unwrap();
        forget(path, &s).unwrap();
        assert!(ended(path).is_empty());
        assert_eq!(fs::read_dir(dir(path)).unwrap().count(), 0);
    }

    #[test]
    fn a_reused_process_id_keeps_the_note_of_the_older_program() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let old = service(WEB, None, 11, "start one");
        let new = service(WORK, None, 11, "start two");
        save(path, old.clone()).unwrap();
        note_ended(path, &old).unwrap();
        save(path, new.clone()).unwrap();
        assert!(read(path, |_| None).is_empty());
        assert_eq!(ended(path), vec![old.clone(), new.clone()]);
        forget(path, &new).unwrap();
        assert_eq!(ended(path), vec![old.clone()]);
        save(path, new.clone()).unwrap();
        forget(path, &old).unwrap();
        assert!(ended(path).is_empty());
        assert!(file(path, 11).exists(), "the program of now keeps its file");
    }

    #[test]
    fn note_ended_leaves_a_reused_process_id_alone() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let old = service(WEB, None, 11, "start one");
        save(path, old.clone()).unwrap();
        save(path, service(WORK, None, 11, "start two")).unwrap();
        note_ended(path, &old).unwrap();
        assert!(ended(path).is_empty());
        assert_eq!(
            read(path, now(&[(11, "start two")])),
            vec![service(WORK, None, 11, "start two")]
        );
    }
}
