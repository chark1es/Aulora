//! Cards under messages with GitHub links.
//!
//! A link alone shows nothing but its address, and each reader's client asks
//! what their own account sees. An author can also show everyone the title and
//! state, after they saw in a preview what that is. The server never does it by
//! itself, because a title in a private repository is private.
use super::{links, share::shared};
use crate::{
    Answer, Ctx, Error, Handle, Happening, MessageHook, Result, State, View,
    access::{self, Permission, Scope},
    chat::recall,
    connections::{open, seal},
    stored_id,
};
use aulora_api::{
    Code, Id,
    github::{Card, GetCards, MAX_CARDS, MAX_MESSAGES, ShareLink, Shared, UnshareLink},
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::HashMap;

pub(super) const CARD: &str = "github.card";

/// Readers ask for the cards of this message again.
fn changed(ctx: &mut Ctx, channel: &Id, message: &Id) {
    ctx.emit(
        format!("chat:{channel}"),
        "github",
        json!({"message": message}),
    );
}

/// Whether two addresses are about the same thing. GitHub ignores case.
fn same(one: &links::Link, other: &links::Link) -> bool {
    one.item == other.item && one.repository.eq_ignore_ascii_case(&other.repository)
}

/// The cards of one message, with their IDs.
async fn of(state: &State, db: &mut PgConnection, message: &Id) -> Result<Vec<(String, Shared)>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, shared FROM github_cards WHERE message_id = $1 ORDER BY id")
            .bind(message.as_str())
            .fetch_all(db)
            .await?;
    rows.into_iter()
        .map(|(id, sealed)| {
            let shared = open(state, CARD, message.as_str(), &sealed)?;
            Ok((id, shared))
        })
        .collect()
}

async fn remove(db: &mut PgConnection, cards: &[String]) -> Result<()> {
    sqlx::query("DELETE FROM github_cards WHERE id = ANY($1)")
        .bind(cards)
        .execute(db)
        .await?;
    Ok(())
}

/// The channel and text of the caller's own message, if they may still edit it.
/// The message stays as it is until the command commits.
async fn own(ctx: &mut Ctx, message: &Id) -> Result<(Id, String)> {
    let (state, user, now) = (ctx.state.clone(), ctx.user()?, ctx.now);
    let channel: Option<String> =
        sqlx::query_scalar("SELECT channel_id FROM messages WHERE id = $1")
            .bind(message.as_str())
            .fetch_optional(ctx.db())
            .await?;
    let channel = stored_id(channel.ok_or_else(Error::not_found)?)?;
    let scope = Scope::Channel(channel.clone());
    let member = access::require(ctx.db(), &user, Permission::ViewChannel, &scope, now).await?;
    access::participates(&member, now)?;
    if member.is_archived() {
        return Err(Error::new(
            Code::Denied,
            "This channel is archived. Restore it first.",
        ));
    }
    sqlx::query("SELECT 1 FROM messages WHERE id = $1 FOR NO KEY UPDATE")
        .bind(message.as_str())
        .execute(ctx.db())
        .await?;
    let found = recall(&state, ctx.db(), message).await?;
    let found = found.ok_or_else(Error::not_found)?;
    if found.author != user || found.system.is_some() {
        return Err(Error::denied());
    }
    Ok((channel, found.body))
}

impl Handle for ShareLink {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let state = ctx.state.clone();
        let (channel, body) = own(ctx, &self.message).await?;
        let shared = shared(ctx, &self.preview).await?;
        let link = links::link(&shared.url).ok_or_else(Error::not_found)?;
        if !links::links(&body).iter().any(|other| same(&link, other)) {
            return Err(Error::invalid("The message doesn't have that link."));
        }
        let cards = of(&state, ctx.db(), &self.message).await?;
        let known = cards.len();
        // Sharing it again replaces the old state.
        let old: Vec<String> = cards
            .into_iter()
            .filter(|(_, card)| links::link(&card.url).is_some_and(|other| same(&link, &other)))
            .map(|(id, _)| id)
            .collect();
        if known - old.len() >= MAX_CARDS {
            return Err(Error::invalid(format!(
                "A message can show {MAX_CARDS} links."
            )));
        }
        remove(ctx.db(), &old).await?;
        let (id, now) = (ctx.new_id(), ctx.now);
        sqlx::query("INSERT INTO github_cards VALUES ($1, $2, $3, $4)")
            .bind(id.as_str())
            .bind(self.message.as_str())
            .bind(seal(&state, CARD, self.message.as_str(), &shared)?)
            .bind(now)
            .execute(ctx.db())
            .await?;
        changed(ctx, &channel, &self.message);
        Ok(())
    }
}

impl Handle for UnshareLink {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let state = ctx.state.clone();
        let (channel, _) = own(ctx, &self.message).await?;
        let link = links::link(&self.url).ok_or_else(Error::not_found)?;
        let mut cards = of(&state, ctx.db(), &self.message).await?;
        cards.retain(|(_, card)| links::link(&card.url).is_some_and(|other| same(&link, &other)));
        if cards.is_empty() {
            return Ok(());
        }
        let cards: Vec<String> = cards.into_iter().map(|(id, _)| id).collect();
        remove(ctx.db(), &cards).await?;
        changed(ctx, &channel, &self.message);
        Ok(())
    }
}

impl Answer for GetCards {
    /// Messages that the caller can't read are left out, as if they had none.
    async fn run(self, view: &mut View) -> Result<Vec<Card>> {
        if self.messages.len() > MAX_MESSAGES {
            return Err(Error::invalid("That's too many messages at once."));
        }
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let wanted: Vec<&str> = self.messages.iter().map(Id::as_str).collect();
        let rows: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT m.channel_id, c.message_id, c.shared FROM github_cards c
             JOIN messages m ON m.id = c.message_id
             WHERE c.message_id = ANY($1) AND m.deleted_at IS NULL ORDER BY c.message_id, c.id",
        )
        .bind(wanted)
        .fetch_all(view.db())
        .await?;
        let mut readable: HashMap<String, bool> = HashMap::new();
        let mut cards = Vec::with_capacity(rows.len());
        for (channel, message, sealed) in rows {
            let may = match readable.get(&channel) {
                Some(may) => *may,
                None => {
                    let scope = Scope::Channel(stored_id(channel.clone())?);
                    let read = Permission::ReadHistory;
                    let may = match access::allowed(view.db(), &user, read, &scope, now).await {
                        Ok(_) => true,
                        Err(Error::Failure(_)) => false,
                        Err(e) => return Err(e),
                    };
                    readable.insert(channel, may);
                    may
                }
            };
            if may {
                let shared = open(&state, CARD, &message, &sealed)?;
                let message = stored_id(message)?;
                cards.push(Card { message, shared });
            }
        }
        Ok(cards)
    }
}

/// Keeps the cards true to their messages.
pub(super) struct Follow;
impl MessageHook for Follow {
    async fn on(ctx: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        match what {
            Happening::Edited {
                channel,
                message,
                body,
            } => {
                let state = ctx.state.clone();
                let mut cards = of(&state, ctx.db(), message).await?;
                let left = links::links(body);
                cards.retain(|(_, card)| {
                    !links::link(&card.url)
                        .is_some_and(|link| left.iter().any(|other| same(&link, other)))
                });
                if !cards.is_empty() {
                    let cards: Vec<String> = cards.into_iter().map(|(id, _)| id).collect();
                    remove(ctx.db(), &cards).await?;
                    changed(ctx, channel, message);
                }
            }
            Happening::Deleted { messages, .. } => {
                let messages: Vec<&str> = messages.iter().map(Id::as_str).collect();
                sqlx::query("DELETE FROM github_cards WHERE message_id = ANY($1)")
                    .bind(messages)
                    .execute(ctx.db())
                    .await?;
            }
            Happening::Posted(_) | Happening::Reacted { .. } => {}
        }
        Ok(())
    }
}
