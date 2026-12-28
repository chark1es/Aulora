//! Comments that someone writes on GitHub as themselves, sent exactly once as
//! far as GitHub allows.
//!
//! GitHub has no key against doubles. So the intent is stored first. If the
//! answer gets lost, the next try looks for the comment before it sends one.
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
        let mut result = Ok(None);
        if uncertain {
            let since = since.unwrap_or(now) - CLOCK_MS;
            result = self.lost(state, &connection, &letter, since).await;
        }
        if matches!(result, Ok(None)) {
            uncertain = false;
            result = post(state, &connection, &letter).await.map(Some);
        }
        let last = run.attempt >= Self::ATTEMPTS;
        match result {
            Ok(Some((comment, url))) => self.end(run, &user, "sent", Some(comment), &url).await,
            // It may be there. The next try looks first.
            Err(Trouble::Unanswered) if !last => Err(Trouble::Unanswered.into()),
            Err(Trouble::Unanswered) => {
                let message = "GitHub didn't answer. Look there whether the comment arrived.";
                self.end(run, &user, "failed", None, message).await
            }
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
            Err(trouble) => {
                let message = Error::from(trouble).into_failure().message;
                self.end(run, &user, "failed", None, &message).await
            }
            Ok(None) => Ok(()),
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

    /// Finds the comment of a try whose answer got lost.
    async fn lost(
        &self,
        state: &State,
        connection: &Id,
        letter: &Letter,
        since: i64,
    ) -> Result<Option<(i64, String)>, Trouble> {
        let since = jiff::Timestamp::from_second(since / 1000)
            .map_err(|_| Error::Internal(anyhow::anyhow!("a stored time is out of range")))?;
        let taken: Vec<i64> = sqlx::query_scalar(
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
            let ours = rows.iter().find_map(|row| {
                let mine = row["user"]["id"].as_u64()?.to_string() == got.account;
                let same = row["body"]
                    .as_str()
                    .is_some_and(|b| plain(b) == plain(&letter.body));
                let (id, url) = placed(row)?;
                (mine && same && !taken.contains(&id)).then_some((id, url))
            });
            if ours.is_some() || !got.more {
                return Ok(ours);
            }
        }
        Ok(None)
    }
}

/// GitHub may store other line ends.
fn plain(text: &str) -> String {
    text.replace("\r\n", "\n").trim().to_owned()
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
