//! Nobody reads through a bot what they can't read themselves.
//!
//! Whoever has a bot's token or decides what its program does reads what the bot reads. So
//! they have to read every channel that it reads. Conversations are different: whoever
//! writes to a bot writes to those who run it. But nobody who comes later reads what was
//! written before, so the bot leaves the conversations that they aren't in.
use crate::{
    Ctx, Error, Job, Result, Run,
    access::{bot_leaves, bot_left, change, reads_beyond},
    chat::{Post, post},
};
use aulora_api::{Code, Id, bots::Bot, chat::System};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::HashSet;

/// What somebody does to a bot, by which it begins to serve them.
#[derive(Clone, Copy)]
pub(super) enum Change {
    Token,
    Code,
    Rights,
}

impl Change {
    /// The kind of the line in a conversation.
    fn kind(self) -> &'static str {
        match self {
            Self::Token => "bot.token",
            Self::Code => "bot.code",
            Self::Rights => "bot.rights",
        }
    }
}

/// Where the bot reads and this person doesn't, at this moment.
pub(super) struct Beyond {
    channels: HashSet<Id>,
    conversations: HashSet<Id>,
}

impl Beyond {
    pub async fn of(db: &mut PgConnection, bot: &Bot, user: &Id, now: i64) -> Result<Self> {
        let (conversations, channels): (Vec<_>, Vec<_>) = reads_beyond(db, &bot.user, user, now)
            .await?
            .into_iter()
            .partition(|(_, direct)| *direct);
        let ids = |places: Vec<(Id, bool)>| places.into_iter().map(|(id, _)| id).collect();
        Ok(Self {
            channels: ids(channels),
            conversations: ids(conversations),
        })
    }

    /// What wasn't among these before.
    pub fn since(mut self, before: &Self) -> Self {
        self.channels.retain(|id| !before.channels.contains(id));
        self.conversations
            .retain(|id| !before.conversations.contains(id));
        self
    }

    /// Refuses if there is a channel. It names none, because this person may not know of it.
    pub fn check(&self) -> Result<()> {
        if self.channels.is_empty() {
            return Ok(());
        }
        Err(Error::new(
            Code::Denied,
            "This bot can read a channel that you can't read, so its token, its code, its log \
             and more rights would let you read there. Limit it to channels that you can read, \
             or ask somebody who can read all of them. You can still switch it off, revoke its \
             token or delete it.",
        ))
    }

    /// The bot serves this person from now on, so it leaves the conversations.
    pub async fn leave(self, ctx: &mut Ctx, bot: &Bot, by: &Id, change: Change) -> Result<()> {
        if self.conversations.is_empty() {
            return Ok(());
        }
        let mut left: Vec<Id> = self.conversations.into_iter().collect();
        left.sort();
        bot_leaves(ctx, &bot.user, &left, by, change.kind()).await?;
        let now = ctx.now;
        ctx.enqueue(&Farewells {}, Some("farewells"), now).await
    }
}

/// Takes out what a program said when it crashed, if this person may not read its log. It
/// can quote a message.
pub(super) async fn discreet(
    db: &mut PgConnection,
    user: &Id,
    bots: &mut [Bot],
    now: i64,
) -> Result<()> {
    for bot in bots {
        if bot.status_message.is_none() {
            continue;
        }
        let beyond = Beyond::of(&mut *db, bot, user, now).await?;
        if beyond.check().is_err() {
            bot.status_message = Some(
                "What it said isn't shown, because it can read a channel that you can't read."
                    .into(),
            );
        }
    }
    Ok(())
}

/// Tells the people of each conversation that a bot has left it, and why.
#[derive(Serialize, Deserialize)]
pub(super) struct Farewells {}

impl Job for Farewells {
    const KIND: &'static str = "bots.farewells";

    async fn run(self, run: &Run) -> Result<()> {
        loop {
            let mut ctx = run.begin().await?;
            change(ctx.db()).await?;
            let Some(farewell) = bot_left(&mut ctx).await? else {
                return Ok(());
            };
            let line = Post::Line(System {
                kind: farewell.change.clone(),
                target: Some(farewell.bot.clone()),
            });
            match post(&mut ctx, &farewell.by, &farewell.channel, line).await {
                Ok(_) => {}
                // It is archived, so nobody can write to the bot there anyway.
                Err(e) if e.code() == Code::Denied => {}
                Err(e) => return Err(e),
            }
            farewell.told(&mut ctx).await?;
            ctx.commit().await?;
        }
    }
}
