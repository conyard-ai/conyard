//! The worker chip and strip (#134, #135). Pure view models from data (docs/UI.md).

pub const STRIP_LABEL: &str = "Workers";
pub const LOCAL: &str = "local";
pub const HOSTED: &str = "hosted";

/// How a worker runs a task: Conyard's own agent, or another program.
pub const OWN_SYMBOL: &str = "◆";
pub const OWN_TEXT: &str = "Conyard's own agent";
pub const OTHER_SYMBOL: &str = "↗";
pub const OTHER_TEXT: &str = "through another program";
pub const REVIEWS_SYMBOL: &str = "◇";
pub const REVIEWS_TEXT: &str = "only reviews";

/// Headings of the three groups in the strip, each with its symbol (docs/UI.md).
pub const OWN_HEADING: &str = "◆ Conyard's own harness";
pub const OTHER_HEADING: &str = "↗ Through other programs";
pub const REVIEWS_HEADING: &str = "◇ Only reviews";

/// Symbol and screen-reader text of one worker's mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub symbol: &'static str,
    pub text: &'static str,
    pub key: &'static str,
}

/// A worker of Conyard's own agent, one that only reviews, or one that runs through another program.
pub fn mark(own_agent: bool, reviews_only: bool) -> Mark {
    if own_agent {
        Mark {
            symbol: OWN_SYMBOL,
            text: OWN_TEXT,
            key: "own",
        }
    } else if reviews_only {
        Mark {
            symbol: REVIEWS_SYMBOL,
            text: REVIEWS_TEXT,
            key: "reviews",
        }
    } else {
        Mark {
            symbol: OTHER_SYMBOL,
            text: OTHER_TEXT,
            key: "other",
        }
    }
}

/// Every worker state from docs/UI.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Working,
    Idle,
    Off,
    CoolingDown,
}

pub const ALL_STATES: [State; 4] = [State::Working, State::Idle, State::Off, State::CoolingDown];

impl State {
    /// Text word beside the dot; colour is never the only sign.
    pub fn word(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::Off => "off",
            Self::CoolingDown => "cooling down",
        }
    }

    /// Short key for `data-state`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::Off => "off",
            Self::CoolingDown => "cooling_down",
        }
    }

    /// Blue marks active work; amber marks what needs a person (docs/UI.md).
    pub fn tone(self) -> &'static str {
        match self {
            Self::Working => "work",
            Self::Idle | Self::Off | Self::CoolingDown => "muted",
        }
    }
}

/// Name, "local" or "hosted", the effort word, a mark, and a dot plus a word (docs/UI.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip<'a> {
    pub name: &'a str,
    pub tier: &'a str,
    pub effort: &'a str,
    pub word: &'a str,
    pub key: &'a str,
    pub tone: &'static str,
    pub mark: Mark,
}

/// Pure constructor: an own machine is "local", anything else is "hosted".
pub fn chip<'a>(
    name: &'a str,
    local: bool,
    own_agent: bool,
    reviews_only: bool,
    state: State,
) -> Chip<'a> {
    chip_with_effort(name, local, "default", own_agent, reviews_only, state)
}

/// Same, with the worker's effort from the overview.
pub fn chip_with_effort<'a>(
    name: &'a str,
    local: bool,
    effort: &'a str,
    own_agent: bool,
    reviews_only: bool,
    state: State,
) -> Chip<'a> {
    Chip {
        name,
        tier: if local { LOCAL } else { HOSTED },
        effort,
        word: state.word(),
        key: state.key(),
        tone: state.tone(),
        mark: mark(own_agent, reviews_only),
    }
}

/// One worker in the strip, with what it does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worker<'a> {
    pub chip: Chip<'a>,
    pub current: &'a str,
}

pub fn worker<'a>(
    name: &'a str,
    local: bool,
    own_agent: bool,
    reviews_only: bool,
    state: State,
    current: &'a str,
) -> Worker<'a> {
    Worker {
        chip: chip(name, local, own_agent, reviews_only, state),
        current,
    }
}

/// Same, with the worker's effort from the overview.
pub fn worker_with_effort<'a>(
    name: &'a str,
    local: bool,
    effort: &'a str,
    own_agent: bool,
    reviews_only: bool,
    state: State,
    current: &'a str,
) -> Worker<'a> {
    Worker {
        chip: chip_with_effort(name, local, effort, own_agent, reviews_only, state),
        current,
    }
}

/// One group of folded workers: its heading and small chips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group<'a> {
    pub key: &'static str,
    pub heading: &'a str,
    pub chips: Vec<Chip<'a>>,
}

/// A strip above the board: working tiles in one row, the rest in one closed fold (docs/UI.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strip<'a> {
    pub label: &'a str,
    /// Working workers as tiles, without headings.
    pub tiles: Vec<Worker<'a>>,
    /// Counts of the others by state, leaving out zeros, for the fold's summary.
    pub summary: String,
    /// The headed groups of other workers, leaving out an empty one.
    pub groups: Vec<Group<'a>>,
    /// One plain line why no worker is working, or `None` while a worker works.
    pub idle: Option<String>,
}

/// Group order of the chips inside the fold: idle, cooling down, then off.
fn strip_rank(chip: Chip<'_>) -> u8 {
    match chip.key {
        "working" => 0,
        "idle" => 1,
        "cooling_down" => 2,
        "off" => 3,
        _ => unreachable!("chip keys come from State::key"),
    }
}

/// Count the other workers by state, leaving out zeros: `8 idle, 1 cooling down, 1 off`.
fn summary(workers: &[Worker<'_>]) -> String {
    [State::Idle, State::CoolingDown, State::Off]
        .iter()
        .filter_map(|state| {
            let n = workers.iter().filter(|w| w.chip.key == state.key()).count();
            (n > 0).then(|| format!("{n} {}", state.word()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Split the non-working workers into the three headed groups, omitting an empty group.
fn groups<'a>(workers: &[Worker<'a>]) -> Vec<Group<'a>> {
    let mut out = Vec::new();
    for (key, heading) in [
        ("own", OWN_HEADING),
        ("other", OTHER_HEADING),
        ("reviews", REVIEWS_HEADING),
    ] {
        let mut chips: Vec<Chip<'a>> = workers
            .iter()
            .filter(|w| w.chip.key != "working" && w.chip.mark.key == key)
            .map(|w| w.chip)
            .collect();
        if chips.is_empty() {
            continue;
        }
        chips.sort_by_key(|c| strip_rank(*c));
        out.push(Group {
            key,
            heading,
            chips,
        });
    }
    out
}

/// Working workers as tiles first, then the others counted and grouped for the fold.
/// The given order is kept inside each state (stable sort).
pub fn strip<'a>(workers: Vec<Worker<'a>>) -> Strip<'a> {
    let tiles = workers
        .iter()
        .copied()
        .filter(|w| w.chip.key == "working")
        .collect();
    Strip {
        label: STRIP_LABEL,
        tiles,
        summary: summary(&workers),
        groups: groups(&workers),
        idle: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_have_words_keys_and_tones() {
        let words = "working idle off cooling down";
        assert_eq!(ALL_STATES.len(), 4);
        for state in ALL_STATES {
            assert!(!state.word().is_empty());
            assert!(words.contains(state.word()), "{state:?}");
            assert!(!state.key().contains(' '));
            assert!(["work", "muted"].contains(&state.tone()));
        }
    }

    #[test]
    fn chip_names_the_tier_and_the_state() {
        let local = chip("local-coder", true, true, false, State::Working);
        assert_eq!(
            (local.name, local.tier, local.word),
            ("local-coder", LOCAL, "working")
        );
        let hosted = chip("fast-hosted", false, false, false, State::CoolingDown);
        assert_eq!(
            (hosted.name, hosted.tier, hosted.word),
            ("fast-hosted", HOSTED, "cooling down")
        );
    }

    #[test]
    fn a_chip_marks_how_the_worker_runs() {
        let own = chip("own-w", true, true, false, State::Idle);
        assert_eq!(
            (own.mark.symbol, own.mark.text, own.mark.key),
            (OWN_SYMBOL, OWN_TEXT, "own")
        );
        let other = chip("other-w", false, false, false, State::Idle);
        assert_eq!(
            (other.mark.symbol, other.mark.text, other.mark.key),
            (OTHER_SYMBOL, OTHER_TEXT, "other")
        );
        let reviews = chip("review-w", false, false, true, State::Idle);
        assert_eq!(
            (reviews.mark.symbol, reviews.mark.text, reviews.mark.key),
            (REVIEWS_SYMBOL, REVIEWS_TEXT, "reviews")
        );
    }

    #[test]
    fn strip_groups_workers_with_working_tiles_before_chips() {
        let s = strip(vec![
            worker(
                "spare-local",
                true,
                true,
                false,
                State::Off,
                "off · no slot",
            ),
            worker("idle-hosted", false, false, false, State::Idle, "No task"),
            worker(
                "strong-hosted",
                false,
                false,
                false,
                State::CoolingDown,
                "52% window",
            ),
            worker(
                "own-coder",
                true,
                true,
                false,
                State::Working,
                "Task #311 running",
            ),
            worker(
                "fast-hosted",
                false,
                false,
                false,
                State::Working,
                "Task #313 checking",
            ),
            worker("idle-local", true, true, false, State::Idle, "No task"),
        ]);
        assert_eq!(s.label, STRIP_LABEL);
        assert_eq!(
            s.tiles
                .iter()
                .map(|w| (w.chip.name, w.current))
                .collect::<Vec<_>>(),
            [
                ("own-coder", "Task #311 running"),
                ("fast-hosted", "Task #313 checking")
            ]
        );
        assert_eq!(s.summary, "2 idle, 1 cooling down, 1 off");
        assert_eq!(
            s.groups
                .iter()
                .map(|g| (g.key, g.heading))
                .collect::<Vec<_>>(),
            [("own", OWN_HEADING), ("other", OTHER_HEADING)]
        );
        assert_eq!(
            s.groups[0].chips.iter().map(|c| c.name).collect::<Vec<_>>(),
            ["idle-local", "spare-local"]
        );
        assert_eq!(
            s.groups[1].chips.iter().map(|c| c.name).collect::<Vec<_>>(),
            ["idle-hosted", "strong-hosted"]
        );
    }

    #[test]
    fn strip_leaves_out_an_empty_group_and_keeps_idle_workers_as_chips() {
        let own = || worker("own-w", true, true, false, State::Idle, "No task");
        let other = || {
            worker(
                "other-w",
                false,
                false,
                false,
                State::CoolingDown,
                "52% window",
            )
        };
        for (list, want, sum) in [
            (vec![own(), own()], vec!["own"], "2 idle"),
            (vec![other()], vec!["other"], "1 cooling down"),
            (Vec::new(), Vec::new(), ""),
            (
                vec![own(), other()],
                vec!["own", "other"],
                "1 idle, 1 cooling down",
            ),
            (
                vec![worker("w", true, true, false, State::Working, "Task #1")],
                Vec::new(),
                "",
            ),
        ] {
            let s = strip(list);
            assert_eq!(s.groups.iter().map(|g| g.key).collect::<Vec<_>>(), want);
            assert_eq!(s.summary, sum);
            for group in &s.groups {
                assert!(!group.chips.is_empty(), "{group:?}");
            }
        }
        assert_eq!(strip(vec![own(), other()]).groups[0].chips[0].word, "idle");
    }

    #[test]
    fn strip_puts_one_worker_of_each_kind_in_its_own_group() {
        let s = strip(vec![
            worker("review-w", false, false, true, State::Idle, "No task"),
            worker("other-w", false, false, false, State::Idle, "No task"),
            worker("own-w", true, true, false, State::Idle, "No task"),
        ]);
        assert_eq!(
            s.groups
                .iter()
                .map(|g| (g.key, g.heading))
                .collect::<Vec<_>>(),
            [
                ("own", OWN_HEADING),
                ("other", OTHER_HEADING),
                ("reviews", REVIEWS_HEADING),
            ]
        );
        for (group, name, mark_key) in [
            (&s.groups[0], "own-w", "own"),
            (&s.groups[1], "other-w", "other"),
            (&s.groups[2], "review-w", "reviews"),
        ] {
            assert_eq!(group.chips.len(), 1, "{group:?}");
            assert_eq!(group.chips[0].name, name);
            assert_eq!(group.chips[0].mark.key, mark_key);
        }
    }
}
