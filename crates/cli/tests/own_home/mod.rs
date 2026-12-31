//! Starts the built program and git with a home folder of their own.
#![allow(dead_code)]

use std::{fs, path::Path, process::Command};

fn own_git(cmd: &mut Command) {
    // Removing everything would also remove PATH. Then the standard library forks, and on
    // macOS it sometimes kills the child of a program with several threads before it starts.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        // Git also finds a list of ignored files through XDG_CONFIG_HOME.
        if text.starts_with("GIT_") || text.starts_with("XDG_") {
            cmd.env_remove(name);
        }
    }
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
}

pub fn conyard(home: &Path) -> Command {
    let user_home = home.join("home");
    fs::create_dir_all(&user_home).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_conyard"));
    cmd.env("HOME", &user_home)
        .env("CONYARD_HOME", home.join("conyard"));
    own_git(&mut cmd);
    cmd
}

pub fn git(dir: &Path) -> Command {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join("own-home-git");
    fs::create_dir_all(&home).unwrap();
    let mut cmd = Command::new("git");
    cmd.current_dir(dir).env("HOME", home);
    own_git(&mut cmd);
    cmd.env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.test")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.test");
    cmd
}
