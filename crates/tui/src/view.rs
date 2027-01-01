//! Turns an overview into lines and boxes. Pure functions only.

use conyard_engine::{
    overview::{Card, Held, Overview, WorkerInfo, idle_line},
    queue::State,
    waits,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
};

const TITLES: [&str; 7] = [
    "Proposed",
    "Queued",
    "In progress",
    "Needs you",
    "Code review",
    "Ready for you",
    "Done",
];
const AMBER: Style = Style::new().fg(Color::Yellow);

/// The place of `Code review` in TITLES.
const CODE_REVIEW: usize = 4;
/// The states of the columns, in TITLES order.
const TITLE_STATES: [State; 7] = [
    State::Proposed,
    State::Queued,
    State::Running,
    State::NeedsYou,
    State::Review,
    State::Review,
    State::Merged,
];

/// One colour per state (docs/UI.md, "State colour and movement").
fn state_color(state: State) -> Color {
    match state {
        State::Queued | State::Cancelled => Color::Gray,
        State::Running | State::Checking => Color::Blue,
        // A proposed task waits for the user too.
        State::Proposed | State::NeedsYou => Color::Yellow,
        State::Review | State::Merged => Color::Green,
        State::Rejected => Color::Red,
    }
}

/// A card that runs has a filled dot, every other an empty one.
fn state_dot(state: State) -> char {
    if matches!(state, State::Running | State::Checking) {
        '●'
    } else {
        '○'
    }
}

/// Draws the worker strip and the board. Selection is a border and a `>` sign.
pub fn draw(frame: &mut Frame, data: &Overview, selected: Option<i64>) {
    let area = frame.area();
    if area.area() == 0 {
        return;
    }
    let mut header: Vec<Line<'static>> = Vec::new();
    let head = workers(data);
    let mut worker_lines = head.lines();
    header.push(Line::raw(
        worker_lines.next().unwrap_or_default().to_string(),
    ));
    let broken: Vec<Line<'static>> = data
        .broken
        .iter()
        .flat_map(|line| fit(line, area.width as usize, 1))
        .map(|line| Line::styled(line, AMBER))
        .collect();
    let extra = broken.len() as u16;
    header.extend(broken);
    header.extend(worker_lines.map(|line| Line::raw(line.to_string())));
    frame.render_widget(Paragraph::new(header), area);
    let body = Rect::new(
        area.x,
        area.y.saturating_add(2 + extra),
        area.width,
        area.height.saturating_sub(2 + extra),
    );
    let groups = group(data);
    let narrow = area.width < 100;
    let focus = narrow.then(|| {
        selected
            .and_then(|id| groups.iter().position(|g| g.iter().any(|c| c.id == id)))
            .unwrap_or(0)
    });
    // Without a reviewer nothing can wait for one, so the other columns keep that room.
    // A card that waits for GitHub's checks stands there too, so it is never hidden.
    let shown: Vec<usize> = (0..TITLES.len())
        .filter(|i| *i != CODE_REVIEW || data.has_reviewer() || !groups[*i].is_empty())
        .collect();
    let base = area.width / shown.len() as u16;
    for (at, &i) in shown.iter().enumerate() {
        if focus.is_some_and(|f| i != f) {
            continue;
        }
        let x = if narrow {
            area.x
        } else {
            area.x + at as u16 * base
        };
        let w = if narrow || at + 1 == shown.len() {
            area.right() - x
        } else {
            base
        };
        let cards: Vec<(&Card, Option<Held>)> =
            groups[i].iter().map(|&c| (c, data.held(c))).collect();
        draw_column(frame, body, x, i, &cards, w, selected);
    }
}

fn draw_column(
    frame: &mut Frame,
    body: Rect,
    x: u16,
    i: usize,
    cards: &[(&Card, Option<Held>)],
    w: u16,
    selected: Option<i64>,
) {
    frame.render_widget(
        Paragraph::new(Line::raw(format!("{} ({})", TITLES[i], cards.len())))
            .style(Style::new().fg(state_color(TITLE_STATES[i])))
            .block(Block::default().borders(Borders::BOTTOM)),
        Rect::new(x, body.y, w, body.height.min(2)),
    );
    let items: Vec<_> = cards
        .iter()
        .map(|(c, held)| {
            let is_sel = Some(c.id) == selected;
            let inner = w.saturating_sub(2 * u16::from(is_sel)) as usize;
            (is_sel, card_lines(c, is_sel, inner, held.as_ref()))
        })
        .collect();
    let sel_pos = items.iter().position(|(s, _)| *s);
    let sel_h = sel_pos.map(|p| items[p].1.len() as u16 + 2);
    // The place of each card that fits above this line, as its number and its row.
    // A skipped card adds no row, and the gap between two cards exists only once a card was placed.
    let place = |bottom: u16| {
        let mut placed = Vec::new();
        let mut y = body.y.saturating_add(2);
        for (pos, (is_sel, lines)) in items.iter().enumerate() {
            let h = lines.len() as u16 + 2 * u16::from(*is_sel);
            let at = y + u16::from(!placed.is_empty() && y < bottom);
            if at + h > bottom
                || (sel_pos.is_some_and(|p| pos < p) && at + h + 1 + sel_h.unwrap_or(0) > bottom)
            {
                continue;
            }
            placed.push((pos, at));
            y = at + h;
        }
        placed
    };
    let shows_selected = |placed: &[(usize, u16)]| placed.iter().any(|(pos, _)| items[*pos].0);
    let mut placed = place(body.bottom());
    // The count of the hidden cards stands on the last line, but it never costs the selected
    // card its place: the title says how many cards there are.
    let footer_y = body.bottom().saturating_sub(1);
    let mut counted = false;
    if placed.len() < items.len() && body.height > 2 {
        let above = place(footer_y);
        if shows_selected(&above) || !shows_selected(&placed) {
            placed = above;
            counted = true;
        }
    }
    let hidden = items.len() - placed.len();
    for (pos, y) in placed {
        let (is_sel, lines) = &items[pos];
        let mut p = Paragraph::new(lines.clone());
        if *is_sel {
            p = p.block(Block::default().borders(Borders::ALL).border_style(AMBER));
        }
        let h = lines.len() as u16 + 2 * u16::from(*is_sel);
        frame.render_widget(p, Rect::new(x, y, w, h));
    }
    if counted {
        frame.render_widget(
            Paragraph::new(Line::raw(format!("+{hidden} more"))),
            Rect::new(x, footer_y, w, 1),
        );
    }
}

/// One line: kind symbol, worker name, local or hosted, state and current task; the effort of each stands at the end
/// for each working worker, then the idle and off workers counted by state.
/// A short key at the end explains the symbols when more than one kind is shown.
/// While nothing runs or checks, the row below says why no queued task can start: at the
/// end of the first one it would be cut off as soon as there are a few workers.
fn workers(data: &Overview) -> String {
    let list = &data.workers;
    if list.is_empty() {
        return "Workers: none".into();
    }
    let working: Vec<_> = list.iter().filter(|w| w.state == "working").collect();
    let counts = counts_by_state(list);
    let mut s = String::from("Workers: ");
    if working.is_empty() {
        s.push_str(&counts);
    } else {
        for (i, w) in working.iter().enumerate() {
            if i > 0 {
                s.push_str("  |  ");
            }
            let tier = if w.local { "local" } else { "hosted" };
            let tasks: Vec<String> = w.tasks.iter().map(|id| format!("#{id}")).collect();
            let task = if tasks.is_empty() {
                "-".to_string()
            } else {
                tasks.join(" ")
            };
            s.push_str(&format!(
                "{}{} {} {} {}",
                kind(w),
                clean(&w.name),
                tier,
                clean(w.state),
                task
            ));
        }
        // Before the key of the symbols: a narrow window cuts off the end first.
        if !counts.is_empty() {
            s.push_str(&format!("  |  {counts}"));
        }
        let own = working.iter().any(|w| w.own_agent);
        let reviews = working.iter().any(|w| !w.own_agent && w.reviews_only);
        let other = working.iter().any(|w| !w.own_agent && !w.reviews_only);
        let kinds = [
            (own, "◆ own agent"),
            (other, "↗ other program"),
            (reviews, "◇ only reviews"),
        ];
        let shown: Vec<&str> = kinds
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, text)| *text)
            .collect();
        if shown.len() > 1 {
            s.push_str(&format!(" · {}", shown.join("  ")));
        }
        // Last of all, because everything before it matters more in a narrow window.
        let efforts: Vec<String> = (working.iter())
            .map(|w| format!("{} {}", clean(&w.name), clean(&w.effort)))
            .collect();
        s.push_str(&format!("  |  effort: {}", efforts.join(", ")));
    }
    if let Some(line) = idle_line(&data.cards) {
        s.push('\n');
        s.push_str(&line);
    }
    s
}

/// Count the workers that do not work by state, leaving out zeros: `3 idle, 2 off`.
fn counts_by_state(list: &[WorkerInfo]) -> String {
    ["idle", "cooling down", "off"]
        .iter()
        .filter_map(|state| {
            let n = list.iter().filter(|w| w.state == *state).count();
            (n > 0).then(|| format!("{n} {state}"))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The symbol before a worker name: Conyard's own agent, a reviewer, or another program.
fn kind(w: &WorkerInfo) -> &'static str {
    if w.own_agent {
        "◆ "
    } else if w.reviews_only {
        "◇ "
    } else {
        "↗ "
    }
}

/// Draws the details of the selected card over the board.
pub fn draw_details(frame: &mut Frame, data: &Overview, selected: Option<i64>) {
    let area = frame.area();
    let Some(c) = selected.and_then(|id| data.cards.iter().find(|c| c.id == id)) else {
        return;
    };
    let w = area.width.saturating_mul(3) / 4;
    let h = area.height.saturating_mul(3) / 4;
    let rect = Rect::new(
        area.x + area.width.saturating_sub(w) / 2,
        area.y + area.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(detail_lines(c, rect.width.saturating_sub(2) as usize)).block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Task #{} ", c.id))
                .border_style(AMBER),
        ),
        rect,
    );
}

fn detail_lines(c: &Card, width: usize) -> Vec<Line<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let field = |label: &str, text: &str| {
        let text = clean(text);
        let value = if text.is_empty() { "-" } else { text.as_str() };
        fit(&format!("{label}: {value}"), width, 3)
    };
    let mut out: Vec<Line<'static>> = field("Goal", &c.goal)
        .into_iter()
        .chain(field("Done when", &c.done_when))
        .chain(field("Reason", c.reason.as_deref().unwrap_or("-")))
        .map(Line::raw)
        .collect();
    out.push(Line::raw(""));
    out.push(Line::raw("Recent steps:"));
    if c.recent_steps.is_empty() {
        out.push(Line::raw("  -"));
    }
    for (i, step) in c.recent_steps.iter().enumerate() {
        out.extend(
            fit(&format!("  {}. {}", i + 1, clean(step)), width, 2)
                .into_iter()
                .map(Line::raw),
        );
    }
    out
}

/// Columns in docs/UI.md order: priority then id, Done newest first.
/// A card in review stands under Needs you when GitHub's checks failed, under Code review
/// when they still run or are not known yet, and where the code review puts it otherwise.
pub(crate) fn group(data: &Overview) -> [Vec<&Card>; 7] {
    let mut groups: [Vec<&Card>; 7] = Default::default();
    for c in &data.cards {
        let i = match c.state {
            State::Proposed => 0,
            State::Queued => 1,
            State::Running | State::Checking => 2,
            State::NeedsYou => 3,
            State::Review => match data.held(c) {
                Some(Held::Failed(_)) => 3,
                Some(Held::Waits(_)) => CODE_REVIEW,
                None if data.waits_for_code_review(c) => CODE_REVIEW,
                None => 5,
            },
            State::Merged => 6,
            State::Rejected | State::Cancelled => continue,
        };
        groups[i].push(c);
    }
    for g in &mut groups[..6] {
        g.sort_by_key(|c| (c.priority, c.id));
    }
    groups[6].sort_by(|a, b| {
        b.changed_at
            .cmp(&a.changed_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    groups
}

/// One card. `held` says why GitHub's checks hold it up, and stands as one line below the goal.
fn card_lines(c: &Card, selected: bool, width: usize, held: Option<&Held>) -> Vec<Line<'static>> {
    let colour = Style::new().fg(state_color(c.state));
    let mut out = vec![Line::from(vec![
        Span::raw(if selected { ">" } else { " " }),
        Span::raw(" "),
        Span::raw(state_dot(c.state).to_string()).style(colour),
        Span::raw(format!(" #{} P{}", c.id, c.priority)).style(colour),
        Span::raw(format!(" {}", c.state.name().replace('_', " "))).style(colour),
    ])];
    out.extend(fit(&c.goal, width, 2).into_iter().map(Line::raw));
    if let Some(held) = held {
        let (words, style) = match held {
            Held::Failed(text) => (text.as_str(), AMBER),
            Held::Waits(text) => (text.as_str(), Style::new().fg(Color::Gray)),
        };
        out.extend(
            fit(words, width, 1)
                .into_iter()
                .map(|l| Line::styled(l, style)),
        );
    }
    let active = matches!(c.state, State::Running | State::Checking);
    if active && let Some(step) = &c.step {
        out.extend(fit(step, width, 1).into_iter().map(Line::raw));
    }
    if active && let Some(s) = c.seconds {
        out.push(Line::raw(format!("{}m {:02}s", s / 60, s % 60)));
    }
    if c.state == State::Queued
        && let Some(line) = c.waits.as_ref().and_then(waits::words)
    {
        let quiet = Style::new().fg(Color::Gray);
        out.extend(
            fit(&line, width, 1)
                .into_iter()
                .map(|l| Line::raw(l).style(quiet)),
        );
    }
    let footer = match &c.worker {
        Some(w) => format!(
            "{}{}",
            clean(w),
            c.local
                .map_or(String::new(), |l| if l { " local" } else { " hosted" }
                    .into())
        ),
        None => "-".into(),
    };
    out.extend(fit(&footer, width, 1).into_iter().map(Line::raw));
    out
}

/// Removes control characters so goals and steps cannot move or hide text.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Display width in terminal cells, as ratatui measures it.
fn cells(s: &str) -> usize {
    Span::raw(s).width()
}

/// Wraps cleaned text to at most `max` lines of `width` cells, marking a cut with `…`.
/// Width or line limit 0 fits nothing, so it returns no lines instead of looping forever.
fn fit(text: &str, width: usize, max: usize) -> Vec<String> {
    if width == 0 || max == 0 {
        return Vec::new();
    }
    let cut = |lines: &mut Vec<String>| {
        let last = lines.last_mut().unwrap();
        while cells(last) + cells("…") > width {
            last.pop();
        }
        last.push('…');
    };
    let mut lines = vec![String::new()];
    for word in clean(text).split_whitespace() {
        if cells(word) <= width {
            let line = lines.last_mut().unwrap();
            let sep = usize::from(!line.is_empty());
            if cells(line) + sep + cells(word) > width {
                if lines.len() == max {
                    cut(&mut lines);
                    return lines;
                }
                lines.push(word.to_string());
            } else {
                if sep == 1 {
                    line.push(' ');
                }
                line.push_str(word);
            }
            continue;
        }
        if !lines.last().unwrap().is_empty() {
            if lines.len() == max {
                cut(&mut lines);
                return lines;
            }
            lines.push(String::new());
        }
        let mut rest = word;
        loop {
            let mut take = 0;
            for (i, ch) in rest.char_indices() {
                let end = i + ch.len_utf8();
                // Measured together, because a sign can widen the one before it.
                if cells(&rest[..end]) > width {
                    break;
                }
                take = end;
            }
            if take == 0 {
                // One character is wider than the whole line, so the mark stands for it.
                take = rest.chars().next().unwrap().len_utf8();
                lines.last_mut().unwrap().push('…');
            } else {
                lines.last_mut().unwrap().push_str(&rest[..take]);
            }
            // What is left of a split sign takes no cell and needs no line of its own.
            rest =
                rest[take..].trim_start_matches(|c: char| cells(c.encode_utf8(&mut [0; 4])) == 0);
            if rest.is_empty() {
                break;
            }
            if lines.len() == max {
                cut(&mut lines);
                return lines;
            }
            lines.push(String::new());
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{cells, fit};

    #[test]
    fn fit_at_width_zero_returns_no_lines() {
        for text in ["wonderful", "one two three", ""] {
            assert!(fit(text, 0, 2).is_empty(), "{text:?}");
            assert!(fit(text, 0, 3).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn fit_at_width_one_keeps_one_cell_and_cuts_to_only_the_sign() {
        assert_eq!(
            fit("wonderful", 1, 2),
            vec!["w".to_string(), "…".to_string()]
        );
        assert_eq!(
            fit("one two three", 1, 2),
            vec!["o".to_string(), "…".to_string()]
        );
        assert_eq!(fit("", 1, 2), vec![String::new()]);
    }

    #[test]
    fn fit_at_width_two_wraps_and_marks_the_cut() {
        assert_eq!(
            fit("wonderful", 2, 2),
            vec!["wo".to_string(), "n…".to_string()]
        );
        assert_eq!(
            fit("one two three", 2, 2),
            vec!["on".to_string(), "e…".to_string()]
        );
        assert_eq!(fit("", 2, 2), vec![String::new()]);
    }

    #[test]
    fn fit_measures_wide_characters_by_cells() {
        assert_eq!(fit("中文", 4, 2), vec!["中文".to_string()]);
        assert_eq!(fit("中文", 3, 2), vec!["中".to_string(), "文".to_string()]);
        assert_eq!(
            fit("中文中文", 3, 2),
            vec!["中".to_string(), "文…".to_string()]
        );
        assert!(fit("中文中文", 3, 2).iter().all(|l| cells(l) <= 3));
    }

    #[test]
    fn fit_mixes_wide_characters_and_letters() {
        assert_eq!(
            fit("a中文b", 4, 2),
            vec!["a中".to_string(), "文b".to_string()]
        );
        assert_eq!(fit("a中 b", 3, 2), vec!["a中".to_string(), "b".to_string()]);
        assert!(fit("a中 b", 3, 2).iter().all(|l| cells(l) <= 3));
    }

    #[test]
    fn fit_marks_a_character_wider_than_the_line_without_looping() {
        assert_eq!(fit("中a", 1, 2), vec!["…".to_string(), "a".to_string()]);
        assert_eq!(fit("中文a", 1, 2), vec!["…".to_string(), "…".to_string()]);
        assert_eq!(fit("中", 1, 2), vec!["…".to_string()]);
    }

    #[test]
    fn fit_measures_a_sign_that_widens_the_one_before_it() {
        for text in ["⚠\u{fe0f}", "🇸⚠\u{fe0f}", "a⚠\u{fe0f}b", "e\u{301}e\u{301}"] {
            for width in 1..5 {
                let lines = fit(text, width, 9);
                assert!(
                    lines.iter().all(|l| (1..=width).contains(&cells(l))),
                    "{text:?} {width} {lines:?}"
                );
            }
        }
        assert_eq!(fit("e\u{301}e\u{301}", 1, 2), vec!["e\u{301}"; 2]);
    }

    #[test]
    fn fit_at_zero_lines_returns_no_lines() {
        for text in ["中文中文", "one two three", ""] {
            assert!(fit(text, 4, 0).is_empty(), "{text:?}");
        }
    }
}
