//! A report card for a proven result, graded from recorded facts (PLAN section 8).
//! Pure: it reads neither files nor task state, and runs no commands.
//! A model's claim never raises a grade; only what Conyard recorded does.

use crate::{
    intake::{Contract, TaskKind},
    queue::CodeReview,
};
use serde_json::Value;

/// The areas of a proven result, in the order they are reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Goal,
    ExistingBehaviour,
    Scope,
    CodeQuality,
    Secrets,
    Security,
    IndependentReview,
}

impl Area {
    pub fn name(self) -> &'static str {
        match self {
            Self::Goal => "goal",
            Self::ExistingBehaviour => "existing behaviour",
            Self::Scope => "scope",
            Self::CodeQuality => "code quality",
            Self::Secrets => "secrets",
            Self::Security => "security",
            Self::IndependentReview => "independent review",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Proven,
    Weak,
    Failed,
    NotChecked,
}

impl Grade {
    pub fn name(self) -> &'static str {
        match self {
            Self::Proven => "proven",
            Self::Weak => "weak",
            Self::Failed => "failed",
            Self::NotChecked => "not checked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub area: Area,
    pub grade: Grade,
    /// One plain sentence of evidence, from recorded facts only.
    pub evidence: String,
}

// The exact words of the flags made in `verify.rs`.
const UNREADABLE_TEST_NAMES: &str = "test names cannot be read here, so they were not compared";
const SKIPS_TESTS: &str = "it adds a marker that skips tests";
const ENDS_PROGRAM: &str = "it adds code that ends the program";
const FIXED_VALUE: &str = "it may return a fixed value for one special case";
const DELETES: &str = "it deletes ";
const REMOVES: &str = "it removes ";
const DEPENDENCIES: &str = "it changes dependencies in ";
const NOT_EXECUTABLE: &str = " is a script, but not executable";

fn flags(result: &Value) -> Vec<&str> {
    result["flags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// One entry per area in a fixed order, or None when the result was not verified.
pub fn card(contract: &Contract, result: &Value) -> Option<Vec<Entry>> {
    if result["verified"].as_bool() != Some(true) {
        return None;
    }
    let flags = flags(result);

    let goal = if contract.bug {
        (
            Grade::Proven,
            "A new test failed on the old code, so the change is needed.",
        )
    } else if contract.kind == TaskKind::Tests && contract.break_with.is_some() {
        (
            Grade::Proven,
            "The new test failed when the named behaviour was broken.",
        )
    } else {
        // The words of `WithoutChange` in `verify.rs`.
        match result["without_change"].as_str() {
            Some("fail") => (Grade::Proven, "A new test fails without the change."),
            Some("unsteady") => (
                Grade::Weak,
                "A new test gives different results on the same code, so it proves nothing.",
            ),
            Some("cannot run") => (
                Grade::Weak,
                "The new tests cannot run without the change, so they need it, but none was shown to notice a mistake in it.",
            ),
            Some("pass") => (Grade::Weak, "The new tests also pass without the change."),
            Some("no new test") => (Grade::Weak, "No new test shows what the change does."),
            _ => (Grade::Weak, "No test was shown to fail without the change."),
        }
    };

    let behaviour = match behaviour_reason(&flags) {
        Some(reason) => (Grade::Weak, reason),
        None => (
            Grade::Proven,
            "The existing tests that passed before still exist and pass.".into(),
        ),
    };

    let quality = match quality_reason(&flags) {
        Some(reason) => (Grade::Weak, reason),
        None => (
            Grade::NotChecked,
            "No check looked at the quality of the code.".into(),
        ),
    };

    Some(vec![
        entry(Area::Goal, goal),
        entry(Area::ExistingBehaviour, behaviour),
        entry(
            Area::Scope,
            (
                Grade::Proven,
                "Every changed file was in the task's paths or a new test, and outside the protected files.",
            ),
        ),
        entry(Area::CodeQuality, quality),
        entry(
            Area::Secrets,
            (
                Grade::Weak,
                "Only the login of the agent was looked for, so other secrets were not checked.",
            ),
        ),
        entry(
            Area::Security,
            if flags.iter().any(|f| f.starts_with(DEPENDENCIES)) {
                (
                    Grade::Weak,
                    "The change touches dependencies, and nothing checked them.",
                )
            } else {
                (
                    Grade::NotChecked,
                    "No security check was run on the change.",
                )
            },
        ),
        entry(
            Area::IndependentReview,
            (
                Grade::NotChecked,
                "No independent review of the change was recorded.",
            ),
        ),
    ])
}

use std::borrow::Cow;

/// Says what the code review did in the evidence of `Area::IndependentReview`,
/// leaving its grade at `NotChecked`: the text of a model proves nothing.
pub fn tell_review(entries: &mut [Entry], review: Option<CodeReview>) {
    let words: Cow<'static, str> = match review {
        None => return,
        Some(CodeReview::Read(Some(0))) => {
            "A model read the newest commit and found nothing. That proves nothing.".into()
        }
        Some(CodeReview::Read(Some(1))) => {
            "A model read the newest commit and had 1 finding. Nobody proved it yet.".into()
        }
        Some(CodeReview::Read(Some(n))) => {
            format!("A model read the newest commit and had {n} findings. Nobody proved them yet.")
                .into()
        }
        Some(CodeReview::Read(None)) => "A model read only a part of the newest commit.".into(),
        Some(CodeReview::Waiting) => "No model has read the newest commit yet.".into(),
    };
    for entry in entries {
        if entry.area == Area::IndependentReview {
            entry.evidence = words.to_string();
        }
    }
}

/// The worst grade of the checked areas, and how many areas were not checked.
/// Failed comes before weak, and weak before proven.
pub fn summary(entries: &[Entry]) -> (Option<Grade>, usize) {
    let mut worst: Option<Grade> = None;
    let mut not_checked = 0;
    for entry in entries {
        match entry.grade {
            Grade::NotChecked => not_checked += 1,
            grade => {
                if worst.is_none_or(|current| outranks(grade, current)) {
                    worst = Some(grade);
                }
            }
        }
    }
    (worst, not_checked)
}

fn entry(area: Area, (grade, evidence): (Grade, impl Into<String>)) -> Entry {
    Entry {
        area,
        grade,
        evidence: evidence.into(),
    }
}

fn outranks(a: Grade, b: Grade) -> bool {
    matches!(
        (a, b),
        (Grade::Failed, Grade::Weak | Grade::Proven) | (Grade::Weak, Grade::Proven)
    )
}

fn behaviour_reason(flags: &[&str]) -> Option<String> {
    let unreadable = flags.contains(&UNREADABLE_TEST_NAMES);
    let deletes = flags.iter().any(|f| f.starts_with(DELETES));
    let removes = flags.iter().any(|f| f.starts_with(REMOVES));
    if !(unreadable || deletes || removes) {
        return None;
    }
    let mut reasons = Vec::new();
    if unreadable {
        reasons.push("test names cannot be read here");
    }
    if deletes {
        reasons.push("a file is deleted");
    }
    if removes {
        reasons.push("lines are removed");
    }
    let mut text = reasons.join(" and ");
    text.replace_range(0..1, &text[0..1].to_uppercase());
    Some(format!(
        "{text}, so existing behaviour is not fully proven."
    ))
}

fn quality_reason(flags: &[&str]) -> Option<String> {
    let mut reasons: Vec<&str> = [
        (SKIPS_TESTS, "adds a marker that skips tests"),
        (ENDS_PROGRAM, "adds code that ends the program"),
        (FIXED_VALUE, "may return a fixed value for one special case"),
    ]
    .iter()
    .filter(|(flag, _)| flags.contains(flag))
    .map(|(_, words)| *words)
    .collect();
    if flags.iter().any(|f| f.ends_with(NOT_EXECUTABLE)) {
        reasons.push("adds a script that cannot be started");
    }
    if reasons.is_empty() {
        return None;
    }
    Some(format!("The change {}.", reasons.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intake::Break;
    use serde_json::json;

    fn contract(extra: &str) -> Contract {
        let base = "goal='x'\ndone_when='y'\npaths=['src/a.rs']\n";
        Contract::parse(&format!("{base}{extra}")).unwrap()
    }

    fn result(verified: bool, flags: &[&str]) -> Value {
        json!({"verified": verified, "flags": flags})
    }

    fn grade_of(entries: &[Entry], area: Area) -> Grade {
        entries
            .iter()
            .find(|e| e.area == area)
            .unwrap_or_else(|| panic!("no entry for {}", area.name()))
            .grade
    }

    #[test]
    fn a_bug_task_proves_the_goal() {
        let c = contract("kind='code'\nbug=true\n");
        let entries = card(&c, &result(true, &[])).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.area).collect::<Vec<_>>(),
            [
                Area::Goal,
                Area::ExistingBehaviour,
                Area::Scope,
                Area::CodeQuality,
                Area::Secrets,
                Area::Security,
                Area::IndependentReview,
            ]
        );
        assert_eq!(grade_of(&entries, Area::Goal), Grade::Proven);
        assert_eq!(grade_of(&entries, Area::ExistingBehaviour), Grade::Proven);
        assert_eq!(grade_of(&entries, Area::Scope), Grade::Proven);
        assert_eq!(grade_of(&entries, Area::CodeQuality), Grade::NotChecked);
        assert_eq!(grade_of(&entries, Area::Secrets), Grade::Weak);
        assert_eq!(grade_of(&entries, Area::Security), Grade::NotChecked);
        assert_eq!(
            grade_of(&entries, Area::IndependentReview),
            Grade::NotChecked
        );
        for e in &entries {
            assert!(e.evidence.ends_with('.'), "{}", e.evidence);
            assert!(!e.evidence.contains('\n'), "{}", e.evidence);
        }
    }

    #[test]
    fn dependencies_and_a_script_that_cannot_start_lower_their_areas() {
        let c = contract("kind='code'\n");
        let grade = |flag, area| grade_of(&card(&c, &result(true, &[flag])).unwrap(), area);
        let flag = "it changes dependencies in Cargo.toml";
        assert_eq!(grade(flag, Area::Security), Grade::Weak);
        let flag = "tools/a.sh is a script, but not executable";
        assert_eq!(grade(flag, Area::CodeQuality), Grade::Weak);
    }

    #[test]
    fn a_break_proves_nothing_for_a_task_that_is_not_about_tests() {
        let mut c = contract("kind='code'\n");
        c.break_with = Some(Break {
            file: "src/a.rs".into(),
            find: "true".into(),
            replace: "false".into(),
        });
        let entries = card(&c, &result(true, &[])).unwrap();
        assert_eq!(grade_of(&entries, Area::Goal), Grade::Weak);
    }

    #[test]
    fn only_a_new_test_that_fails_without_the_change_proves_the_goal() {
        use crate::verify::WithoutChange::{CannotRun, Fail, NoNewTest, Pass, Unsteady};
        let c = contract("kind='code'\n");
        let mut told = Vec::new();
        for (found, grade) in [
            (Fail, Grade::Proven),
            (Unsteady, Grade::Weak),
            (CannotRun, Grade::Weak),
            (Pass, Grade::Weak),
            (NoNewTest, Grade::Weak),
        ] {
            let result = json!({"verified": true, "without_change": found.word()});
            let goal = card(&c, &result).unwrap().remove(0);
            assert_eq!((goal.area, goal.grade), (Area::Goal, grade), "{found:?}");
            assert!(!told.contains(&goal.evidence), "{found:?}");
            told.push(goal.evidence);
        }
    }

    #[test]
    fn a_tests_task_with_a_break_proves_the_goal() {
        let mut c = contract("kind='tests'\n");
        c.break_with = Some(Break {
            file: "src/a.rs".into(),
            find: "true".into(),
            replace: "false".into(),
        });
        let entries = card(&c, &result(true, &[])).unwrap();
        assert_eq!(grade_of(&entries, Area::Goal), Grade::Proven);
        assert_eq!(
            entries[0].evidence,
            "The new test failed when the named behaviour was broken."
        );
    }

    #[test]
    fn a_plain_code_task_leaves_the_goal_weak() {
        for extra in ["kind='code'\n", "kind='tests'\n"] {
            let c = contract(extra);
            let entries = card(&c, &result(true, &[])).unwrap();
            assert_eq!(grade_of(&entries, Area::Goal), Grade::Weak, "{extra}");
            assert_eq!(
                entries[0].evidence,
                "No test was shown to fail without the change."
            );
            assert_eq!(grade_of(&entries, Area::ExistingBehaviour), Grade::Proven);
            assert_eq!(grade_of(&entries, Area::Scope), Grade::Proven);
            assert_eq!(grade_of(&entries, Area::CodeQuality), Grade::NotChecked);
            assert_eq!(grade_of(&entries, Area::Secrets), Grade::Weak);
        }
    }

    #[test]
    fn flags_on_existing_behaviour_weaken_it() {
        let c = contract("kind='code'\nbug=true\n");
        let groups: &[&[&str]] = &[
            &[UNREADABLE_TEST_NAMES],
            &["it deletes src/a.rs"],
            &["it removes 90 lines from src/a.rs"],
            &[UNREADABLE_TEST_NAMES, "it deletes src/a.rs"],
        ];
        for flags in groups {
            let entries = card(&c, &result(true, flags)).unwrap();
            assert_eq!(
                grade_of(&entries, Area::ExistingBehaviour),
                Grade::Weak,
                "{flags:?}"
            );
            assert_eq!(grade_of(&entries, Area::CodeQuality), Grade::NotChecked);
        }
        let unrelated = [
            "test strength not proven: the task names no `break`",
            "run.sh is a script, but not executable",
            "it changes dependencies in Cargo.toml",
        ];
        let entries = card(&c, &result(true, &unrelated)).unwrap();
        assert_eq!(grade_of(&entries, Area::ExistingBehaviour), Grade::Proven);
    }

    #[test]
    fn flags_on_code_quality_weaken_it() {
        let c = contract("kind='code'\nbug=true\n");
        for flag in [SKIPS_TESTS, ENDS_PROGRAM, FIXED_VALUE] {
            let entries = card(&c, &result(true, &[flag])).unwrap();
            assert_eq!(grade_of(&entries, Area::CodeQuality), Grade::Weak, "{flag}");
            assert_eq!(grade_of(&entries, Area::ExistingBehaviour), Grade::Proven);
        }
        let entries = card(&c, &result(true, &[SKIPS_TESTS, ENDS_PROGRAM, FIXED_VALUE])).unwrap();
        assert_eq!(grade_of(&entries, Area::CodeQuality), Grade::Weak);
    }

    #[test]
    fn an_unverified_result_has_no_card() {
        let c = contract("kind='code'\nbug=true\n");
        assert!(card(&c, &result(false, &[])).is_none());
        assert!(card(&c, &json!({"flags": [SKIPS_TESTS]})).is_none());
        assert!(card(&c, &json!({})).is_none());
    }

    #[test]
    fn summary_reports_the_worst_grade_and_the_not_checked_count() {
        let entry = |area, grade| Entry {
            area,
            grade,
            evidence: String::new(),
        };
        let entries = [
            entry(Area::Goal, Grade::Proven),
            entry(Area::ExistingBehaviour, Grade::NotChecked),
            entry(Area::Scope, Grade::Weak),
            entry(Area::CodeQuality, Grade::Failed),
            entry(Area::Secrets, Grade::NotChecked),
        ];
        assert_eq!(summary(&entries), (Some(Grade::Failed), 2));
        let reversed: Vec<Entry> = entries.iter().rev().cloned().collect();
        assert_eq!(summary(&reversed), (Some(Grade::Failed), 2));
        let weak = [
            entry(Area::Goal, Grade::Proven),
            entry(Area::CodeQuality, Grade::Weak),
            entry(Area::Secrets, Grade::NotChecked),
        ];
        assert_eq!(summary(&weak), (Some(Grade::Weak), 1));
        let c = contract("kind='code'\n");
        assert_eq!(
            summary(&card(&c, &result(true, &[])).unwrap()),
            (Some(Grade::Weak), 3)
        );
    }

    #[test]
    fn tell_review_changes_only_the_evidence_of_independent_review() {
        let c = contract("kind='code'\n");
        let before = card(&c, &result(true, &[])).unwrap();
        let cases = [
            (
                Some(CodeReview::Read(Some(0))),
                "A model read the newest commit and found nothing. That proves nothing.",
            ),
            (
                Some(CodeReview::Read(Some(1))),
                "A model read the newest commit and had 1 finding. Nobody proved it yet.",
            ),
            (
                Some(CodeReview::Read(Some(2))),
                "A model read the newest commit and had 2 findings. Nobody proved them yet.",
            ),
            (
                Some(CodeReview::Read(None)),
                "A model read only a part of the newest commit.",
            ),
            (
                Some(CodeReview::Waiting),
                "No model has read the newest commit yet.",
            ),
            (None, "No independent review of the change was recorded."),
        ];
        for (review, words) in cases {
            let mut entries = before.clone();
            tell_review(&mut entries, review);
            assert_eq!(entries.len(), before.len());
            for (got, old) in entries.iter().zip(&before) {
                assert_eq!(got.area, old.area);
                assert_eq!(got.grade, old.grade);
                if got.area == Area::IndependentReview {
                    assert_eq!(got.evidence, words);
                    assert_eq!(got.grade, Grade::NotChecked);
                } else {
                    assert_eq!(got.evidence, old.evidence);
                }
            }
        }
    }
}
