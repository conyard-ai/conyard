//! One key at a time, without a terminal, and the live loop around it.

use crate::view;
use conyard_engine::overview::{self, Card, Overview};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The selected task and whether its details are open. No terminal state here.
#[derive(Debug, Default)]
pub struct App {
    pub selected: Option<i64>,
    pub details: bool,
}

impl App {
    /// Handles one key against `data`. Returns true when the user wants to leave.
    pub fn key(&mut self, data: &Overview, key: KeyEvent) -> bool {
        let groups = self.sync(data);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if ctrl => true,
            KeyCode::Char('q') if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => true,
            KeyCode::Enter if self.selected.is_some() => {
                self.details = !self.details;
                false
            }
            KeyCode::Esc => {
                self.details = false;
                false
            }
            KeyCode::Up | KeyCode::Char('k') if !ctrl => self.vertical(&groups, -1),
            KeyCode::Down | KeyCode::Char('j') if !ctrl => self.vertical(&groups, 1),
            KeyCode::Left | KeyCode::Char('h') if !ctrl => self.column(&groups, -1),
            KeyCode::Right | KeyCode::Char('l') if !ctrl => self.column(&groups, 1),
            _ => false,
        }
    }

    /// Keeps the selection on a card that still exists; closes details if it went away.
    pub fn sync<'a>(&mut self, data: &'a Overview) -> [Vec<&'a Card>; 6] {
        let groups = view::group(data);
        let cards: Vec<_> = groups.iter().flatten().collect();
        if !self
            .selected
            .is_some_and(|id| cards.iter().any(|c| c.id == id))
        {
            self.details = false;
            self.selected = cards.first().map(|c| c.id);
        }
        groups
    }

    fn position(&self, groups: &[Vec<&Card>]) -> Option<(usize, usize)> {
        let id = self.selected?;
        groups
            .iter()
            .enumerate()
            .find_map(|(col, cards)| cards.iter().position(|c| c.id == id).map(|row| (col, row)))
    }

    /// Moves within the selected column, stopping at its ends.
    fn vertical(&mut self, groups: &[Vec<&Card>], dir: isize) -> bool {
        if let Some((col, row)) = self.position(groups) {
            let cards = &groups[col];
            let next = (row as isize + dir).clamp(0, cards.len() as isize - 1) as usize;
            self.selected = Some(cards[next].id);
        }
        false
    }

    /// Moves to the nearest non-empty column, keeping the row when it fits.
    fn column(&mut self, groups: &[Vec<&Card>], dir: isize) -> bool {
        let Some((col, row)) = self.position(groups) else {
            return false;
        };
        let mut to = col as isize + dir;
        while (0..groups.len() as isize).contains(&to) && groups[to as usize].is_empty() {
            to += dir;
        }
        if (0..groups.len() as isize).contains(&to) {
            let cards = &groups[to as usize];
            self.selected = Some(cards[row.min(cards.len() - 1)].id);
        }
        false
    }
}

/// Reads the overview once a second, draws it, and leaves on q or Ctrl-C, or as soon as
/// `ended` says that somebody else wants it to end.
/// The terminal is restored on return, on error and on panic.
pub fn run(conyard_home: &Path, ended: &dyn Fn() -> bool) -> Result<(), String> {
    let _restore = restore_guard();
    let mut terminal = ratatui::init();
    let mut data = overview::read(conyard_home)?;
    let mut app = App::default();
    app.sync(&data);
    let mut last = Instant::now();
    while !ended() {
        terminal
            .draw(|f| {
                view::draw(f, &data, app.selected);
                if app.details {
                    view::draw_details(f, &data, app.selected);
                }
            })
            .map_err(|e| e.to_string())?;
        let wait = Duration::from_secs(1)
            .saturating_sub(last.elapsed())
            .min(Duration::from_millis(50));
        if event::poll(wait).map_err(|e| e.to_string())?
            && let Event::Key(key) = event::read().map_err(|e| e.to_string())?
            && key.kind == KeyEventKind::Press
            && app.key(&data, key)
        {
            return Ok(());
        }
        if last.elapsed() >= Duration::from_secs(1) {
            data = overview::read(conyard_home)?;
            app.sync(&data);
            last = Instant::now();
        }
    }
    Ok(())
}

/// Restores the terminal on unwind and on panic before the previous hook runs.
fn restore_guard() -> impl Drop {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            ratatui::restore();
        }
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        ratatui::restore();
        previous(info);
    }));
    Guard
}
