//! Who had to step in during a task, read from its recorded events only.
//! Pure: no clock, no database, no task state changes.

use std::collections::BTreeMap;

/// One reason a person had to step in, with its short plain name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepIn {
    ContractChanged,
    StartedAgain,
    StoppedByPerson,
}

impl StepIn {
    pub fn name(self) -> &'static str {
        match self {
            Self::ContractChanged => "contract changed",
            Self::StartedAgain => "started again",
            Self::StoppedByPerson => "stopped by a person",
        }
    }
}

/// Step-ins of one task, each with the time of the event that showed it, from
/// events `(seconds, kind, data)` in time order. `updated` is a changed contract,
/// `queued` after `needs_you` is a person starting the task again, and
/// `cancelled` is a person stopping it. `queued` after `running` or `checking`
/// is Conyard's own retry and `postponed` is a wait: neither counts.
pub fn of_task<K: AsRef<str>, D: AsRef<str>>(events: &[(i64, K, D)]) -> Vec<(i64, StepIn)> {
    let mut out = Vec::new();
    let mut before = "";
    for (at, kind, _) in events {
        let kind = kind.as_ref();
        let step_in = match kind {
            "updated" => Some(StepIn::ContractChanged),
            "queued" if before == "needs_you" => Some(StepIn::StartedAgain),
            "cancelled" => Some(StepIn::StoppedByPerson),
            _ => None,
        };
        if let Some(step_in) = step_in {
            out.push((*at, step_in));
        }
        // A changed contract leaves the task where it was, so the state before it still counts.
        if kind != "updated" {
            before = kind;
        }
    }
    out
}

/// Step-in counts over the histories of many merged tasks.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Merged tasks where nobody had to step in.
    pub nobody: usize,
    /// How many merged tasks were counted.
    pub total: usize,
    /// Each kind with its number, most common first and then by name.
    pub kinds: Vec<(StepIn, usize)>,
}

/// Counts step-ins from one list of step-ins per merged task.
pub fn tally(lists: &[Vec<(i64, StepIn)>]) -> Summary {
    let mut counts = BTreeMap::new();
    let mut nobody = 0;
    for list in lists {
        if list.is_empty() {
            nobody += 1;
        }
        for &(_, kind) in list {
            *counts.entry(kind).or_insert(0) += 1;
        }
    }
    let mut kinds: Vec<(StepIn, usize)> = counts.into_iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name().cmp(b.0.name())));
    Summary {
        nobody,
        total: lists.len(),
        kinds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StepIn::*;

    fn events(rows: &[(i64, &str, &str)]) -> Vec<(i64, String, String)> {
        rows.iter()
            .map(|(at, kind, data)| (*at, (*kind).into(), (*data).into()))
            .collect()
    }

    #[test]
    fn each_rule_keeps_the_time_of_its_event() {
        let history = events(&[
            (10, "added", "github"),
            (20, "updated", "github"),
            (30, "running", ""),
            (40, "needs_you", "check the key"),
            (50, "queued", ""),
            (60, "cancelled", "by the user"),
        ]);
        assert_eq!(
            of_task(&history),
            [
                (20, ContractChanged),
                (50, StartedAgain),
                (60, StoppedByPerson)
            ]
        );
    }

    #[test]
    fn a_changed_contract_does_not_hide_the_start_after_it() {
        let history = events(&[
            (1, "needs_you", "too large"),
            (2, "updated", "github"),
            (3, "queued", ""),
        ]);
        assert_eq!(of_task(&history), [(2, ContractChanged), (3, StartedAgain)]);
    }

    #[test]
    fn conyard_retries_and_postponements_do_not_count() {
        let history = events(&[
            (1, "added", "file"),
            (2, "running", ""),
            (3, "queued", "interrupted"),
            (4, "running", ""),
            (5, "checking", ""),
            (6, "queued", "interrupted"),
            (7, "postponed", "wait for the usage window"),
            (8, "running", ""),
            (9, "checking", ""),
            (10, "queued", ""),
        ]);
        assert!(of_task(&history).is_empty(), "no person stepped in");
    }

    #[test]
    fn an_empty_history_has_no_step_ins() {
        let none: &[(i64, &str, &str)] = &[];
        assert!(of_task(none).is_empty());
        assert_eq!(tally(&[]), Summary::default());
    }

    #[test]
    fn tally_counts_tasks_needing_nobody_and_sorts_by_number_then_name() {
        let histories = [
            vec![],
            vec![(3, StartedAgain), (5, StartedAgain), (6, ContractChanged)],
            vec![(7, StoppedByPerson)],
            vec![],
        ];
        assert_eq!(
            tally(&histories),
            Summary {
                nobody: 2,
                total: 4,
                kinds: vec![
                    (StartedAgain, 2),
                    (ContractChanged, 1),
                    (StoppedByPerson, 1),
                ],
            }
        );
        assert_eq!(ContractChanged.name(), "contract changed");
        assert_eq!(StartedAgain.name(), "started again");
        assert_eq!(StoppedByPerson.name(), "stopped by a person");
    }
}
