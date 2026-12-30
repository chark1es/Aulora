//! Nobody gets through a bot where they don't get themselves.
//!
//! Whoever has a bot's token or decides what its program does gets whatever the bot gets. So in
//! every channel they have to open as much as the bot does, and decide as much about what others
//! do there. Which rights that are is in `access`. What names the bot is different: a
//! conversation, a private board or a file. Whoever lets a bot in there lets in those who run it.
//! But nobody who comes later gets what was there before, so the bot leaves what they aren't in.
use crate::{
    Ctx, Error, Job, Result, Run,
    access::{At, Permission, Permissions, SHOWS, bot_leaves, bot_left, change, compare},
    board,
    chat::{Post, post},
    files, stored_id,
};
use aulora_api::{Code, Id, bots::Bot, chat::System};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashMap, HashSet};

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

/// Where the bot gets and this person doesn't, at this moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Beyond {
    /// `false` if they aren't a member any more.
    pub is_member: bool,
    /// Rights that they couldn't give to the bot.
    pub rights: Permissions,
    /// With what only the bot may do there.
    pub channels: HashMap<Id, Permissions>,
    conversations: HashMap<Id, Permissions>,
    /// Those that only the bot may change.
    pub categories: HashSet<Id>,
    /// Private boards and files that name the bot. One that the bot owns isn't among them: it
    /// comes with the bot, like its code.
    pub boards: HashSet<Id>,
    pub files: HashSet<Id>,
}

impl Beyond {
    pub async fn of(db: &mut PgConnection, bot: &Bot, user: &Id, now: i64) -> Result<Self> {
        Self::of_account(db, &bot.user, user, now).await
    }

    pub async fn of_account(
        db: &mut PgConnection,
        account: &Id,
        user: &Id,
        now: i64,
    ) -> Result<Self> {
        let found = compare(&mut *db, account, user, now).await?;
        let mut beyond = Self {
            is_member: found.is_member,
            // Administrators hand out anything.
            rights: if found.held.contains(Permission::Administrator) {
                Permissions::NONE
            } else {
                found.grants.without(found.held)
            },
            ..Self::default()
        };
        for one in found.further {
            match one.at {
                At::Channel(id) => {
                    beyond.channels.insert(id, one.more);
                }
                At::Conversation(id) => {
                    beyond.conversations.insert(id, one.more);
                }
                At::Category(id) => {
                    beyond.categories.insert(id);
                }
            }
        }
        // Whoever manages boards sees each of them.
        if found.grants.has(Permission::ViewKanban) && !found.held.has(Permission::ManageKanban) {
            beyond.boards = board::closed_to(&mut *db, account, user).await?;
        }
        beyond.files = files::closed_to(db, account, user, &found.seen).await?;
        Ok(beyond)
    }

    /// What wasn't among these before.
    pub fn since(mut self, before: &Self) -> Self {
        for (now, before) in [
            (&mut self.channels, &before.channels),
            (&mut self.conversations, &before.conversations),
        ] {
            now.retain(|id, more| {
                let known = before.get(id).copied().unwrap_or(Permissions::NONE);
                *more = more.without(known);
                !more.is_empty()
            });
        }
        self.categories.retain(|id| !before.categories.contains(id));
        self.boards.retain(|id| !before.boards.contains(id));
        self.files.retain(|id| !before.files.contains(id));
        self
    }

    /// Without these rights in one channel.
    pub fn except_in(&mut self, channel: &Id, given: Permissions) {
        if let Some(more) = self.channels.get_mut(channel) {
            *more = more.without(given);
            if more.is_empty() {
                self.channels.remove(channel);
            }
        }
    }

    /// Without these rights, wherever they are.
    pub fn except(&mut self, given: Permissions) {
        self.channels.retain(|_, more| {
            *more = more.without(given);
            !more.is_empty()
        });
        if given.contains(Permission::ManageChannels) {
            self.categories.clear();
        }
    }

    /// Whether there is anything but conversations.
    pub fn is_more(&self) -> bool {
        !(self.channels.is_empty()
            && self.categories.is_empty()
            && self.boards.is_empty()
            && self.files.is_empty())
    }

    /// Refuses if there is a channel or a category. It names none, because this person may not
    /// know of it.
    pub fn check(&self) -> Result<()> {
        if self.channels.is_empty() && self.categories.is_empty() {
            return Ok(());
        }
        Err(Error::new(
            Code::Denied,
            "This bot can see, read or manage something in a channel or category where you can't, \
             so its token, its code and more rights would let you do that too. Limit it to \
             channels where you can do as much, take rights from it, or ask somebody who can. You \
             can still switch it off, revoke its token or delete it.",
        ))
    }

    /// The same for what its program prints. That can quote what the bot sees, and nobody decides
    /// anything by reading it.
    pub fn check_log(&self) -> Result<()> {
        let mut channels = self.channels.values();
        if channels.all(|more| more.both(SHOWS).is_empty()) {
            return Ok(());
        }
        Err(Error::new(
            Code::Denied,
            "This bot sees or reads something in a channel where you can't, and its log can quote \
             that. Limit it to channels where you see as much, or ask somebody who does.",
        ))
    }

    /// The bot serves this person from now on, so it leaves what they aren't in.
    pub async fn leave(self, ctx: &mut Ctx, bot: &Bot, by: &Id, change: Change) -> Result<()> {
        if !self.conversations.is_empty() {
            let left = sorted(self.conversations.into_keys());
            bot_leaves(ctx, &bot.user, &left, by, change.kind()).await?;
            let now = ctx.now;
            ctx.enqueue(&Farewells {}, Some("farewells"), now).await?;
        }
        if !self.boards.is_empty() {
            board::bot_leaves(ctx, &bot.user, &sorted(self.boards)).await?;
        }
        if !self.files.is_empty() {
            files::bot_leaves(ctx, &bot.user, &sorted(self.files)).await?;
        }
        Ok(())
    }

    /// As the database keeps what somebody was let into, without conversations.
    pub fn stored(&self) -> Vec<String> {
        let channels = self.channels.iter();
        let channels = channels.map(|(id, more)| format!("channel:{}:{id}", more.bits()));
        let categories = self.categories.iter().map(|id| format!("category:{id}"));
        let boards = self.boards.iter().map(|id| format!("board:{id}"));
        let files = self.files.iter().map(|id| format!("file:{id}"));
        let all = channels.chain(categories).chain(boards).chain(files);
        let all: BTreeSet<String> = all.collect();
        all.into_iter().collect()
    }

    pub fn from_stored(all: Vec<String>) -> Result<Self> {
        let mut beyond = Self::default();
        for one in all {
            let malformed = || anyhow::anyhow!("what a bot opens beyond its holder is malformed");
            let (kind, rest) = one.split_once(':').ok_or_else(malformed)?;
            match kind {
                "channel" => {
                    let (more, id) = rest.split_once(':').ok_or_else(malformed)?;
                    let more = more.parse::<u64>().map_err(|_| malformed())?;
                    let id = stored_id(id.to_owned())?;
                    beyond.channels.insert(id, Permissions::from_bits(more));
                }
                "category" => {
                    beyond.categories.insert(stored_id(rest.to_owned())?);
                }
                "board" => {
                    beyond.boards.insert(stored_id(rest.to_owned())?);
                }
                "file" => {
                    beyond.files.insert(stored_id(rest.to_owned())?);
                }
                _ => return Err(malformed().into()),
            }
        }
        Ok(beyond)
    }
}

/// Everybody locks them in this order.
fn sorted(ids: impl IntoIterator<Item = Id>) -> Vec<Id> {
    let mut ids: Vec<Id> = ids.into_iter().collect();
    ids.sort();
    ids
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
        if beyond.check_log().is_err() {
            bot.status_message = Some(
                "What it said isn't shown, because it sees more in a channel than you do.".into(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_somebody_was_let_into_is_kept_as_it_was() {
        let id = |name: &str| Id::new(name).unwrap();
        let read = Permissions::of(&[Permission::ReadHistory]);
        let more = read.with(Permissions::of(&[Permission::Connect]));
        let before = Beyond {
            channels: HashMap::from([(id("a"), read)]),
            categories: HashSet::from([id("c")]),
            boards: HashSet::from([id("b")]),
            files: HashSet::from([id("f")]),
            ..Beyond::default()
        };
        let stored = before.stored();
        assert_eq!(
            stored,
            ["board:b", "category:c", "channel:2097152:a", "file:f"]
        );
        assert_eq!(Beyond::from_stored(stored).unwrap(), before);
        for bad in ["a", "channel:a", "channel:x:a", "note:a"] {
            assert!(Beyond::from_stored(vec![bad.into()]).is_err(), "{bad}");
        }
        // More in a channel that is known is new, and only that.
        let now = Beyond {
            channels: HashMap::from([(id("a"), more)]),
            ..before.clone()
        };
        let new = now.since(&before);
        let connect = Permissions::of(&[Permission::Connect]);
        assert_eq!(new.channels, HashMap::from([(id("a"), connect)]));
        assert!(new.is_more() && new.boards.is_empty() && new.files.is_empty());
        assert!(!before.clone().since(&before).is_more());

        // A right that the bot was given on purpose, and nothing beside it.
        let mut now = before.clone();
        now.except_in(&id("b"), read);
        assert_eq!(now, before);
        now.except_in(&id("a"), read);
        assert!(now.channels.is_empty() && now.categories == before.categories);
        let mut now = before;
        now.except(Permissions::of(&[Permission::ManageChannels]));
        assert!(now.categories.is_empty() && now.channels[&id("a")] == read);
        now.except(read);
        assert!(now.channels.is_empty() && now.is_more());
    }
}
