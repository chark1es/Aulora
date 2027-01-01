//! What waits for someone on GitHub, for "For you".
use super::{
    links, mark,
    read::{get, item},
};
use crate::{
    Answer, Ctx, Handle, Job, Result, Run, State, View, access,
    connections::{Trouble, Whose, open, personal, seal, seams},
    limit, stored_id,
};
use aulora_api::{
    Id,
    access::Addon,
    github::{GetQueue, GetWaiting, Item, Kind, Queue, Reason, RefreshQueue, Waiting},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use url::form_urlencoded::byte_serialize;

pub(super) const ITEM: &str = "github.queue";
/// Webhooks are faster, but they are optional and can get lost.
const EVERY_MS: i64 = 15 * 60 * 1000;

/// GitHub lets a user's token search for issues or for pull requests, and not
/// for both at once.
const SEARCHES: [(Reason, Kind, &str); 4] = [
    (
        Reason::ReviewRequested,
        Kind::Pull,
        "is:pr is:open archived:false review-requested:@me",
    ),
    (
        Reason::ChangesRequested,
        Kind::Pull,
        "is:pr is:open archived:false author:@me review:changes_requested",
    ),
    (
        Reason::Assigned,
        Kind::Pull,
        "is:pr is:open archived:false assignee:@me",
    ),
    (
        Reason::Assigned,
        Kind::Issue,
        "is:issue is:open archived:false assignee:@me",
    ),
];

fn reason_name(reason: Reason, kind: Kind) -> &'static str {
    match (reason, kind) {
        (Reason::ReviewRequested, _) => "review",
        (Reason::ChangesRequested, _) => "changes",
        (Reason::Assigned, Kind::Pull) => "assigned_pull",
        (Reason::Assigned, Kind::Issue) => "assigned_issue",
    }
}

/// Names of repositories are compared without case, as GitHub does. It is the
/// same for everyone, because a webhook doesn't say whose queue it is about.
pub(super) fn repository_key(state: &State, name: &str) -> Result<String> {
    mark(state, "github.repository", &name.to_lowercase())
}

/// What an entry is about.
fn subject(item: &Item, reason: &str) -> String {
    format!(
        "{}#{}#{reason}",
        item.repository.to_lowercase(),
        item.number
    )
}

/// Reads the queue of one connection again.
#[derive(Serialize, Deserialize)]
pub(super) struct Pull {
    pub connection: Id,
}

/// At most one for each connection waits, so many hints cost one read.
pub(super) async fn ask(ctx: &mut Ctx, connection: &Id, at: i64) -> Result<()> {
    let job = Pull {
        connection: connection.clone(),
    };
    ctx.enqueue(&job, Some(connection.as_str()), at).await
}

/// GitHub gives a thousand results of one search, and no more.
const PAGES: u32 = 10;
const MOST: u64 = 1_000;

struct Found {
    reason: Reason,
    name: &'static str,
    item: Item,
}

struct Searched {
    found: Vec<Found>,
    /// The reasons of which this is everything. Of another one, a missing row says nothing.
    complete: Vec<&'static str>,
    /// Whether this is every review request, or as many as GitHub ever gives.
    has_reviews: bool,
}

async fn search(state: &State, connection: &Id) -> Result<Searched, Trouble> {
    let (mut found, mut complete, mut has_reviews) = (Vec::new(), Vec::new(), false);
    for (reason, kind, query) in SEARCHES {
        let query: String = byte_serialize(query.as_bytes()).collect();
        let name = reason_name(reason, kind);
        // GitHub stops a search that takes too long, and says that it is incomplete.
        let (mut all, mut is_whole, mut is_most) = (HashSet::new(), false, true);
        for page in 1..=PAGES {
            let path = format!(
                "/search/issues?q={query}&sort=updated&order=desc&per_page=100&page={page}"
            );
            let got = get(state, Whose::Connection(connection), &path).await?;
            let rows = got.value["items"].as_array().ok_or(Trouble::Unanswered)?;
            for row in rows {
                let place = row["repository_url"].as_str().unwrap_or_default();
                all.insert((place.to_owned(), row["number"].as_u64()));
                let Some((_, repository)) = place.split_once("/repos/") else {
                    continue;
                };
                if !links::is_repository(repository) {
                    continue;
                }
                if let Some(item) = item(repository, kind, row) {
                    found.push(Found { reason, name, item });
                }
            }
            if got.value["incomplete_results"] == true {
                is_most = false;
                break;
            }
            if !got.more {
                // One that moved to an earlier page meanwhile is on none of them.
                let total = got.value["total_count"].as_u64().unwrap_or_default();
                is_whole = all.len() as u64 >= total;
                is_most = all.len() as u64 >= total.min(MOST);
                break;
            }
        }
        if is_whole {
            complete.push(name);
        }
        if reason == Reason::ReviewRequested {
            has_reviews = is_most;
        }
    }
    Ok(Searched {
        found,
        complete,
        has_reviews,
    })
}

impl Job for Pull {
    const KIND: &'static str = "github.queue";
    const LANE: crate::Lane = crate::Lane::Outside;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let id = self.connection.as_str();
        let Searched {
            found,
            complete,
            has_reviews,
        } = match search(state, &self.connection).await {
            Ok(result) => result,
            Err(trouble) => return trouble.for_job(),
        };
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        let owner: Option<String> = sqlx::query_scalar(
            "SELECT user_id FROM connections WHERE id = $1 AND tokens IS NOT NULL FOR SHARE",
        )
        .bind(id)
        .fetch_optional(ctx.db())
        .await?;
        let Some(owner) = owner else { return Ok(()) };
        let owner = stored_id(owner)?;
        let known = sqlx::query_scalar::<_, Option<i64>>(
            "SELECT synced_at FROM github_syncs WHERE connection_id = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(ctx.db())
        .await?;
        let Some(known) = known else { return Ok(()) };
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT key, reason, item, id FROM github_queue WHERE connection_id = $1",
        )
        .bind(id)
        .fetch_all(ctx.db())
        .await?;
        // Found by what they are about, because keys change with a rotation.
        let mut before = HashMap::new();
        for (key, reason, item, entry) in rows {
            let item: Item = open(state, ITEM, id, &item)?;
            before.insert(subject(&item, &reason), (key, reason, item, entry));
        }
        let (mut seen, mut changed, mut gone) = (HashSet::new(), false, Vec::new());
        for Found { reason, name, item } in found {
            let subject = subject(&item, name);
            if !seen.insert(subject.clone()) {
                continue;
            }
            let key = mark(state, "github.queue", &format!("{id}:{subject}"))?;
            let old = before.get(&subject);
            if let Some((old_key, _, old_item, _)) = old {
                if *old_key == key && *old_item == item {
                    continue;
                }
                if *old_key != key {
                    gone.push(old_key.clone());
                }
            }
            changed = true;
            let entry = match old {
                Some((_, _, _, entry)) => stored_id(entry.clone())?,
                None => ctx.new_id(),
            };
            sqlx::query(
                "INSERT INTO github_queue (connection_id, key, repository, reason, item, updated_at,
                    id) VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (connection_id, key) DO UPDATE SET item = $5, updated_at = $6",
            )
            .bind(id)
            .bind(&key)
            .bind(repository_key(state, &item.repository)?)
            .bind(name)
            .bind(seal(state, ITEM, id, &item)?)
            .bind(now)
            .bind(entry.as_str())
            .execute(ctx.db())
            .await?;
            if old.is_none() && known.is_some() && reason == Reason::ReviewRequested {
                seams::review_requested(&mut ctx, &owner, &entry).await?;
            }
        }
        for (subject, (key, reason, ..)) in &before {
            if !seen.contains(subject) && complete.contains(&reason.as_str()) {
                gone.push(key.clone());
            }
        }
        if !gone.is_empty() {
            changed = true;
            sqlx::query("DELETE FROM github_queue WHERE connection_id = $1 AND key = ANY($2)")
                .bind(id)
                .bind(gone)
                .execute(ctx.db())
                .await?;
        }
        // Here and in the apps, a request that isn't there by then is a new one. So what GitHub gave
        // only a part of is shown, and nothing more.
        let synced = (known.is_some() || has_reviews).then_some(now);
        sqlx::query("UPDATE github_syncs SET synced_at = $2, due_at = $3 WHERE connection_id = $1")
            .bind(id)
            .bind(synced)
            .bind(now + EVERY_MS)
            .execute(ctx.db())
            .await?;
        // The apps wait for the first whole answer, also if it has nothing else than the part before.
        if changed || known.is_none() && synced.is_some() {
            ctx.emit(personal(&owner), "github.queue", json!({}));
        }
        ctx.commit().await
    }
}

/// Finds everyone whose queue is due.
#[derive(Serialize, Deserialize)]
pub(super) struct Sweep {}
impl Job for Sweep {
    const KIND: &'static str = "github.sweep";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        // What is due stays due.
        if !access::addon_on(ctx.db(), Addon::Github).await? {
            return Ok(());
        }
        let due: Vec<String> = sqlx::query_scalar(
            "UPDATE github_syncs SET due_at = $2 WHERE connection_id = ANY(ARRAY(
                SELECT s.connection_id FROM github_syncs s
                JOIN connections c ON c.id = s.connection_id
                WHERE s.due_at <= $1 AND c.tokens IS NOT NULL
                    AND coalesce(c.resting_until, 0) <= $1
                ORDER BY s.due_at LIMIT 500))
             RETURNING connection_id",
        )
        .bind(now)
        .bind(now + EVERY_MS)
        .fetch_all(ctx.db())
        .await?;
        for id in due {
            ask(&mut ctx, &stored_id(id)?, now).await?;
        }
        ctx.commit().await
    }
}

fn parse(reason: &str) -> Option<Reason> {
    SEARCHES
        .iter()
        .find(|(known, kind, _)| reason_name(*known, *kind) == reason)
        .map(|(reason, _, _)| *reason)
}

/// Whether this entry of someone's queue is still there, and the addon is on. A notice
/// about it asks just before it wakes them.
pub(crate) async fn still_waiting(db: &mut PgConnection, user: &Id, entry: &Id) -> Result<bool> {
    if !access::addon_on(db, Addon::Github).await? {
        return Ok(false);
    }
    let there = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM github_queue q JOIN connections c ON c.id = q.connection_id
         WHERE c.user_id = $1 AND c.tokens IS NOT NULL AND q.id = $2)",
    )
    .bind(user.as_str())
    .bind(entry.as_str())
    .fetch_one(db)
    .await?;
    Ok(there)
}

/// One entry of someone's queue, for the notification about it. `None` once it
/// is done, the connection is gone or the addon is off.
pub(crate) async fn waiting(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    entry: &Id,
) -> Result<Option<Waiting>> {
    if !access::addon_on(db, Addon::Github).await? {
        return Ok(None);
    }
    let row = sqlx::query_as::<_, (String, String, String)>(
        "SELECT c.id, q.reason, q.item FROM github_queue q
         JOIN connections c ON c.id = q.connection_id
         WHERE c.user_id = $1 AND c.tokens IS NOT NULL AND q.id = $2",
    )
    .bind(user.as_str())
    .bind(entry.as_str())
    .fetch_optional(db)
    .await?;
    let Some((id, reason, item)) = row else {
        return Ok(None);
    };
    let item = open(state, ITEM, &id, &item)?;
    Ok(parse(&reason).map(|reason| Waiting {
        entry: Some(entry.clone()),
        reason,
        item,
    }))
}

impl Answer for GetWaiting {
    async fn run(self, view: &mut View) -> Result<Option<Waiting>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        waiting(&state, view.db(), &user, &self.entry).await
    }
}

impl Answer for GetQueue {
    async fn run(self, view: &mut View) -> Result<Queue> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        access::require_addon(view.db(), Addon::Github).await?;
        let sync = sqlx::query_as::<_, (String, Option<i64>)>(
            "SELECT c.id, s.synced_at FROM connections c
             JOIN github_syncs s ON s.connection_id = c.id
             WHERE c.user_id = $1 AND c.service = 'github' AND c.tokens IS NOT NULL",
        )
        .bind(user.as_str())
        .fetch_optional(view.db())
        .await?;
        let Some((id, synced_at)) = sync else {
            return Ok(Queue {
                items: vec![],
                synced_at: None,
            });
        };
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT id, reason, item FROM github_queue WHERE connection_id = $1")
                .bind(&id)
                .fetch_all(view.db())
                .await?;
        let mut items = Vec::with_capacity(rows.len());
        for (entry, reason, item) in rows {
            if let Some(reason) = parse(&reason) {
                let item = open(&state, ITEM, &id, &item)?;
                items.push(Waiting {
                    entry: Some(stored_id(entry)?),
                    reason,
                    item,
                });
            }
        }
        // What was changed last comes first, within each reason.
        items.sort_by(|a, b| {
            (a.reason, &b.item.updated_at, a.item.number).cmp(&(
                b.reason,
                &a.item.updated_at,
                b.item.number,
            ))
        });
        Ok(Queue { items, synced_at })
    }
}

/// The caller's own connection, which stays until the command commits.
pub(super) async fn own(ctx: &mut Ctx) -> Result<Id> {
    let user = ctx.user()?;
    access::require_addon(ctx.db(), Addon::Github).await?;
    let row = sqlx::query_as::<_, (String, bool)>(
        "SELECT id, tokens IS NOT NULL FROM connections
         WHERE user_id = $1 AND service = 'github' FOR SHARE",
    )
    .bind(user.as_str())
    .fetch_optional(ctx.db())
    .await?;
    match row {
        Some((id, true)) => stored_id(id),
        Some((_, false)) => Err(Trouble::Lost.into()),
        None => Err(Trouble::NotConnected.into()),
    }
}

impl Handle for RefreshQueue {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::member(ctx.db(), &user, false, now).await?;
        let connection = own(ctx).await?;
        limit::take(ctx.db(), now, &format!("github-refresh:{user}"), 3, 6).await?;
        ask(ctx, &connection, now).await
    }
}
