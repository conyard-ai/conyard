//! Sessions that outlive a restart of the board (#176).
//!
//! The file holds one line for each session: when it ends, and a fingerprint of the login
//! token, the session id and that time. Without the token nobody can turn a line into a
//! session, add one or make one last longer, and a new token ends them all.

use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub const FILE: &str = "web-sessions";
/// How long a login counts, in seconds. The cookie gets the same time.
pub const LIFETIME: u64 = 12 * 3600;

pub struct Sessions {
    path: PathBuf,
}

/// One line: the unix second when the session ends, and its fingerprint.
type Line = (u64, String);

impl Sessions {
    pub fn new(home: &Path) -> Self {
        Self {
            path: home.join(FILE),
        }
    }

    pub fn add(&self, token: &str, id: &str, now: u64) -> io::Result<()> {
        let until = now + LIFETIME;
        self.change(now, |lines| {
            lines.push((until, fingerprint(token, id, until)));
        })
    }

    /// The file is asked each time, so a logout counts for every board at once.
    pub fn has(&self, token: &str, id: &str, now: u64) -> bool {
        if !is_id(id) {
            return false;
        }
        let read = || -> io::Result<String> {
            let mut file = File::open(&self.path)?;
            file.lock_shared()?;
            let mut text = String::new();
            file.read_to_string(&mut text)?;
            Ok(text)
        };
        read().is_ok_and(|text| {
            parse(&text)
                .iter()
                .any(|line| alive(line, now) && line.1 == fingerprint(token, id, line.0))
        })
    }

    pub fn remove(&self, token: &str, id: &str, now: u64) -> io::Result<()> {
        self.change(now, |lines| {
            lines.retain(|(until, print)| *print != fingerprint(token, id, *until));
        })
    }

    /// Reads, changes and writes under one lock. Ended and damaged lines fall away.
    fn change(&self, now: u64, edit: impl FnOnce(&mut Vec<Line>)) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&self.path)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.lock()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let mut lines = parse(&String::from_utf8_lossy(&bytes));
        lines.retain(|line| alive(line, now));
        edit(&mut lines);
        let mut text = String::new();
        for (until, print) in lines {
            let _ = writeln!(text, "{until} {print}");
        }
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(text.as_bytes())
    }
}

/// An end too far away means that the clock was set back, so it does not count either.
fn alive((until, _): &Line, now: u64) -> bool {
    *until > now && *until <= now + LIFETIME
}

fn parse(text: &str) -> Vec<Line> {
    text.lines()
        .filter_map(|line| {
            let (until, print) = line.split_once(' ')?;
            Some((until.parse().ok()?, print.to_string()))
        })
        .collect()
}

fn is_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Every part has a fixed length, so two different sessions never give the same text.
fn fingerprint(token: &str, id: &str, until: u64) -> String {
    let sum = Sha256::digest(format!("{token}{id}{until:020}"));
    super::auth::hex(&sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn id(c: &str) -> String {
        c.repeat(64)
    }

    #[test]
    fn the_file_is_private_and_useless_without_the_token() {
        let home = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(home.path());
        let (token, one) = (id("a"), id("1"));
        sessions.add(&token, &one, NOW).unwrap();
        assert!(sessions.has(&token, &one, NOW));

        let path = home.path().join(FILE);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&one) && !text.contains(&token), "{text}");
        let print = text.split_whitespace().nth(1).unwrap();
        assert!(!sessions.has(&token, print, NOW));
        assert!(!sessions.has(&id("b"), &one, NOW), "a new token ends it");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_later_end_written_by_hand_does_not_count() {
        let home = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(home.path());
        let (token, one) = (id("a"), id("1"));
        sessions.add(&token, &one, NOW).unwrap();
        let path = home.path().join(FILE);
        let text = fs::read_to_string(&path).unwrap();
        let end = NOW + LIFETIME;
        fs::write(
            &path,
            text.replace(&end.to_string(), &(end + 60).to_string()),
        )
        .unwrap();
        assert!(!sessions.has(&token, &one, NOW + 100));
        assert!(!sessions.has(&token, &one, end + 30));
    }

    #[test]
    fn a_damaged_file_only_asks_for_a_new_login() {
        let home = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(home.path());
        let (token, one, two) = (id("a"), id("1"), id("2"));
        fs::write(home.path().join(FILE), b"\xff\xfe nonsense\n12\n\n").unwrap();
        assert!(!sessions.has(&token, &one, NOW));
        sessions.add(&token, &one, NOW).unwrap();
        sessions.add(&token, &two, NOW + 5).unwrap();
        assert!(sessions.has(&token, &one, NOW + 5));

        sessions.remove(&token, &one, NOW + 5).unwrap();
        assert!(!sessions.has(&token, &one, NOW + 5));
        assert!(sessions.has(&token, &two, NOW + 5));
        assert!(!sessions.has(&token, "", NOW) && !sessions.has(&token, "é", NOW));
    }

    #[test]
    fn a_clock_set_back_does_not_lengthen_a_session() {
        let home = tempfile::tempdir().unwrap();
        let sessions = Sessions::new(home.path());
        let (token, one) = (id("a"), id("1"));
        sessions.add(&token, &one, NOW).unwrap();
        assert!(!sessions.has(&token, &one, NOW - 1));
        assert!(!sessions.has(&token, &one, NOW + LIFETIME));
    }
}
