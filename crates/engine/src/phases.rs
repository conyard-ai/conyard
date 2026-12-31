//! Where the seconds of one merged task went, read from its recorded events.
//! Pure: it takes time and kind of events and reads neither database nor clock.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Phases {
    pub queue: i64,
    pub worker: i64,
    pub checks: i64,
    pub person: i64,
    pub to_pull_request: i64,
    pub to_merge: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Queue,
    Worker,
    Checks,
    Person,
    ToPullRequest,
    ToMerge,
}

impl Part {
    /// Which part the task is in after an event; unknown kinds leave it alone.
    fn after(kind: &str, current: Self) -> Self {
        match kind {
            "added" | "queued" | "postponed" | "limited" => Self::Queue,
            "running" => Self::Worker,
            "checking" => Self::Checks,
            "needs_you" => Self::Person,
            "review" | "publishing" => Self::ToPullRequest,
            "pull_request" => Self::ToMerge,
            _ => current,
        }
    }

    fn add(self, out: &mut Phases, seconds: i64) {
        match self {
            Self::Queue => out.queue = out.queue.saturating_add(seconds),
            Self::Worker => out.worker = out.worker.saturating_add(seconds),
            Self::Checks => out.checks = out.checks.saturating_add(seconds),
            Self::Person => out.person = out.person.saturating_add(seconds),
            Self::ToPullRequest => {
                out.to_pull_request = out.to_pull_request.saturating_add(seconds)
            }
            Self::ToMerge => out.to_merge = out.to_merge.saturating_add(seconds),
        }
    }
}

/// Seconds in each part of the way of one task, or None if it was never merged.
/// The time between two events belongs to the part after the earlier event.
/// After `merged` nothing counts, and time that runs backwards counts as 0.
pub fn phases(events: &[(i64, &str)]) -> Option<Phases> {
    let end = events.iter().position(|(_, kind)| *kind == "merged")?;
    let mut out = Phases::default();
    let mut part = Part::Queue;
    // The latest time so far. When the clock was set back, no second counts twice.
    let mut latest = events[0].0;
    for pair in events[..=end].windows(2) {
        part = Part::after(pair[0].1, part);
        part.add(&mut out, pair[1].0.saturating_sub(latest).max(0));
        latest = latest.max(pair[1].0);
    }
    Some(out)
}

/// The middle value and the value that nine of ten do not exceed (nearest rank).
/// None when there are no values.
pub fn middle_and_slow(values: &[i64]) -> Option<(i64, i64)> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let lo = sorted[(n - 1) / 2];
    let hi = sorted[n / 2];
    let middle = ((lo as i128 + hi as i128) / 2) as i64;
    let slow = sorted[(9 * n).div_ceil(10) - 1];
    Some((middle, slow))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_way_splits_the_seconds() {
        let events = [
            (0, "added"),
            (5, "queued"),
            (20, "running"),
            (80, "checking"),
            (90, "review"),
            (100, "publishing"),
            (110, "pull_request"),
            (200, "merged"),
        ];
        assert_eq!(
            phases(&events),
            Some(Phases {
                queue: 20,
                worker: 60,
                checks: 10,
                person: 0,
                to_pull_request: 20,
                to_merge: 90,
            })
        );
    }

    #[test]
    fn a_repair_round_and_a_person_stop_split_the_seconds() {
        let events = [
            (0, "added"),
            (5, "limited"),
            (10, "postponed"),
            (20, "running"),
            (60, "checking"),
            (70, "needs_you"),
            (100, "running"),
            (130, "checking"),
            (125, "checking"),
            (135, "running"),
            (170, "checking"),
            (180, "publishing"),
            (190, "pull_request"),
            (210, "merged"),
            (900, "updated"),
        ];
        assert_eq!(
            phases(&events),
            Some(Phases {
                queue: 20,
                worker: 105,
                checks: 25,
                person: 30,
                to_pull_request: 10,
                to_merge: 20,
            })
        );
    }

    #[test]
    fn an_unknown_kind_leaves_the_part_as_it_is() {
        let events = [
            (0, "added"),
            (10, "running"),
            (20, "mystery"),
            (40, "checking"),
            (50, "merged"),
        ];
        assert_eq!(
            phases(&events),
            Some(Phases {
                queue: 10,
                worker: 30,
                checks: 10,
                ..Phases::default()
            })
        );
    }

    #[test]
    fn no_merge_gives_none() {
        assert_eq!(
            phases(&[(0, "added"), (10, "running"), (20, "checking")]),
            None
        );
        assert_eq!(phases(&[]), None);
    }

    #[test]
    fn middle_and_slow_for_one_and_ten_values() {
        assert_eq!(middle_and_slow(&[]), None);
        assert_eq!(middle_and_slow(&[7]), Some((7, 7)));
        let ten: Vec<i64> = (1..=10).collect();
        assert_eq!(middle_and_slow(&ten), Some((5, 9)));
    }
}
