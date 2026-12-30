//! Reads only the new complete lines of a growing log file.

use std::{
    fs::File,
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::PathBuf,
};

/// A line longer than this is given out in parts, so a file without line ends fills no memory.
/// Where such a line is cut, one character or its line end can be damaged.
const MAX_LINE: usize = 1024 * 1024;

/// Follows one growing file from a remembered byte position. The file may only grow or start
/// again: one that was replaced by a longer one cannot be told from one that grew.
#[derive(Debug, Clone)]
pub struct Tail {
    path: PathBuf,
    at: u64,
    pending: Vec<u8>,
}

impl Tail {
    /// Starts at the beginning of `path`; nothing is opened yet.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            at: 0,
            pending: Vec::new(),
        }
    }

    /// Returns complete lines added since the last call, without line ends.
    /// A trailing line without `\n` waits in memory for the next call. At most
    /// `max_bytes` are read from the file now. A missing file is not an error,
    /// and a file shorter than the remembered position is read from the start.
    pub fn read(&mut self, max_bytes: usize) -> Vec<String> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(e) => {
                // Only a file that is gone starts again. After any other error it goes on.
                if e.kind() == ErrorKind::NotFound {
                    self.at = 0;
                    self.pending.clear();
                }
                return Vec::new();
            }
        };
        let Ok(meta) = file.metadata() else {
            return Vec::new();
        };
        if meta.len() < self.at {
            self.at = 0;
            self.pending.clear();
        }
        if file.seek(SeekFrom::Start(self.at)).is_err() {
            return Vec::new();
        }
        let cap = u64::try_from(max_bytes).unwrap_or(u64::MAX);
        let mut chunk = Vec::new();
        if file.take(cap).read_to_end(&mut chunk).is_err() {
            return Vec::new();
        }
        self.at += chunk.len() as u64;
        self.pending.extend_from_slice(&chunk);
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some(end) = self.pending[start..].iter().position(|&b| b == b'\n') {
            let end = start + end;
            let line = &self.pending[start..end];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            lines.push(String::from_utf8_lossy(line).into_owned());
            start = end + 1;
        }
        self.pending.drain(..start);
        if self.pending.len() > MAX_LINE {
            lines.push(String::from_utf8_lossy(&self.pending).into_owned());
            self.pending.clear();
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn returns_only_new_complete_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "one\ntwo\npartial").unwrap();
        let mut tail = Tail::new(&path);
        assert_eq!(tail.read(100), ["one", "two"]);
        fs::write(&path, "one\ntwo\npartial\nthree\n").unwrap();
        assert_eq!(tail.read(100), ["partial", "three"]);
        assert!(tail.read(100).is_empty());
    }

    #[test]
    fn keeps_an_unfinished_line_for_the_next_call() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "whole\nhalf").unwrap();
        let mut tail = Tail::new(&path);
        assert_eq!(tail.read(100), ["whole"]);
        assert!(tail.read(100).is_empty());
        fs::write(&path, "whole\nhalf done\n").unwrap();
        assert_eq!(tail.read(100), ["half done"]);
    }

    #[test]
    fn a_shorter_file_is_read_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "first line\nsecond line\n").unwrap();
        let mut tail = Tail::new(&path);
        assert_eq!(tail.read(100), ["first line", "second line"]);
        fs::write(&path, "new\n").unwrap();
        assert_eq!(tail.read(100), ["new"]);
    }

    #[test]
    fn a_missing_file_gives_nothing_and_no_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.log");
        let mut tail = Tail::new(&path);
        assert!(tail.read(100).is_empty());
        fs::write(&path, "now here\n").unwrap();
        assert_eq!(tail.read(100), ["now here"]);
        fs::remove_file(&path).unwrap();
        assert!(tail.read(100).is_empty());
        fs::write(&path, "again\n").unwrap();
        assert_eq!(tail.read(100), ["again"]);
    }

    #[test]
    fn reads_at_most_the_given_bytes_and_continues() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "abc\ndef\nghi\n").unwrap();
        let mut tail = Tail::new(&path);
        assert_eq!(tail.read(5), ["abc"]);
        assert_eq!(tail.read(5), ["def"]);
        assert_eq!(tail.read(100), ["ghi"]);
        assert_eq!(tail.read(1), Vec::<String>::new());
    }

    #[test]
    fn a_line_end_of_two_characters_is_taken_off_also_when_it_is_split() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let mut tail = Tail::new(&path);
        assert!(tail.read(4).is_empty());
        assert_eq!(tail.read(100), ["one", "two"]);
    }

    #[test]
    fn a_file_without_line_ends_does_not_fill_the_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "x".repeat(MAX_LINE + 5)).unwrap();
        let mut tail = Tail::new(&path);
        assert!(tail.read(MAX_LINE).is_empty());
        assert_eq!(tail.read(100)[0].len(), MAX_LINE + 5);
        assert!(tail.pending.is_empty());
    }

    #[test]
    fn an_error_that_passes_does_not_repeat_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "one\n").unwrap();
        let mut tail = Tail::new(&path);
        assert_eq!(tail.read(100), ["one"]);
        // A file is no folder, so this path fails with another error than a missing file.
        tail.path = path.join("inside");
        assert!(tail.read(100).is_empty());
        tail.path = path;
        assert!(tail.read(100).is_empty());
    }

    #[test]
    fn invalid_utf8_never_panics() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, b"ok\nbad \xff byte\nend\n").unwrap();
        let mut tail = Tail::new(&path);
        let lines = tail.read(100);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "ok");
        assert!(lines[1].starts_with("bad "));
        assert_eq!(lines[2], "end");
        fs::write(&path, b"ok\nbad \xff byte\nend\nmore \xfe\n").unwrap();
        assert_eq!(tail.read(100).len(), 1);
    }
}
