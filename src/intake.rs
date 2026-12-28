//! Turns requests into task contracts (PLAN section 3).

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    Code,
    Tests,
    Docs,
    Research,
}

/// A deliberate mistake that new tests must catch.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Break {
    pub file: String,
    pub find: String,
    pub replace: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub done_when: String,
    /// Files it may change, as globs. An existing test must be named exactly.
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub not: Vec<String>,
    pub kind: TaskKind,
    /// A bug fix needs a new test that fails on the old code.
    #[serde(default)]
    pub bug: bool,
    #[serde(default)]
    pub hard: bool,
    #[serde(default)]
    #[expect(dead_code, reason = "read by the router in M3")]
    pub can_wait: bool,
    #[serde(rename = "break")]
    pub break_with: Option<Break>,
}

impl Contract {
    pub fn parse(text: &str) -> Result<Self, String> {
        let c: Contract =
            toml::from_str(text).map_err(|e| format!("the task is not valid: {e}"))?;
        for (name, value) in [("goal", &c.goal), ("done_when", &c.done_when)] {
            if value.trim().is_empty() {
                return Err(format!("the task has no `{name}`, so it cannot start"));
            }
        }
        if c.kind == TaskKind::Research {
            return Err("research tasks change no files and are not supported yet".into());
        }
        if c.paths.is_empty() {
            return Err("the task has no `paths`, so nothing may be changed".into());
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_parts_are_named() {
        let parse = |s: &str| Contract::parse(s).unwrap_err();
        assert!(parse("kind='code'\npaths=['a']\ndone_when='x'").contains("`goal`"));
        assert!(parse("kind='code'\npaths=['a']\ngoal='x'\ndone_when=' '").contains("`done_when`"));
        assert!(parse("kind='code'\ngoal='x'\ndone_when='y'").contains("`paths`"));
        assert!(parse("kind='code'\ngoal='x'\nsurprise=1").contains("surprise"));
    }
}
