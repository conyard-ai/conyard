//! The printed text of `conyard health`. Pure: the lines in, the text out.

use conyard_engine::health::{self, Line, Mark};

/// `top` first, then every problem, every unknown and, with `all`, every fine point.
pub fn text(lines: &[Line], all: bool) -> String {
    let mut shown = vec![health::top(lines)];
    for mark in [Mark::Problem, Mark::Unknown, Mark::Fine] {
        if mark == Mark::Fine && !all {
            continue;
        }
        shown.extend(lines.iter().filter(|l| l.mark == mark).cloned());
    }
    shown
        .iter()
        .map(|l| {
            let label = match l.mark {
                Mark::Fine => "ok",
                Mark::Problem => "PROBLEM",
                Mark::Unknown => "unknown",
            };
            match &l.next {
                Some(next) => format!("{label} {}\n  {next}", l.what),
                None => format!("{label} {}", l.what),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether all could be checked and nothing needs a person.
pub fn ok(lines: &[Line]) -> bool {
    health::top(lines).mark == Mark::Fine
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(mark: Mark, what: &str, next: Option<&str>) -> Line {
        Line {
            mark,
            what: what.into(),
            next: next.map(str::to_owned),
            count: 1,
        }
    }
    fn fine(what: &str) -> Line {
        line(Mark::Fine, what, None)
    }
    fn problem(what: &str, next: &str) -> Line {
        line(Mark::Problem, what, Some(next))
    }
    fn unknown(what: &str) -> Line {
        line(Mark::Unknown, what, None)
    }

    #[test]
    fn all_is_well_gives_one_ok_line() {
        let lines = [
            fine("The board (web) has been running for 10 s"),
            fine("GitHub can be reached"),
        ];
        assert_eq!(text(&lines, false), "ok All is well");
        assert!(ok(&lines));
    }

    #[test]
    fn two_problems_come_first_with_their_next_step_below() {
        let lines = [
            problem("The board (web) is not running", "Run: conyard web"),
            fine("Worker fast is running"),
            problem(
                "Worker slow is not running",
                "Run: conyard work --watch --only slow",
            ),
            unknown("GitHub could not be checked"),
        ];
        assert_eq!(
            text(&lines, false),
            concat!(
                "PROBLEM 2 problems\n",
                "PROBLEM The board (web) is not running\n",
                "  Run: conyard web\n",
                "PROBLEM Worker slow is not running\n",
                "  Run: conyard work --watch --only slow\n",
                "unknown GitHub could not be checked"
            )
        );
        assert!(!ok(&lines));
    }

    #[test]
    fn only_unknown_gives_an_unknown_top_line() {
        let lines = [
            fine("GitHub can be reached"),
            unknown("Free disk space could not be checked"),
        ];
        assert_eq!(
            text(&lines, false),
            "unknown Not everything could be checked\n\
             unknown Free disk space could not be checked"
        );
        assert!(!ok(&lines));
    }

    #[test]
    fn all_puts_problems_then_unknown_then_fine_points() {
        let lines = [
            fine("Worker fast is running"),
            unknown("GitHub could not be checked"),
            problem("The board (web) is not running", "Run: conyard web"),
            fine("4 GB of disk space is free"),
        ];
        assert_eq!(
            text(&lines, true),
            concat!(
                "PROBLEM 1 problem\n",
                "PROBLEM The board (web) is not running\n",
                "  Run: conyard web\n",
                "unknown GitHub could not be checked\n",
                "ok Worker fast is running\n",
                "ok 4 GB of disk space is free"
            )
        );
        assert_eq!(
            text(&lines, false),
            concat!(
                "PROBLEM 1 problem\n",
                "PROBLEM The board (web) is not running\n",
                "  Run: conyard web\n",
                "unknown GitHub could not be checked"
            )
        );
    }
}
