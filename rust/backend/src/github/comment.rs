//! Comments that someone writes on GitHub as themselves, sent exactly once as
//! far as GitHub allows.
//!
//! GitHub has no key against doubles. So the intent is stored first. If the
//! answer gets lost, the next try looks whether the person has commented there
//! since, and sends it again only if they haven't. A comment that is there can
//! be another one, whatever it says, so then the person decides.
use super::{links, queue::own, read};
use crate::{
    Answer, Ctx, Error, Handle, Job, Request, Result, Run, State, View, access,
    connections::{Access, GITHUB_API, Trouble, Whose, call, open, personal, seal},
    limit, stored_id,
};
use aulora_api::{
    Id,
    github::{GetSent, SendComment, Sent},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(super) const LETTER: &str = "github.comment";
/// GitHub's own limit.
const MAX_BODY: usize = 65_536;
/// Clocks differ, and `since` looks at GitHub's.
const CLOCK_MS: i64 = 5 * 60 * 1000;
/// Pages of comments to look through for a lost one.
const LOOK: u32 = 10;

#[derive(Serialize, Deserialize)]
struct Letter {
    repository: String,
    number: u64,
    body: String,
}

impl Handle for SendComment {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (user, now) = (ctx.user()?, ctx.now);
        access::participant(ctx.db(), &user, now).await?;
        links::repository(&self.repository)?;
        let body = self.body.trim();
        if body.is_empty() || body.chars().count() > MAX_BODY {
            return Err(Error::invalid(format!(
                "A comment has 1 to {MAX_BODY} characters."
            )));
        }
        let connection = own(ctx).await?;
        let account: Option<String> =
            sqlx::query_scalar("SELECT account_id FROM connections WHERE id = $1")
                .bind(connection.as_str())
                .fetch_one(ctx.db())
                .await?;
        if account.as_ref() != Some(&self.account) {
            return Err(Error::invalid(
                "This was written with another GitHub account than the one that is connected now. \
                 Send it again to use this one.",
            ));
        }
        limit::take(ctx.db(), now, &format!("github-comment:{user}"), 10, 20).await?;
        let id = ctx.new_id();
        let letter = Letter {
            repository: self.repository.clone(),
            number: self.number,
            body: body.to_owned(),
        };
        let letter = seal(&ctx.state, LETTER, id.as_str(), &letter)?;
        sqlx::query(
            "INSERT INTO github_comments (id, connection_id, user_id, letter, state, created_at)
             VALUES ($1, $2, $3, $4, 'queued', $5)",
        )
        .bind(id.as_str())
        .bind(connection.as_str())
        .bind(user.as_str())
        .bind(letter)
        .bind(now)
        .execute(ctx.db())
        .await?;
        ctx.enqueue(&Post { id: id.clone() }, Some(id.as_str()), now)
            .await?;
        Ok(id)
    }
}

/// Sends what waited while the addon was off. Its week starts now. If a job for one
/// is just ending, it runs once more.
pub(super) async fn again(ctx: &mut Ctx) -> Result<()> {
    let now = ctx.now;
    let ids: Vec<String> = sqlx::query_scalar(
        "UPDATE github_comments SET created_at = $1 WHERE letter IS NOT NULL RETURNING id",
    )
    .bind(now)
    .fetch_all(ctx.db())
    .await?;
    for id in ids {
        let job = Post {
            id: stored_id(id.clone())?,
        };
        ctx.enqueue(&job, Some(&id), now).await?;
    }
    Ok(())
}

impl Answer for GetSent {
    async fn run(self, view: &mut View) -> Result<Sent> {
        let (state, user) = (view.state.clone(), view.caller.user.clone());
        let row = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT state, outcome FROM github_comments WHERE id = $1 AND user_id = $2",
        )
        .bind(self.id.as_str())
        .bind(user.as_str())
        .fetch_optional(view.db())
        .await?;
        let (standing, outcome) = row.ok_or_else(Error::not_found)?;
        let outcome = match outcome {
            Some(sealed) => open(&state, LETTER, self.id.as_str(), &sealed)?,
            None => String::new(),
        };
        Ok(match standing.as_str() {
            "sent" => Sent::Sent { url: outcome },
            "failed" => Sent::Failed { message: outcome },
            "unsure" => Sent::Unsure,
            _ => Sent::Sending,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Post {
    id: Id,
}

type Row = (String, String, Option<String>, String, Option<i64>);

impl Job for Post {
    const KIND: &'static str = "github.comment";
    const LANE: crate::Lane = crate::Lane::Outside;
    const ATTEMPTS: i32 = 10;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let mut ctx = run.begin().await?;
        let now = ctx.now;
        let row = sqlx::query_as::<_, Row>(
            "SELECT connection_id, user_id, letter, state, sending_since FROM github_comments
             WHERE id = $1 FOR UPDATE",
        )
        .bind(self.id.as_str())
        .fetch_optional(ctx.db())
        .await?;
        // Disconnected meanwhile, or done by a try whose end got lost.
        let Some((connection, user, Some(letter), before, since)) = row else {
            return Ok(());
        };
        sqlx::query(
            "UPDATE github_comments SET state = 'sending',
                sending_since = coalesce(sending_since, $2) WHERE id = $1",
        )
        .bind(self.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        ctx.commit().await?;
        let letter: Letter = open(state, LETTER, self.id.as_str(), &letter)?;
        let (connection, user) = (stored_id(connection)?, stored_id(user)?);

        let mut uncertain = before == "sending";
        let mut clear = Ok(true);
        if uncertain {
            let since = since.unwrap_or(now) - CLOCK_MS;
            clear = never_arrived(state, &connection, &letter, since).await;
        }
        let result = match clear {
            Ok(true) => {
                uncertain = false;
                post(state, &connection, &letter).await.map(Some)
            }
            Ok(false) => Ok(None),
            Err(trouble) => Err(trouble),
        };
        let last = run.attempt >= Self::ATTEMPTS;
        match result {
            Ok(Some((comment, url))) => self.end(run, &user, "sent", Some(comment), &url).await,
            // It may be there. The next try looks first.
            Err(Trouble::Unanswered) if !last => Err(Trouble::Unanswered.into()),
            // Nothing was sent this time.
            Err(trouble @ (Trouble::Resting(_) | Trouble::Unavailable | Trouble::SwitchedOff))
                if !last || matches!(trouble, Trouble::SwitchedOff) =>
            {
                if !uncertain {
                    sqlx::query(
                        "UPDATE github_comments SET state = 'queued', sending_since = NULL
                         WHERE id = $1 AND state = 'sending'",
                    )
                    .bind(self.id.as_str())
                    .execute(state.pool())
                    .await?;
                }
                // Then `again` sends it.
                if matches!(trouble, Trouble::SwitchedOff) {
                    return Ok(());
                }
                Err(trouble.into())
            }
            Err(Trouble::Internal(e)) if !last => Err(e),
            Ok(None) | Err(Trouble::Unanswered) => self.end(run, &user, "unsure", None, "").await,
            // It wasn't refused, only the look for it was.
            Err(_) if uncertain => self.end(run, &user, "unsure", None, "").await,
            Err(trouble) => {
                let message = Error::from(trouble).into_failure().message;
                self.end(run, &user, "failed", None, &message).await
            }
        }
    }
}

impl Post {
    async fn end(
        &self,
        run: &Run,
        user: &Id,
        standing: &str,
        comment: Option<i64>,
        outcome: &str,
    ) -> Result<()> {
        let mut ctx = run.begin().await?;
        let outcome = seal(&run.state, LETTER, self.id.as_str(), &outcome)?;
        sqlx::query(
            "UPDATE github_comments SET state = $2, comment_id = $3, outcome = $4, letter = NULL
             WHERE id = $1",
        )
        .bind(self.id.as_str())
        .bind(standing)
        .bind(comment)
        .bind(outcome)
        .execute(ctx.db())
        .await?;
        ctx.emit(personal(user), "github.comment", json!({"id": self.id}));
        ctx.commit().await
    }
}

/// Whether the comment of a try whose answer got lost surely isn't there: the person
/// has written nothing on this issue since then, apart from comments that are known.
async fn never_arrived(
    state: &State,
    connection: &Id,
    letter: &Letter,
    since: i64,
) -> Result<bool, Trouble> {
    let since = jiff::Timestamp::from_second(since / 1000)
        .map_err(|_| Error::Internal(anyhow::anyhow!("a stored time is out of range")))?;
    let known: Vec<i64> = sqlx::query_scalar(
        "SELECT comment_id FROM github_comments
         WHERE connection_id = $1 AND comment_id IS NOT NULL",
    )
    .bind(connection.as_str())
    .fetch_all(state.pool())
    .await?;
    for page in 1..=LOOK {
        let path = format!(
            "/repos/{}/issues/{}/comments?since={since}&per_page=100&page={page}",
            letter.repository, letter.number
        );
        let got = read::get(state, Whose::Connection(connection), &path).await?;
        let rows = got.value.as_array().ok_or(Trouble::Unanswered)?;
        let another = rows.iter().any(|row| {
            let number = |value: &Value| value.as_u64().map(|id| id.to_string());
            let mine = number(&row["user"]["id"]).as_ref() == Some(&got.account);
            // `since` is about the last change, so an old one can be in here too.
            let at = row["created_at"]
                .as_str()
                .and_then(|at| at.parse::<jiff::Timestamp>().ok());
            let old = at.is_some_and(|at| at < since);
            let id = row["id"].as_i64();
            mine && !old && !id.is_some_and(|id| known.contains(&id))
        });
        if another {
            return Ok(false);
        }
        if !got.more {
            return Ok(true);
        }
    }
    // There are too many to know.
    Ok(false)
}

fn placed(row: &Value) -> Option<(i64, String)> {
    let comment = read::comment(row)?;
    Some((i64::try_from(comment.id).ok()?, comment.url))
}

async fn post(state: &State, connection: &Id, letter: &Letter) -> Result<(i64, String), Trouble> {
    let url = format!(
        "{GITHUB_API}/repos/{}/issues/{}/comments",
        letter.repository, letter.number
    );
    let body = json!({"body": letter.body}).to_string();
    let answer = call(state, Whose::Connection(connection), Access::Write, || {
        read::request(Request::post(&url, "application/json", body.clone()))
    })
    .await?;
    placed(&answer.json()?).ok_or(Trouble::Unanswered)
}
