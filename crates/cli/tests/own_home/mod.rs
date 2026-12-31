//! Starts the built program with a home folder of its own.

use std::{fs, path::Path, process::Command};

pub fn conyard(home: &Path) -> Command {
    let user_home = home.join("home");
    fs::create_dir_all(&user_home).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_conyard"));
    cmd.env("HOME", &user_home)
        .env("CONYARD_HOME", home.join("conyard"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    cmd
}
