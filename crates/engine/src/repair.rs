//! Decides what a failed check on GitHub means for a published result: wait, send it back to
//! its worker with the proof, or ask a person. Only plain facts count, never the word of a model.

use crate::{
    ci::{self, FailedCheck},
    leaks,
    queue::repairs::Proof,
    sources::{GitHub, Repeat},
};

/// What GitHub is asked about one failed check, by its link.
pub trait Answers {
    fn repeat_once(&self, link: &str) -> Result<Option<Repeat>, String>;
    fn failed_on(&self, link: &str, check: &str, commit: &str) -> Result<Option<bool>, String>;
    fn failed_log(&self, link: &str) -> Result<Option<String>, String>;
}

impl Answers for GitHub {
    fn repeat_once(&self, link: &str) -> Result<Option<Repeat>, String> {
        GitHub::repeat_once(self, link)
    }
    fn failed_on(&self, link: &str, check: &str, commit: &str) -> Result<Option<bool>, String> {
        GitHub::failed_on(self, link, check, commit)
    }
    fn failed_log(&self, link: &str) -> Result<Option<String>, String> {
        GitHub::failed_log(self, link)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// A check runs once more. The next look sees how it ended.
    Wait,
    /// The change is to blame, and this is the proof.
    Repair(Proof),
    /// No check is a clear proof. A person reads why.
    Ask(String),
}

/// Looks at the failed checks in their order; the first one that is clear decides. `main` is the
/// newest commit of the main branch. An error says only that GitHub did not answer.
pub fn look(failed: &[FailedCheck], main: &str, github: &dyn Answers) -> Result<Next, String> {
    let mut unclear = Vec::new();
    for check in failed {
        let mut skip = |why: &str| unclear.push(format!("{} {why}", check.name));
        let Some(link) = check.link.as_deref() else {
            skip("has no link to its log");
            continue;
        };
        match github.repeat_once(link)? {
            Some(Repeat::Started) => return Ok(Next::Wait),
            Some(Repeat::Already) => {}
            None => {
                skip("belongs to a service that Conyard cannot read");
                continue;
            }
        }
        match github.failed_on(link, &check.name, main)? {
            Some(false) => {}
            Some(true) => {
                skip("fails on the main branch too");
                continue;
            }
            None => {
                skip("has no clear result on the main branch");
                continue;
            }
        }
        let Some(log) = github.failed_log(link)? else {
            skip("has no log");
            continue;
        };
        // The whole log is searched, because the cut could hide how a key began.
        let found = ci::failure(&leaks::hide(&log));
        return Ok(Next::Repair(Proof {
            check: check.name.clone(),
            link: check.link.clone(),
            failing: found.failing,
            output: found.output,
        }));
    }
    Ok(Next::Ask(unclear.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const LOG: &str = "test a::b ... FAILED\ntest c ... ok\nthe end\n";

    /// Made-up answers, and the questions that were asked.
    struct Fake {
        repeat: fn(&str) -> Result<Option<Repeat>, String>,
        main: fn(&str) -> Result<Option<bool>, String>,
        log: Option<String>,
        asked: RefCell<Vec<String>>,
    }

    impl Answers for Fake {
        fn repeat_once(&self, link: &str) -> Result<Option<Repeat>, String> {
            self.asked.borrow_mut().push(format!("repeat {link}"));
            (self.repeat)(link)
        }
        fn failed_on(&self, _: &str, check: &str, commit: &str) -> Result<Option<bool>, String> {
            self.asked.borrow_mut().push(format!("{check} on {commit}"));
            (self.main)(check)
        }
        fn failed_log(&self, link: &str) -> Result<Option<String>, String> {
            self.asked.borrow_mut().push(format!("log {link}"));
            Ok(self.log.clone())
        }
    }

    fn fake() -> Fake {
        Fake {
            repeat: |_| Ok(Some(Repeat::Already)),
            main: |_| Ok(Some(false)),
            log: Some(LOG.into()),
            asked: RefCell::default(),
        }
    }

    fn checks(names: &[&str]) -> Vec<FailedCheck> {
        names
            .iter()
            .map(|name| FailedCheck {
                name: name.to_string(),
                link: Some(format!("link-{name}")),
            })
            .collect()
    }

    fn reason(next: Result<Next, String>) -> String {
        match next {
            Ok(Next::Ask(why)) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_second_failure_that_main_does_not_have_is_a_proof() {
        let github = fake();
        let next = look(&checks(&["test", "lint"]), "m1", &github);
        let Ok(Next::Repair(proof)) = next else {
            panic!("{next:?}");
        };
        assert_eq!(proof.check, "test");
        assert_eq!(proof.link.as_deref(), Some("link-test"));
        assert_eq!(proof.failing, ["a::b"]);
        assert!(proof.output.ends_with("the end"), "{}", proof.output);
        assert_eq!(
            *github.asked.borrow(),
            ["repeat link-test", "test on m1", "log link-test"]
        );
    }

    #[test]
    fn a_first_failure_only_waits() {
        let mut github = fake();
        github.repeat = |_| Ok(Some(Repeat::Started));
        assert_eq!(
            look(&checks(&["test", "lint"]), "m1", &github),
            Ok(Next::Wait)
        );
        assert_eq!(*github.asked.borrow(), ["repeat link-test"]);
    }

    #[test]
    fn without_a_clear_answer_a_person_reads_why() {
        let mut github = fake();
        github.main = |check| Ok((check == "test").then_some(true));
        let why = reason(look(&checks(&["test", "lint"]), "m1", &github));
        assert_eq!(
            why,
            "test fails on the main branch too; lint has no clear result on the main branch"
        );
        let mut github = fake();
        github.repeat = |_| Ok(None);
        assert!(reason(look(&checks(&["test"]), "m1", &github)).contains("cannot read"));
        let mut github = fake();
        github.log = None;
        assert_eq!(
            reason(look(&checks(&["test"]), "m1", &github)),
            "test has no log"
        );
        let mut check = checks(&["test"]);
        check[0].link = None;
        assert!(reason(look(&check, "m1", &fake())).contains("no link"));
    }

    #[test]
    fn a_check_that_is_not_to_blame_does_not_hide_the_next_one() {
        let mut github = fake();
        github.main = |check| Ok(Some(check == "test"));
        let next = look(&checks(&["test", "lint"]), "m1", &github);
        assert!(matches!(next, Ok(Next::Repair(p)) if p.check == "lint"));
    }

    #[test]
    fn a_silent_github_starts_nothing() {
        let mut github = fake();
        github.repeat = |_| Err("offline".into());
        assert_eq!(
            look(&checks(&["test"]), "m1", &github),
            Err("offline".into())
        );
        let mut github = fake();
        github.main = |_| Err("offline".into());
        assert_eq!(
            look(&checks(&["test"]), "m1", &github),
            Err("offline".into())
        );
    }

    #[test]
    fn a_key_in_the_log_never_reaches_the_proof() {
        let key = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
        let mut github = fake();
        github.log = Some(format!("token={key}\n{LOG}"));
        let Ok(Next::Repair(proof)) = look(&checks(&["test"]), "m1", &github) else {
            panic!();
        };
        assert!(!proof.output.contains(&key), "{}", proof.output);
        assert!(proof.output.contains("the end"));
    }
}
