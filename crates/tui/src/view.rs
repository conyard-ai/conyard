//! Turns an overview into lines and boxes. Pure functions only.

use conyard_engine::{
    overview::{Card, Overview, WorkerInfo},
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

const TITLES: [&str; 6] = [
    "Proposed",
    "Queued",
    "In progress",
    "Needs you",
    "Review",
    "Done",
];
const AMBER: Style = Style::new().fg(Color::Yellow);

/// The states of the columns, in TITLES order.
const TITLE_STATES: [State; 6] = [
    State::Proposed,
    State::Queued,
    State::Running,
    State::NeedsYou,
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
    frame.render_widget(Paragraph::new(workers(&data.workers)), area);
    let body = Rect::new(
        area.x,
        area.y.saturating_add(2),
        area.width,
        area.height.saturating_sub(2),
    );
    let groups = group(data);
    let narrow = area.width < 100;
    let focus = narrow.then(|| {
        selected
            .and_then(|id| groups.iter().position(|g| g.iter().any(|c| c.id == id)))
            .unwrap_or(0)
    });
    for (i, cards) in groups.iter().enumerate() {
        if focus.is_some_and(|f| i != f) {
            continue;
        }
        let base = area.width / TITLES.len() as u16;
        let x = if narrow {
            area.x
        } else {
            area.x + i as u16 * base
        };
        let w = if narrow || i + 1 == TITLES.len() {
            area.right() - x
        } else {
            base
        };
        draw_column(frame, body, x, i, cards, w, selected);
    }
}

fn draw_column(
    frame: &mut Frame,
    body: Rect,
    x: u16,
    i: usize,
    cards: &[&Card],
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
        .map(|c| {
            let is_sel = Some(c.id) == selected;
            let inner = w.saturating_sub(2 * u16::from(is_sel)) as usize;
            (is_sel, card_lines(c, is_sel, inner))
        })
        .collect();
    let sel_pos = items.iter().position(|(s, _)| *s);
    let sel_h = sel_pos.map(|p| items[p].1.len() as u16 + 2);
    let mut y = body.y.saturating_add(2);
    for (pos, (is_sel, lines)) in items.into_iter().enumerate() {
        let h = lines.len() as u16 + 2 * u16::from(is_sel);
        if pos > 0 && y < body.bottom() {
            y += 1;
        }
        if y + h > body.bottom()
            || (sel_pos.is_some_and(|p| pos < p) && y + h + 1 + sel_h.unwrap_or(0) > body.bottom())
        {
            continue;
        }
        let mut p = Paragraph::new(lines);
        if is_sel {
            p = p.block(Block::default().borders(Borders::ALL).border_style(AMBER));
        }
        frame.render_widget(p, Rect::new(x, y, w, h));
        y += h;
    }
}

/// One line: worker name, local or hosted, state, and current task.
fn workers(list: &[WorkerInfo]) -> String {
    if list.is_empty() {
        return "Workers: none".into();
    }
    let mut s = String::from("Workers: ");
    for (i, w) in list.iter().enumerate() {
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
            "{} {} {} {}",
            clean(&w.name),
            tier,
            clean(w.state),
            task
        ));
    }
    s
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
pub(crate) fn group(data: &Overview) -> [Vec<&Card>; 6] {
    let mut groups: [Vec<&Card>; 6] = Default::default();
    for c in &data.cards {
        let i = match c.state {
            State::Proposed => 0,
            State::Queued => 1,
            State::Running | State::Checking => 2,
            State::NeedsYou => 3,
            State::Review => 4,
            State::Merged => 5,
            State::Rejected | State::Cancelled => continue,
        };
        groups[i].push(c);
    }
    for g in &mut groups[..5] {
        g.sort_by_key(|c| (c.priority, c.id));
    }
    groups[5].sort_by(|a, b| {
        b.changed_at
            .cmp(&a.changed_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    groups
}

fn card_lines(c: &Card, selected: bool, width: usize) -> Vec<Line<'static>> {
    let colour = Style::new().fg(state_color(c.state));
    let mut out = vec![Line::from(vec![
        Span::raw(if selected { ">" } else { " " }),
        Span::raw(" "),
        Span::raw(state_dot(c.state).to_string()).style(colour),
        Span::raw(format!(" #{} P{}", c.id, c.priority)).style(colour),
        Span::raw(format!(" {}", c.state.name().replace('_', " "))).style(colour),
    ])];
    out.extend(fit(&c.goal, width, 2).into_iter().map(Line::raw));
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

/// Wraps cleaned text to at most `max` lines of `width` cells, marking a cut with `…`.
/// Width 0 fits nothing, so it returns no lines instead of looping forever.
fn fit(text: &str, width: usize, max: usize) -> Vec<String> {
    if width == 0 {
        return Vec::new();
    }
    let cut = |lines: &mut Vec<String>, width: usize| {
        let last = lines.last_mut().unwrap();
        while last.chars().count() >= width {
            last.pop();
        }
        last.push('…');
    };
    let mut lines = vec![String::new()];
    for word in clean(text).split_whitespace() {
        if word.chars().count() <= width {
            let line = lines.last_mut().unwrap();
            let sep = usize::from(!line.is_empty());
            if line.chars().count() + sep + word.chars().count() > width {
                if lines.len() == max {
                    cut(&mut lines, width);
                    return lines;
                }
                lines.push(String::new());
                lines.last_mut().unwrap().push_str(word);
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
                cut(&mut lines, width);
                return lines;
            }
            lines.push(String::new());
        }
        let mut rest = word;
        loop {
            let at = rest
                .char_indices()
                .nth(width)
                .map_or(rest.len(), |(i, _)| i);
            lines.last_mut().unwrap().push_str(&rest[..at]);
            rest = &rest[at..];
            if rest.is_empty() {
                break;
            }
            if lines.len() == max {
                cut(&mut lines, width);
                return lines;
            }
            lines.push(String::new());
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::fit;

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
}
