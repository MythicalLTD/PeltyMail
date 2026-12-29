use std::{convert::Infallible, time::Duration};

use axum::{
    Json,
    extract::{Query, State},
    response::sse::{Event, KeepAlive, Sse},
};
use futures::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio_stream::wrappers::BroadcastStream;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    notices::{self, Check},
    state::AppState,
};

#[derive(Deserialize)]
pub struct NoticesQuery {
    /// Number of the last notification the app has seen.
    #[serde(default)]
    after: i64,
}

/// Notifications for a connected desktop app, first the ones it missed. Ends now and then, so
/// that an app whose session was revoked has to ask again and is refused.
pub async fn notices(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Query(q): Query<NoticesQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let sub = state.push.apps.subscribe(user.id, q.after);
    let hello = json!({"type": "hello", "seq": sub.seq}).to_string();
    let first = sub.missed.into_iter().chain([hello]).map(|data| Ok(Event::default().data(data)));
    let live = BroadcastStream::new(sub.live)
        .filter_map(|m| async move { m.ok().map(|(_, data)| Ok(Event::default().data(data))) })
        .take_until(tokio::time::sleep(Duration::from_secs(15 * 60)));
    Sse::new(futures::stream::iter(first).chain(live)).keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}

/// Which mails are still unread, before an app shows old notifications.
pub async fn still_new(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
    Json(list): Json<Vec<Check>>,
) -> AppResult<Json<Vec<bool>>> {
    if list.len() > 500 {
        return Err(AppError::bad("too many at once"));
    }
    Ok(Json(notices::still_new(&state, Some(user.id), &list).await?))
}

pub async fn stream(
    State(state): State<AppState>,
    AuthUser { user, .. }: AuthUser,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe(user.id);
    let hello = futures::stream::once(async { Ok(Event::default().data(r#"{"type":"hello"}"#)) });
    let events = BroadcastStream::new(rx)
        .filter_map(|m| async move { m.ok().map(|data| Ok(Event::default().data(data))) });
    Sse::new(hello.chain(events)).keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}
