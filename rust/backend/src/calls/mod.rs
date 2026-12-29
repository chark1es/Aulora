//! Calls: who is in one, who is rung, and the way into its LiveKit room. The
//! README has the rules and what other features can use.
mod address;
mod enter;
mod grant;
mod livekit;
mod meet;
mod moderate;
mod rooms;
mod seat;
mod store;
mod stream;
mod unheard;
mod watch;
mod webhook;

pub(crate) use address::{
    Address as MediaAddress, judge as judge_address, missing as missing_address, why_none,
};
pub(crate) use meet::*;
pub(crate) use store::{codec_names, codecs, seated_in};
pub use unheard::{Silencer, Unheard, without_speak};
pub(crate) use watch::WatchEntry;
pub use watch::{Admission, CallInfo, CallMoment, CallWatch};

use crate::{Module, Result};
use aulora_api::{Id, calls as api};
use aulora_crypto::scope;
use axum::{Router, routing::post};
use sqlx::PgConnection;

/// The stream of every call.
const CALLS: &str = "calls";
/// Where LiveKit sends its webhooks.
const WEBHOOK: &str = "/v2/calls/livekit";
const MAX_WEBHOOK: usize = 256 * 1024;

pub fn module() -> Module {
    Module::new()
        .migration(
            700,
            "calls",
            include_str!("../../migrations/0700_calls.sql"),
        )
        .migration(
            701,
            "call rooms",
            include_str!("../../migrations/0701_call_rooms.sql"),
        )
        .migration(
            702,
            "call codecs",
            include_str!("../../migrations/0702_call_codecs.sql"),
        )
        .migration(
            703,
            "unrung calls",
            include_str!("../../migrations/0703_unrung_calls.sql"),
        )
        .migration(
            704,
            "call shares",
            include_str!("../../migrations/0704_call_shares.sql"),
        )
        .migration(
            705,
            "call share names",
            include_str!("../../migrations/0705_call_share_names.sql"),
        )
        .sealed(
            "call_seats",
            "guest_name",
            scope::GUEST_PARTICIPANT,
            "user_id",
        )
        .capability_if("calls", livekit::configured)
        .stream::<stream::Feed>()
        .cleanup::<moderate::Endings>()
        .job::<rooms::Room>()
        .job::<rooms::Deadline>()
        .job::<rooms::Sweep>()
        .command::<api::StartCall>()
        .command::<api::JoinCall>()
        .command::<api::LeaveCall>()
        .command::<api::DeclineCall>()
        .command::<api::EndCall>()
        .command::<api::StayInCall>()
        .command::<api::ReportConnected>()
        .command::<api::SetMedia>()
        .command::<api::ShareScreen>()
        .command::<api::SetDecodes>()
        .command::<api::Silence>()
        .command::<api::RemoveFromCall>()
        .query::<api::GetCall>()
        .query::<api::GetRemoved>()
        .query::<api::GetGrant>()
        .query::<api::GetRelay>()
        .routes(Router::new().route(WEBHOOK, post(webhook::receive)))
}

/// How every room of this workspace begins. Several can share a LiveKit, and
/// none of them may close a room of another.
async fn rooms_prefix(db: &mut PgConnection) -> Result<String> {
    let workspace: Option<String> = sqlx::query_scalar("SELECT id FROM workspace")
        .fetch_one(db)
        .await?;
    Ok(format!("{}_", workspace.as_deref().unwrap_or("aulora")))
}

async fn room_name(db: &mut PgConnection, call: &Id, generation: i64) -> Result<String> {
    Ok(format!("{}{call}_{generation}", rooms_prefix(db).await?))
}
