//! Reactions. An emoji is content, so it is sealed. Postgres can't compare
//! sealed values, so each emoji on a message has one row, found by opening them.
use super::{
    channel_of,
    history::page,
    hook::{self, Happening},
    message_changed, reads,
    store::{Stored, emoji_context, open},
};
use crate::{
    Answer, Ctx, Error, Handle, Result, State, View,
    access::{Permission, Scope, require},
    stored_id,
};
use aulora_api::{
    Id,
    access::Page,
    chat::{React, Reactors},
};
use sqlx::PgConnection;

/// Different emojis on one message.
const MAX_EMOJIS: usize = 50;
/// In bytes. The longest emojis have some 35.
const MAX_EMOJI: usize = 64;
const PAGE: usize = 100;

/// Everything that a picker offers, and also newer ones that this server doesn't know.
fn can_be_emoji(text: &str) -> bool {
    let odd = |c: char| c.is_whitespace() || c.is_control();
    (1..=MAX_EMOJI).contains(&text.len()) && !text.contains(odd)
}

/// How many emojis a message has, and the row of this one.
async fn find(
    state: &State,
    db: &mut PgConnection,
    message: &Id,
    emoji: &str,
) -> Result<(usize, Option<String>)> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT id, emoji FROM reaction_emojis WHERE message_id = $1 ORDER BY created_at, id",
    )
    .bind(message.as_str())
    .fetch_all(db)
    .await?;
    let context = emoji_context(message.as_str());
    let count = rows.len();
    let found = rows
        .into_iter()
        .find(|(_, sealed)| open(state, &context, sealed).as_deref() == Some(emoji));
    Ok((count, found.map(|(id, _)| id)))
}

impl Handle for React {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let channel = channel_of(ctx.db(), &self.message).await?;
        let scope = Scope::Channel(channel.clone());
        require(ctx.db(), &user, Permission::AddReactions, &scope, now).await?;
        if !can_be_emoji(&self.emoji) {
            return Err(Error::invalid("That isn't an emoji."));
        }
        // Two people who add the same emoji have to share its row.
        let message = Stored::lock(ctx.db(), &self.message).await?;
        if message.deleted_at.is_some() {
            return Err(Error::conflict("That message was deleted."));
        }
        let state = ctx.state.clone();
        let (count, row) = find(&state, ctx.db(), &self.message, &self.emoji).await?;
        let changed = match (self.on, row) {
            (true, Some(row)) => add(ctx, &row, &user).await?,
            (true, None) => {
                if count >= MAX_EMOJIS {
                    return Err(Error::conflict("That message has too many reactions."));
                }
                let id = ctx.new_id();
                let sealed = state
                    .keys()
                    .seal_string(&emoji_context(self.message.as_str()), &self.emoji)
                    .map_err(anyhow::Error::from)?;
                sqlx::query("INSERT INTO reaction_emojis VALUES ($1, $2, $3, $4)")
                    .bind(id.as_str())
                    .bind(self.message.as_str())
                    .bind(sealed)
                    .bind(now)
                    .execute(ctx.db())
                    .await?;
                add(ctx, id.as_str(), &user).await?
            }
            (false, Some(row)) => remove(ctx.db(), &row, &user).await?,
            (false, None) => false,
        };
        if !changed {
            return Ok(());
        }
        message_changed(ctx, &channel, &self.message);
        let what = Happening::Reacted {
            channel: &channel,
            message: &self.message,
            user: &user,
            emoji: &self.emoji,
            added: self.on,
        };
        hook::tell(ctx, what).await
    }
}

/// Returns false if it was there already.
async fn add(ctx: &mut Ctx, emoji: &str, user: &Id) -> Result<bool> {
    let (id, now) = (ctx.new_id(), ctx.now);
    let done = sqlx::query(
        "INSERT INTO reactions VALUES ($1, $2, $3, $4) ON CONFLICT (emoji_id, user_id) DO NOTHING",
    )
    .bind(id.as_str())
    .bind(emoji)
    .bind(user.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Returns false if there was none. The last one takes the emoji with it.
async fn remove(db: &mut PgConnection, emoji: &str, user: &Id) -> Result<bool> {
    let done = sqlx::query("DELETE FROM reactions WHERE emoji_id = $1 AND user_id = $2")
        .bind(emoji)
        .bind(user.as_str())
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "DELETE FROM reaction_emojis e WHERE id = $1
         AND NOT EXISTS (SELECT 1 FROM reactions WHERE emoji_id = e.id)",
    )
    .bind(emoji)
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}

impl Answer for Reactors {
    async fn run(self, view: &mut View) -> Result<Page<Id>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let channel = channel_of(view.db(), &self.message).await?;
        reads(view.db(), &user, &channel, now).await?;
        let (_, row) = find(&state, view.db(), &self.message, &self.emoji).await?;
        let Some(row) = row else {
            return Ok(Page {
                items: Vec::new(),
                next: None,
            });
        };
        let (at, id) = self.after.map(|cursor| (cursor.at, cursor.id)).unzip();
        let rows = sqlx::query_as::<_, (String, i64, String)>(
            "SELECT user_id, created_at, id FROM reactions WHERE emoji_id = $1
             AND ($2::bigint IS NULL OR (created_at, id) > ($2, $3))
             ORDER BY created_at, id LIMIT $4",
        )
        .bind(row)
        .bind(at)
        .bind(id)
        .bind(PAGE as i64 + 1)
        .fetch_all(view.db())
        .await?;
        let rows = page(rows, PAGE, |(_, at, id)| (*at, id.clone()));
        let items = rows.items.into_iter().map(|(user, _, _)| stored_id(user));
        Ok(Page {
            items: items.collect::<Result<_>>()?,
            next: rows.next,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_client_emoji::{Tone, all};

    #[test]
    fn every_emoji_of_the_picker_can_be_a_reaction() {
        for emoji in all() {
            let mut texts = vec![emoji.with(None)];
            for first in Tone::ALL {
                texts.push(emoji.with(Some(first)));
                texts.extend(
                    Tone::ALL
                        .map(|second| emoji.with_two(first, second))
                        .into_iter()
                        .flatten(),
                );
            }
            for text in texts {
                assert!(can_be_emoji(&text), "{}", emoji.name);
            }
        }
        for odd in ["", " ", "a b", "a\n", &"👍".repeat(17)] {
            assert!(!can_be_emoji(odd), "{odd:?}");
        }
    }
}
