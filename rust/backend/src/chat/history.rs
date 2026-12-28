//! Reading the past: windows, single messages, pins and the archive.
use super::{
    channel_of, reads,
    store::{self, Line, Stored},
};
use crate::{Answer, Error, Result, View, access::readable_channels};
use aulora_api::{
    Id,
    access::{Cursor, Page},
    chat::{
        Anchor, Archive, ArchivePage, History, Locate, Located, MAX_MESSAGES, Message,
        MessagesById, Pins, Window,
    },
};
use std::collections::{HashMap, HashSet};

/// The newest messages of a snapshot, and the most in one window. As in 1.x.
pub(super) const WINDOW: usize = 100;
/// Around a message that someone jumps to: twenty before it, and after it too.
const NEARBY: usize = 41;
const PINS: usize = 50;

pub(super) fn limit(wanted: Option<u32>) -> usize {
    wanted.map_or(WINDOW, |limit| (limit as usize).clamp(1, WINDOW))
}

/// Cuts off the row that was read to see whether there are more.
pub(super) fn page<T>(
    mut items: Vec<T>,
    size: usize,
    place: impl Fn(&T) -> (i64, String),
) -> Page<T> {
    let more = items.len() > size;
    items.truncate(size);
    let next = items.last().filter(|_| more).map(|last| {
        let (at, id) = place(last);
        Cursor { at, id }
    });
    Page { items, next }
}

impl Answer for History {
    async fn run(self, view: &mut View) -> Result<Window> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        reads(view.db(), &user, &self.channel, now).await?;
        let line = Line::Channel(&self.channel);
        let limit = limit(self.limit);
        store::window(&state, view.db(), &user, &line, self.from, limit).await
    }
}

impl Answer for Locate {
    async fn run(self, view: &mut View) -> Result<Located> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let channel = channel_of(view.db(), &self.message).await?;
        reads(view.db(), &user, &channel, now).await?;
        let found = Stored::one(view.db(), &self.message).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let mut rows = vec![found];
        let root = rows[0].thread.clone();
        if let Some(root) = &root {
            rows.extend(Stored::many(view.db(), std::slice::from_ref(root)).await?);
        }
        // The thread of a reply can be read after its first message was deleted. That one is
        // only a marker then.
        let leads = rows[0].deleted_at.is_none() && rows.len() == 1 + usize::from(root.is_some());
        if !leads {
            return Err(Error::not_found());
        }
        let from = Anchor::Around(rows.last().map_or(0, |row| row.seq));
        let line = Line::Channel(&channel);
        let window = store::window(&state, view.db(), &user, &line, from, NEARBY).await?;
        let mut shown = store::messages(&state, view.db(), &user, rows).await?;
        let root = if shown.len() > 1 { shown.pop() } else { None };
        Ok(Located {
            message: shown.pop().ok_or_else(Error::not_found)?,
            root,
            window,
        })
    }
}

impl Answer for MessagesById {
    async fn run(self, view: &mut View) -> Result<Vec<Message>> {
        if self.messages.len() > MAX_MESSAGES {
            return Err(Error::invalid("That's too many messages at once."));
        }
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let readable: HashSet<Id> = readable_channels(view.db(), &user, now)
            .await?
            .into_iter()
            .collect();
        let wanted = super::mentions::names(&self.messages);
        let rows = Stored::many(view.db(), &wanted).await?;
        let rows = rows
            .into_iter()
            .filter(|row| Id::new(row.channel.as_str()).is_some_and(|id| readable.contains(&id)))
            .collect();
        let found = store::messages(&state, view.db(), &user, rows).await?;
        let mut found: HashMap<Id, Message> = found
            .into_iter()
            .map(|message| (message.id.clone(), message))
            .collect();
        Ok(self
            .messages
            .iter()
            .filter_map(|id| found.remove(id))
            .collect())
    }
}

impl Answer for Archive {
    async fn run(self, view: &mut View) -> Result<ArchivePage> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        reads(view.db(), &user, &self.channel, now).await?;
        let before = self.before.unwrap_or(i64::MAX);
        let size = WINDOW as i64;
        let mut rows = Stored::everything(view.db(), &self.channel, before, size + 1).await?;
        let more = rows.len() > WINDOW;
        rows.truncate(WINDOW);
        let last = rows.last().map(|row| row.seq);
        Ok(ArchivePage {
            messages: store::messages(&state, view.db(), &user, rows).await?,
            before: last.filter(|_| more),
        })
    }
}

impl Answer for Pins {
    async fn run(self, view: &mut View) -> Result<Page<Message>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        reads(view.db(), &user, &self.channel, now).await?;
        let before = self.before.map(|cursor| (cursor.at, cursor.id)).unzip();
        let rows = Stored::pinned(view.db(), &self.channel, before, PINS as i64 + 1).await?;
        let rows = page(rows, PINS, |row| {
            (row.pinned_at.unwrap_or_default(), row.id.clone())
        });
        Ok(Page {
            items: store::messages(&state, view.db(), &user, rows.items).await?,
            next: rows.next,
        })
    }
}
