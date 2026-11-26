use std::{convert::Infallible, time::Duration};

use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures::{Stream, StreamExt};
use tokio_stream::wrappers::BroadcastStream;

use crate::{auth::AuthUser, state::AppState};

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
