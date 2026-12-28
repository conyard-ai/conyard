//! Live updates: a new board whenever something on it changed.

use super::AppState;
use crate::view;
use axum::{
    Extension,
    extract::State,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use conyard_engine::overview;
use futures_util::stream;
use std::{convert::Infallible, time::Duration};

const LOOK_EVERY: Duration = Duration::from_secs(1);

/// Sends the board at once, then after every change. Ends when the session ends.
pub async fn events(
    State(state): State<AppState>,
    Extension(session): Extension<String>,
) -> Response {
    let start = (state, session, String::new());
    let boards = stream::unfold(start, |(state, session, mut last)| async move {
        loop {
            if !last.is_empty() {
                tokio::time::sleep(LOOK_EVERY).await;
            }
            if !state.auth.is_valid(&session) {
                return None;
            }
            let home = state.home.clone();
            let made = tokio::task::spawn_blocking(move || {
                let data = overview::read(&home)?;
                // The clock of a running task changes every second, but that is no news:
                // the page counts by itself.
                let mut still = data.clone();
                still.cards.iter_mut().for_each(|c| c.seconds = None);
                Ok::<_, String>((view::board::live(&still)?, view::board::live(&data)?))
            });
            // A database that is busy for a moment is read again a second later.
            let Ok(Ok((still, html))) = made.await else {
                last.push(' ');
                continue;
            };
            if still != last {
                let event = Event::default().json_data(html).unwrap_or_default();
                return Some((Ok::<_, Infallible>(event), (state, session, still)));
            }
        }
    });
    Sse::new(boards)
        .keep_alive(KeepAlive::default())
        .into_response()
}
