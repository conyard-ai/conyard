//! Live updates: a new board or task panel whenever its data changed.

use super::AppState;
use crate::view;
use axum::{
    Extension,
    extract::{Path as UrlPath, State},
    http::StatusCode,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use conyard_engine::{overview, story};
use futures_util::stream;
use std::{convert::Infallible, path::PathBuf, time::Duration};

const LOOK_EVERY: Duration = Duration::from_secs(1);

/// Sends the board at once, then after every change. Ends when the session ends.
pub async fn events(
    State(state): State<AppState>,
    Extension(session): Extension<String>,
) -> Response {
    pulse(state, session, |home| {
        let data = overview::read(&home)?;
        // Elapsed times change every second, but that is no news: the page counts by itself.
        let mut still = data.clone();
        still.cards.iter_mut().for_each(|c| {
            c.seconds = None;
            c.waiting = None;
        });
        Ok((view::board::live(&still)?, view::board::live(&data)?))
    })
}

/// Sends the task panel at once, then after every change.
pub async fn task_events(
    State(state): State<AppState>,
    Extension(session): Extension<String>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let Ok(id) = id.parse::<i64>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    pulse(state, session, move |home| {
        let html = view::panel::live(&story::read(&home, id)?)?;
        Ok((html.clone(), html))
    })
}

/// Makes a fragment every second and sends it when it changed. `make` gives two versions: one
/// without running clocks, only to compare, and the one that is sent.
fn pulse<M>(state: AppState, session: String, make: M) -> Response
where
    M: Fn(PathBuf) -> Result<(String, String), String> + Clone + Send + 'static,
{
    let start = (state.home, state.auth, session, make, String::new());
    let html = stream::unfold(start, |(home, auth, session, make, mut last)| async move {
        loop {
            if !last.is_empty() {
                tokio::time::sleep(LOOK_EVERY).await;
            }
            if !auth.is_valid(&session) {
                return None;
            }
            let made = {
                let home = home.clone();
                let make = make.clone();
                tokio::task::spawn_blocking(move || make(home))
            };
            // A database that is busy for a moment is read again a second later.
            let Ok(Ok((next, html))) = made.await else {
                last.push(' ');
                continue;
            };
            if next != last {
                let event = Event::default().json_data(html).unwrap_or_default();
                return Some((
                    Ok::<_, Infallible>(event),
                    (home, auth, session, make, next),
                ));
            }
        }
    });
    Sse::new(html)
        .keep_alive(KeepAlive::default())
        .into_response()
}
