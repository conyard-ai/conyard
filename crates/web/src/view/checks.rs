//! Checks as details elements in the task panel (docs/UI.md).
//! Pure view models from the recorded check log.

use conyard_engine::story::{Attempt, Check, Story};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckView {
    pub attempt: i64,
    pub command: String,
    pub passed: bool,
    pub word: &'static str,
    pub tone: &'static str,
    pub ended: String,
    /// Last 4000 characters, already cleaned by the engine.
    pub output: String,
}

pub fn from_story(story: &Story) -> Vec<CheckView> {
    story.attempts.iter().flat_map(from_attempt).collect()
}

pub fn from_attempt(attempt: &Attempt) -> impl Iterator<Item = CheckView> + '_ {
    attempt.checks.iter().map(move |c: &Check| CheckView {
        attempt: attempt.number,
        command: c.command.clone(),
        passed: c.passed,
        word: if c.passed { "passed" } else { "failed" },
        tone: if c.passed { "ok" } else { "bad" },
        ended: c.ended.clone(),
        output: c.output.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_keeps_its_command_outcome_and_output() {
        let story = Story {
            id: 1,
            goal: String::new(),
            done_when: String::new(),
            paths: Vec::new(),
            not: Vec::new(),
            state: conyard_engine::queue::State::Review,
            reason: None,
            priority: 0,
            project: String::new(),
            issue: None,
            worker: None,
            local: None,
            pull_request: None,
            patch: None,
            attempts: vec![Attempt {
                number: 2,
                worker: "w".into(),
                started: 10,
                ended: Some(20),
                tokens_in: 1,
                tokens_out: 2,
                result_reason: None,
                flags: Vec::new(),
                checks: vec![
                    Check {
                        command: "cargo test".into(),
                        passed: true,
                        ended: "exit code 0".into(),
                        output: "test ok".into(),
                    },
                    Check {
                        command: "cargo clippy".into(),
                        passed: false,
                        ended: "exit code 1".into(),
                        output: "error".into(),
                    },
                ],
                steps: Vec::new(),
                card: None,
                logs_removed: false,
            }],
            entries: Vec::new(),
            note: None,
            code_review: Default::default(),
        };
        let views = from_story(&story);
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].word, "passed");
        assert_eq!(views[0].tone, "ok");
        assert_eq!(views[1].word, "failed");
        assert_eq!(views[1].tone, "bad");
        assert_eq!(views[1].attempt, 2);
        assert_eq!(views[1].ended, "exit code 1");
        assert_eq!(views[1].output, "error");
    }
}
