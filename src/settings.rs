//! `~/.conyard/settings.toml`: the approved workers. Only the user edits it.
//! A model that is not listed cannot run.

use serde::Deserialize;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const DEFAULT: &str = include_str!("settings.default.toml");

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cli {
    Claude,
    Opencode,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    pub name: String,
    pub cli: Cli,
    pub model: String,
    /// Runs on the user's own machine, which may be switched off on purpose.
    #[serde(default)]
    pub local: bool,
    /// Full path of the CLI, when it is not simply the one on PATH.
    pub program: Option<PathBuf>,
    /// Longest run, in seconds.
    #[serde(default = "default_time_limit")]
    pub time_limit_s: u64,
    /// Longest time without any output, in seconds.
    #[serde(default = "default_silence")]
    pub silence_s: u64,
}

fn default_time_limit() -> u64 {
    900
}

fn default_silence() -> u64 {
    180
}

/// `~/.conyard`, or the folder in CONYARD_HOME for a separate copy.
pub fn conyard_home(home: &Path) -> PathBuf {
    std::env::var_os("CONYARD_HOME").map_or_else(|| home.join(".conyard"), PathBuf::from)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub workers: Vec<Worker>,
}

impl Settings {
    /// Reads the settings, writing the defaults first if there are none.
    /// A broken file is an error, never a reason to fall back to defaults.
    pub fn load(conyard_home: &Path) -> Result<Self, String> {
        let path = conyard_home.join("settings.toml");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                fs::create_dir_all(conyard_home)
                    .and_then(|()| fs::write(&path, DEFAULT))
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                DEFAULT.to_string()
            }
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        toml::from_str(&text).map_err(|e| format!("{} is not valid: {e}", path.display()))
    }

    pub fn approved(&self, name_or_model: &str) -> Result<&Worker, String> {
        self.workers
            .iter()
            .find(|w| w.name == name_or_model || w.model == name_or_model)
            .ok_or_else(|| {
                format!("{name_or_model} is not an approved worker, so it was not called")
            })
    }

    pub fn is_approved_model(&self, model: &str) -> bool {
        self.workers.iter().any(|w| w.model == model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_hold_exactly_the_approved_models() {
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::load(home.path()).unwrap();
        let models: Vec<_> = settings.workers.iter().map(|w| w.model.as_str()).collect();
        assert_eq!(
            models,
            [
                "magnitude/qwen4-35b",
                "opencode-go/hy4-flash",
                "claude-haiku-5-5",
                "claude-opus-5-6"
            ]
        );
        assert!(home.path().join("settings.toml").exists());
    }

    #[test]
    fn unapproved_model_is_refused() {
        let settings: Settings = toml::from_str(DEFAULT).unwrap();
        assert!(settings.approved("hy4-flash").is_ok());
        assert!(settings.approved("opencode-go/deepseek-v4-pro").is_err());
        assert!(settings.approved("openrouter/tencent/hy4-flash").is_err());
    }

    #[test]
    fn broken_settings_are_an_error() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("settings.toml"), "workers = 3").unwrap();
        assert!(Settings::load(home.path()).is_err());
    }
}
