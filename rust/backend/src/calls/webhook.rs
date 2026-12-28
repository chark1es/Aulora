//! LiveKit says that something happened in a room. It is only a hint to look:
//! what counts is what LiveKit answers when [`rooms`](super::rooms) asks it. So a
//! webhook that comes twice, late, in the wrong order or never does no harm.
use super::{livekit::LiveKit, rooms::Room, rooms_prefix};
use crate::{Ctx, Error, Result, State};
use axum::{
    body::Bytes,
    extract::State as Shared,
    http::{HeaderMap, StatusCode, header},
};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Notice {
    event: String,
    room: About,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct About {
    name: String,
}

pub(super) async fn receive(
    Shared(state): Shared<State>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode> {
    let livekit = LiveKit::of(&state).ok_or_else(Error::not_found)?;
    let signature = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !livekit.signed(signature, &body, state.now()) {
        return Err(Error::sign_in());
    }
    let notice: Notice = serde_json::from_slice(&body)
        .map_err(|_| Error::invalid("The event has missing or malformed fields."))?;
    let started = notice.event == "room_started";
    let matters = started
        || matches!(
            notice.event.as_str(),
            "room_finished"
                | "participant_joined"
                | "participant_left"
                | "participant_connection_aborted"
        );
    if !matters {
        return Ok(StatusCode::OK);
    }
    let mut ctx = Ctx::begin(&state, None).await?;
    // Another workspace may use the same LiveKit.
    if !notice.room.name.starts_with(&rooms_prefix(ctx.db()).await?) {
        return Ok(StatusCode::OK);
    }
    if started {
        // LiveKit may have restarted, and then it has forgotten whom it had to
        // keep out. Their tokens can still be good.
        sqlx::query(
            "UPDATE call_evictions SET done_at = NULL, confirmed_at = NULL WHERE room = $1",
        )
        .bind(&notice.room.name)
        .execute(ctx.db())
        .await?;
    }
    if started {
        let now = ctx.now;
        Room::look(&mut ctx, &notice.room.name, now).await?;
    } else {
        Room::hint(&mut ctx, &notice.room.name).await?;
    }
    ctx.commit().await?;
    Ok(StatusCode::OK)
}
