//! The worker chip and strip (#134, #135). Pure view models from data (docs/UI.md).

pub const STRIP_LABEL: &str = "Workers";
pub const LOCAL: &str = "local";
pub const HOSTED: &str = "hosted";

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

/// Name, "local" or "hosted", and a dot plus a word (docs/UI.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip<'a> {
    pub name: &'a str,
    pub tier: &'a str,
    pub word: &'a str,
    pub key: &'a str,
    pub tone: &'static str,
}

/// Pure constructor: an own machine is "local", anything else is "hosted".
pub fn chip<'a>(name: &'a str, local: bool, state: State) -> Chip<'a> {
    Chip {
        name,
        tier: if local { LOCAL } else { HOSTED },
        word: state.word(),
        key: state.key(),
        tone: state.tone(),
    }
}

/// One worker in the strip, with what it does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worker<'a> {
    pub chip: Chip<'a>,
    pub current: &'a str,
}

pub fn worker<'a>(name: &'a str, local: bool, state: State, current: &'a str) -> Worker<'a> {
    Worker {
        chip: chip(name, local, state),
        current,
    }
}

/// A strip above the board lists all workers and what each does now (docs/UI.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strip<'a> {
    pub label: &'a str,
    pub workers: Vec<Worker<'a>>,
}

/// Group order of the strip: working first, then idle, cooling down and off.
fn strip_rank(chip: Chip<'_>) -> u8 {
    match chip.key {
        "working" => 0,
        "idle" => 1,
        "cooling_down" => 2,
        "off" => 3,
        _ => unreachable!("chip keys come from State::key"),
    }
}

/// Working workers first, then idle, cooling down and off.
/// The given order is kept inside each group (stable sort).
pub fn strip<'a>(workers: Vec<Worker<'a>>) -> Strip<'a> {
    let mut workers = workers;
    workers.sort_by_key(|w| strip_rank(w.chip));
    Strip {
        label: STRIP_LABEL,
        workers,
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
        let local = chip("local-coder", true, State::Working);
        assert_eq!(
            (local.name, local.tier, local.word),
            ("local-coder", LOCAL, "working")
        );
        let hosted = chip("fast-hosted", false, State::CoolingDown);
        assert_eq!(
            (hosted.name, hosted.tier, hosted.word),
            ("fast-hosted", HOSTED, "cooling down")
        );
    }

    #[test]
    fn strip_orders_working_then_idle_cooling_off_and_keeps_given_order() {
        let s = strip(vec![
            worker("spare-local", true, State::Off, "off · no slot"),
            worker("idle-hosted", false, State::Idle, "No task"),
            worker(
                "strong-hosted",
                false,
                State::CoolingDown,
                "52% window · ready 14:22",
            ),
            worker("local-coder", true, State::Working, "Task #311 running"),
            worker("fast-hosted", false, State::Working, "Task #313 checking"),
        ]);
        let names: Vec<&str> = s.workers.iter().map(|w| w.chip.name).collect();
        assert_eq!(
            names,
            [
                "local-coder",
                "fast-hosted",
                "idle-hosted",
                "strong-hosted",
                "spare-local"
            ]
        );
    }

    #[test]
    fn strip_holds_each_worker_and_its_current_task() {
        let s = strip(vec![
            worker("local-coder", true, State::Working, "Task #311"),
            worker("fast-hosted", false, State::Idle, "No task"),
        ]);
        assert_eq!(s.label, STRIP_LABEL);
        assert_eq!(s.workers.len(), 2);
        assert_eq!(s.workers[0].current, "Task #311");
        assert_eq!(s.workers[1].chip.tier, HOSTED);
    }
}
