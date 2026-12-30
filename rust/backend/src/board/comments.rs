//! Comments on a card, and what happened to it.
use super::{
    activity, card_stream, cards, demand,
    notices::{self, Kind},
};
use crate::{
    Answer, Ctx, Error, Handle, Result, State, View, access::Permission, content, limit, stored_id,
};
use aulora_api::{
    Id,
    access::Cursor,
    board::{
        Activity, AddComment, Comment, CommentPage, Comments, DeleteComment, EditComment,
        MAX_COMMENT, MAX_PEOPLE,
    },
};
use aulora_crypto::scope;
use serde_json::json;
use sqlx::PgConnection;

const PAGE: i64 = 50;

type CommentRow = (String, String, String, i64, i64, i64);

fn comment(state: &State, row: CommentRow) -> Result<Comment> {
    let (id, author, body, at, updated_at, revision) = row;
    let id = stored_id(id)?;
    Ok(Comment {
        body: content::open(state, scope::BOARD_COMMENT, &id, &body),
        id,
        author: stored_id(author)?,
        at,
        updated_at,
        revision,
    })
}

/// Newest first.
pub(super) async fn page(
    state: &State,
    db: &mut PgConnection,
    card: &Id,
    before: Option<Cursor>,
) -> Result<CommentPage> {
    let (at, id) = content::position(before);
    let mut rows: Vec<CommentRow> = sqlx::query_as(
        "SELECT id, author, body, at, updated_at, revision FROM card_comments WHERE card_id = $1
         AND ($2::bigint IS NULL OR (at, id) < ($2, $3)) ORDER BY at DESC, id DESC LIMIT $4",
    )
    .bind(card.as_str())
    .bind(at)
    .bind(id)
    .bind(PAGE + 1)
    .fetch_all(db)
    .await?;
    let more = rows.len() > PAGE as usize;
    rows.truncate(PAGE as usize);
    let next = rows.last().filter(|_| more).map(|last| Cursor {
        at: last.3,
        id: last.0.clone(),
    });
    let comments = rows.into_iter().map(|row| comment(state, row));
    Ok(CommentPage {
        comments: comments.collect::<Result<_>>()?,
        next,
    })
}

/// Those of `wanted` that are on this card.
pub(super) async fn load(
    state: &State,
    db: &mut PgConnection,
    card: &Id,
    wanted: Vec<String>,
) -> Result<Vec<Comment>> {
    let rows: Vec<CommentRow> = sqlx::query_as(
        "SELECT id, author, body, at, updated_at, revision FROM card_comments
         WHERE card_id = $1 AND id = ANY($2)",
    )
    .bind(card.as_str())
    .bind(wanted)
    .fetch_all(db)
    .await?;
    rows.into_iter().map(|row| comment(state, row)).collect()
}

/// The latest activity, newest first, or only the `wanted` lines.
pub(super) async fn history(
    state: &State,
    db: &mut PgConnection,
    card: &Id,
    wanted: Option<Vec<String>>,
) -> Result<Vec<Activity>> {
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "SELECT id, actor, body, at FROM card_activity
         WHERE card_id = $1 AND ($2::text[] IS NULL OR id = ANY($2))
         ORDER BY at DESC, id DESC LIMIT CASE WHEN $2::text[] IS NULL THEN $3::bigint END",
    )
    .bind(card.as_str())
    .bind(wanted)
    .bind(PAGE)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(id, actor, body, at)| {
            let id = stored_id(id)?;
            Ok(Activity {
                body: content::open(state, scope::BOARD_ACTIVITY, &id, &body),
                id,
                actor: stored_id(actor)?,
                at,
            })
        })
        .collect()
}

impl Answer for Comments {
    async fn run(self, view: &mut View) -> Result<CommentPage> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        cards::look(view.db(), &user, &self.card, now).await?;
        page(&state, view.db(), &self.card, self.before).await
    }
}

/// A burst of 30, and then one every two seconds.
async fn throttle(ctx: &mut Ctx) -> Result<()> {
    let (key, now) = (format!("board.comment:{}", ctx.user()?), ctx.now);
    limit::take(ctx.db(), now, &key, 30, 30).await
}

/// Kept as it was written. Only a blank one is refused.
fn check_body(body: &str) -> Result<()> {
    if body.trim().is_empty() {
        return Err(Error::invalid("A comment can't be empty."));
    }
    content::limit(body, "A comment", MAX_COMMENT)
}

impl Handle for AddComment {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (member, board, card) =
            cards::enter(ctx, &self.card, Permission::CommentKanban).await?;
        board.active()?;
        card.active()?;
        throttle(ctx).await?;
        check_body(&self.body)?;
        if self.mentions.len() > MAX_PEOPLE {
            return Err(Error::invalid("That's too many people to mention."));
        }
        let (id, now) = (ctx.new_id(), ctx.now);
        let sealed = content::seal(&ctx.state, scope::BOARD_COMMENT, &id, &self.body)?;
        sqlx::query(
            "INSERT INTO card_comments (id, card_id, author, body, at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $5)",
        )
        .bind(id.as_str())
        .bind(card.id.as_str())
        .bind(member.user().as_str())
        .bind(sealed)
        .bind(now)
        .execute(ctx.db())
        .await?;
        cards::touched(ctx, &card).await?;
        ctx.emit(card_stream(&card.id), "comment", json!({"id": id}));
        activity(ctx, &card.id, "Added a comment").await?;
        // One comment is one notice for each person.
        let mut followers = card.followers();
        followers.retain(|user| !self.mentions.contains(user));
        let (mentioned, commented) = (Kind::Mentioned, Kind::Commented);
        notices::tell(ctx, mentioned, &board, &card.id, Some(&id), self.mentions).await?;
        notices::tell(ctx, commented, &board, &card.id, Some(&id), followers).await?;
        Ok(id)
    }
}

/// Opens a command on an existing comment: one's own, or anyone's for a manager.
async fn enter(ctx: &mut Ctx, comment: &Id) -> Result<cards::Card> {
    let find = "SELECT card_id, author FROM card_comments WHERE id = $1";
    let found: Option<(String, String)> = sqlx::query_as(find)
        .bind(comment.as_str())
        .fetch_optional(ctx.db())
        .await?;
    let Some((card, author)) = found else {
        super::start(ctx, Permission::ViewKanban).await?;
        return Err(Error::not_found());
    };
    let card = stored_id(card)?;
    let (member, board, card) = cards::enter(ctx, &card, Permission::ViewKanban).await?;
    board.active()?;
    card.active()?;
    let own = author == member.user().as_str() && member.has(Permission::CommentKanban);
    demand(
        ctx,
        if own {
            Permission::CommentKanban
        } else {
            Permission::ManageKanban
        },
    )
    .await?;
    throttle(ctx).await?;
    Ok(card)
}

/// Another manager may have deleted it during the wait for the board.
async fn revision(ctx: &mut Ctx, comment: &Id) -> Result<i64> {
    let find = "SELECT revision FROM card_comments WHERE id = $1";
    let found: Option<i64> = sqlx::query_scalar(find)
        .bind(comment.as_str())
        .fetch_optional(ctx.db())
        .await?;
    found.ok_or_else(Error::not_found)
}

impl Handle for EditComment {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let card = enter(ctx, &self.comment).await?;
        check_body(&self.body)?;
        if revision(ctx, &self.comment).await? != self.revision {
            return Err(Error::conflict(
                "This comment was changed meanwhile. Compare it with yours before you save.",
            ));
        }
        let now = ctx.now;
        let sealed = content::seal(&ctx.state, scope::BOARD_COMMENT, &self.comment, &self.body)?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE card_comments SET body = $2, updated_at = $3, revision = revision + 1
             WHERE id = $1 RETURNING revision",
        )
        .bind(self.comment.as_str())
        .bind(sealed)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        cards::touched(ctx, &card).await?;
        ctx.emit(
            card_stream(&card.id),
            "comment",
            json!({"id": self.comment}),
        );
        activity(ctx, &card.id, "Edited a comment").await?;
        Ok(revision)
    }
}

impl Handle for DeleteComment {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let card = enter(ctx, &self.comment).await?;
        content::as_seen(self.revision, revision(ctx, &self.comment).await?)?;
        let done = sqlx::query("DELETE FROM card_comments WHERE id = $1")
            .bind(self.comment.as_str())
            .execute(ctx.db())
            .await?;
        if done.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        ctx.emit(
            card_stream(&card.id),
            "comment",
            json!({"id": self.comment}),
        );
        activity(ctx, &card.id, "Deleted a comment").await
    }
}
