//! GitHub through people's own accounts. See the README of `connections`.
mod cards;
mod comment;
mod import;
mod links;
mod queue;
mod read;
mod share;
mod webhook;

#[allow(unused_imports)] // The board, chat and notifications packages use them.
pub(crate) use {
    links::{Link, link, links},
    queue::{still_waiting, waiting},
    share::shared,
};

use crate::{Ctx, Job, Module, Result, Run, State, access};
use aulora_api::{
    Id,
    access::Addon,
    github::{
        Comments, Fetch, Files, GetCards, GetItem, GetPreview, GetQueue, GetSent, GetWaiting,
        Installations, Items, RefreshQueue, Repositories, Resolve, ReviewComments, Reviews,
        SendComment, ShareLink, UnshareLink,
    },
};
use axum::{Router, extract::DefaultBodyLimit, routing::post};
use read::{Live, fetch};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// What an operator enters as the app's webhook address.
const WEBHOOK: &str = "/v2/github/webhook";

/// Recognizes a private name without storing it. After a rotation of the
/// encryption key it is another one, so nothing may depend on finding a row.
fn mark(state: &State, purpose: &'static str, text: &str) -> Result<String> {
    let mark = state.keys().fingerprint(purpose, text.as_bytes());
    Ok(mark.map_err(anyhow::Error::from)?)
}

/// Starts following a new or renewed connection.
pub(crate) async fn connected(ctx: &mut Ctx, connection: &Id) -> Result<()> {
    let now = ctx.now;
    sqlx::query(
        "INSERT INTO github_syncs (connection_id, due_at) VALUES ($1, $2)
         ON CONFLICT (connection_id) DO UPDATE SET due_at = $2",
    )
    .bind(connection.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    queue::ask(ctx, connection, now).await
}

/// The addon is on again: comments that waited are sent now.
pub(crate) async fn switched_on(ctx: &mut Ctx) -> Result<()> {
    comment::again(ctx).await
}

/// Removes everything that was read through a grant that has ended.
pub(crate) async fn forget(ctx: &mut Ctx, connection: &Id) -> Result<()> {
    for sql in [
        "DELETE FROM github_queue WHERE connection_id = $1",
        "DELETE FROM github_cache WHERE connection_id = $1",
        "DELETE FROM github_previews WHERE connection_id = $1",
        "UPDATE github_syncs SET synced_at = NULL WHERE connection_id = $1",
    ] {
        sqlx::query(sql)
            .bind(connection.as_str())
            .execute(ctx.db())
            .await?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Prune {}
impl Job for Prune {
    const KIND: &'static str = "github.prune";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60 * 60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let now = run.state.now();
        let on = {
            let mut db = run.state.pool().acquire().await?;
            access::addon_on(&mut db, Addon::Github).await?
        };
        // A comment that waits for the addon stays, however long that takes.
        let comments = if on {
            "DELETE FROM github_comments WHERE created_at <= $1"
        } else {
            "DELETE FROM github_comments WHERE created_at <= $1 AND letter IS NULL"
        };
        for (sql, before) in [
            ("DELETE FROM github_previews WHERE expires_at <= $1", now),
            (
                "DELETE FROM github_cache WHERE used_at <= $1",
                now - 3 * DAY_MS,
            ),
            (comments, now - 7 * DAY_MS),
            (
                "DELETE FROM github_deliveries WHERE received_at <= $1",
                now - 30 * DAY_MS,
            ),
        ] {
            sqlx::query(sql)
                .bind(before)
                .execute(run.state.pool())
                .await?;
        }
        Ok(())
    }
}

fn live<F: Live>(router: Router<State>) -> Router<State> {
    router.route(<F as Fetch>::PATH, post(fetch::<F>))
}

pub fn module() -> Module {
    let webhook = post(webhook::receive).layer(DefaultBodyLimit::max(webhook::MAX_BODY));
    let mut routes = Router::new().route(WEBHOOK, webhook);
    for add in [
        live::<Installations>,
        live::<Repositories>,
        live::<Items>,
        live::<GetItem>,
        live::<Comments>,
        live::<Files>,
        live::<Reviews>,
        live::<ReviewComments>,
        live::<GetPreview>,
        live::<Resolve>,
    ] {
        routes = add(routes);
    }
    Module::new()
        .migration(
            1120,
            "github",
            include_str!("../../migrations/1120_github.sql"),
        )
        .migration(
            1121,
            "github cards",
            include_str!("../../migrations/1121_github_cards.sql"),
        )
        .migration(
            1122,
            "github queue ids",
            include_str!("../../migrations/1122_github_queue_ids.sql"),
        )
        .migration(
            1123,
            "github unsure",
            include_str!("../../migrations/1123_github_unsure.sql"),
        )
        .import::<import::Tokens>()
        .message_hook::<cards::Follow>()
        .query::<GetCards>()
        .command::<ShareLink>()
        .command::<UnshareLink>()
        .sealed("github_queue", "item", queue::ITEM, "connection_id")
        .sealed("github_cache", "body", read::CACHE, "connection_id")
        .sealed("github_previews", "shared", share::PREVIEW, "id")
        .sealed("github_cards", "shared", cards::CARD, "message_id")
        .sealed("github_comments", "letter", comment::LETTER, "id")
        .sealed("github_comments", "outcome", comment::LETTER, "id")
        .marked_for_now("github_queue", "key")
        .marked_for_now("github_queue", "repository")
        .marked_for_now("github_cache", "key")
        .query::<GetQueue>()
        .query::<GetWaiting>()
        .query::<GetSent>()
        .command::<RefreshQueue>()
        .command::<SendComment>()
        .job::<queue::Pull>()
        .job::<queue::Sweep>()
        .job::<comment::Post>()
        .job::<Prune>()
        .routes(routes)
}
