//! Code review steps and findings in the task panel (docs/UI.md).
//! Pure view model over the review answer, reader and kept readings of a Story.

use conyard_engine::{
    queue::{
        CodeReview,
        reviews::{self, Did},
    },
    story::Story,
};

use super::panel::{Time, base, time};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// One sentence on how the newest commit stands.
    pub line: String,
    /// When the reader started, while someone is reading.
    pub reading: Option<Time>,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Position in `kept`; 0 is the newest and the only one open.
    pub n: usize,
    pub commit: String,
    pub by: String,
    pub steps: Vec<Step>,
    pub findings: Option<reviews::Findings>,
    pub broke_off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub at: Time,
    pub text: String,
}

pub fn section(story: &Story) -> Option<Section> {
    let src = &story.code_review;
    if src.answer.is_none() && src.kept.is_empty() {
        return None;
    }
    let from = base(story);
    let active = src.reading.is_some();
    Some(Section {
        line: line(story),
        reading: src.reading.as_ref().map(|(_, at)| time(*at, from)),
        entries: src
            .kept
            .iter()
            .enumerate()
            .map(|(n, k)| entry(k, n, active, from))
            .collect(),
    })
}

fn line(story: &Story) -> String {
    let src = &story.code_review;
    if let Some((name, _)) = &src.reading {
        let newest = src.kept.first();
        let mut text = match newest {
            Some(k) => format!("{name} reads commit {}", short(&k.commit)),
            None => format!("{name} reads the code"),
        };
        if let Some((n, of)) = newest.and_then(part) {
            text.push_str(&format!(", part {n} of {of}"));
        }
        return text;
    }
    match src.answer {
        None | Some(CodeReview::Waiting) => "The newest commit was not read yet.".into(),
        Some(CodeReview::Read(None)) => "Only a part of the newest commit was read.".into(),
        Some(CodeReview::Read(Some(0))) => "The newest commit was read. Nothing was found.".into(),
        Some(CodeReview::Read(Some(1))) => {
            "The newest commit was read: 1 finding. Nobody has proved it yet.".into()
        }
        Some(CodeReview::Read(Some(n))) => {
            format!("The newest commit was read: {n} findings. Nobody has proved them yet.")
        }
    }
}

fn part(k: &reviews::Kept) -> Option<(usize, usize)> {
    k.steps.iter().rev().find_map(|s| match s.did {
        Did::Part { n, of } => Some((n, of)),
        _ => None,
    })
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

fn entry(k: &reviews::Kept, n: usize, is_reading: bool, from: i64) -> Entry {
    let steps = k
        .steps
        .iter()
        .map(|s| Step {
            at: time(s.at, from),
            text: did(&s.did),
        })
        .collect();
    let ended = matches!(
        k.steps.last().map(|s| &s.did),
        Some(Did::Posted | Did::Stopped { .. })
    );
    Entry {
        n,
        commit: short(&k.commit),
        by: k.by.clone(),
        broke_off: !ended && !(is_reading && n == 0),
        steps,
        findings: k.findings.clone(),
    }
}

fn did(d: &Did) -> String {
    match d {
        Did::Started => "started".into(),
        Did::Part { n, of } => format!("reads part {n} of {of}"),
        Did::Read => "finished reading".into(),
        Did::Posted => "posted".into(),
        Did::Stopped { why } => format!("stopped: {why}"),
    }
}
