//! Pure view models for buttons, badges, the mark, and empty and error parts (#119).
//! Reads queue states, never writes them (docs/UI.md layers).

use conyard_engine::queue;

/// Every task state. `state_label` matches them all.
pub const ALL_STATES: [queue::State; 9] = [
    queue::State::Proposed,
    queue::State::Queued,
    queue::State::Running,
    queue::State::Checking,
    queue::State::Review,
    queue::State::Merged,
    queue::State::Rejected,
    queue::State::NeedsYou,
    queue::State::Cancelled,
];

pub const EMPTY_COLUMN: &str = "No tasks in this column";
pub const ERROR_MESSAGE: &str = "Something went wrong";
pub const REFRESH: &str = "Refresh";
pub const TRY_AGAIN: &str = "Try again";
pub const MARK_TITLE: &str = "Conyard";

/// Text word beside the dot; colour is never the only sign.
pub fn state_label(state: queue::State) -> &'static str {
    use queue::State::*;
    match state {
        Proposed => "Proposed",
        Queued => "Queued",
        Running => "Running",
        Checking => "Checking",
        Review => "Ready for review",
        Merged => "Merged",
        Rejected => "Rejected",
        NeedsYou => "Needs you",
        Cancelled => "Cancelled",
    }
}

/// Amber marks what needs a person; blue marks active work.
pub fn state_tone(state: queue::State) -> &'static str {
    use queue::State::*;
    match state {
        Proposed | NeedsYou => "amber",
        Running | Checking => "work",
        Review | Merged => "ok",
        Rejected => "bad",
        Queued | Cancelled => "muted",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge<'a> {
    pub word: &'a str,
    pub key: &'a str,
    pub tone: &'static str,
}

pub fn state_badge(state: queue::State) -> Badge<'static> {
    Badge {
        word: state_label(state),
        key: state.name(),
        tone: state_tone(state),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Danger,
    Icon,
}

impl ButtonKind {
    pub fn class(self) -> &'static str {
        match self {
            Self::Primary => "btn--primary",
            Self::Secondary => "btn--secondary",
            Self::Danger => "btn--danger",
            Self::Icon => "btn--icon",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button<'a> {
    pub label: &'a str,
    pub name: &'a str,
    pub class: &'static str,
}

pub fn button<'a>(label: &'a str, kind: ButtonKind) -> Button<'a> {
    Button {
        label,
        name: label,
        class: kind.class(),
    }
}

pub fn icon_button<'a>(glyph: &'a str, name: &'a str) -> Button<'a> {
    Button {
        label: glyph,
        name,
        class: ButtonKind::Icon.class(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark<'a> {
    pub title: &'a str,
}

pub fn mark() -> Mark<'static> {
    Mark { title: MARK_TITLE }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Empty<'a> {
    pub message: &'a str,
    pub button: Button<'a>,
}

pub fn empty<'a>(message: &'a str, action: &'a str) -> Empty<'a> {
    Empty {
        message,
        button: button(action, ButtonKind::Secondary),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error<'a> {
    pub message: &'a str,
    pub button: Button<'a>,
}

pub fn error<'a>(message: &'a str, action: &'a str) -> Error<'a> {
    Error {
        message,
        button: button(action, ButtonKind::Primary),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_have_words_and_tones() {
        for state in ALL_STATES {
            let b = state_badge(state);
            assert_eq!((b.word, b.key), (state_label(state), state.name()));
            assert!(!b.word.is_empty() && !b.word.contains('_'));
            assert!(["amber", "work", "ok", "bad", "muted"].contains(&b.tone));
        }
    }

    #[test]
    fn controls_have_names_and_recovery() {
        for kind in [
            ButtonKind::Primary,
            ButtonKind::Secondary,
            ButtonKind::Danger,
            ButtonKind::Icon,
        ] {
            assert_eq!(button("Approve", kind).name, "Approve");
        }
        assert_eq!(
            icon_button("×", "Close task panel").name,
            "Close task panel"
        );
        assert_eq!(empty(EMPTY_COLUMN, REFRESH).button.name, REFRESH);
        assert_eq!(error(ERROR_MESSAGE, TRY_AGAIN).button.name, TRY_AGAIN);
        assert_eq!(mark().title, "Conyard");
    }
}
