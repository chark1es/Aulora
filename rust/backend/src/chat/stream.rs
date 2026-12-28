//! The two live feeds of a channel.
use super::{
    history::WINDOW,
    may_follow,
    mentions::names,
    reads,
    store::{self, Line, Stored},
    unread,
};
use crate::{
    Error, Event, Result, Stream, View,
    access::{Permission, Scope, allowed},
};
use aulora_api::{
    Code, Id, MAX_SERVER_FRAME,
    chat::{Anchor, ChannelSnapshot, TYPING_MS, Typing, Typist},
};
use serde_json::Value;
use std::collections::HashMap;

/// A snapshot is one frame. A hundred messages usually take a few per cent of
/// it, and nobody can fill it on purpose to keep others out of the channel.
const BUDGET: usize = MAX_SERVER_FRAME / 2;

fn channel(key: &str) -> Result<Id> {
    Id::new(key).ok_or_else(Error::not_found)
}

pub(super) struct Chat;
impl Stream for Chat {
    const PREFIX: &'static str = "chat";

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        reads(view.db(), &user, &channel(key)?, now).await
    }

    async fn allowed(view: &mut View, keys: &[String]) -> Result<Vec<bool>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        may_follow(view.db(), &user, keys, now, |_| true).await
    }

    async fn snapshot(view: &mut View, key: &str) -> Result<Value> {
        let (state, user) = (view.state.clone(), view.caller.user.clone());
        let channel = channel(key)?;
        let line = Line::Channel(&channel);
        let newest = Anchor::Newest;
        let mut window = store::window(&state, view.db(), &user, &line, newest, WINDOW).await?;
        let (mut size, mut kept) = (0, 0);
        for message in window.messages.iter().rev() {
            size += serde_json::to_string(message)?.len();
            if size > BUDGET {
                break;
            }
            kept += 1;
        }
        let cut = window.messages.len() - kept;
        window.messages.drain(..cut);
        window.older |= cut > 0;
        Ok(serde_json::to_value(ChannelSnapshot {
            window,
            read: unread::mark(view.db(), &user, &channel).await?,
        })?)
    }

    /// Reads each message once for the whole batch, as it is now. Of several
    /// events about one message, the last says everything.
    async fn hydrate(view: &mut View, key: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user) = (view.state.clone(), view.caller.user.clone());
        let mut last: HashMap<Id, usize> = HashMap::new();
        for (at, event) in events.iter().enumerate() {
            if let Some(id) = subject(event) {
                last.insert(id, at);
            }
        }
        let wanted: Vec<Id> = last.keys().cloned().collect();
        let mut rows = Stored::many(view.db(), &names(&wanted)).await?;
        // An event can't bring in what is in another channel.
        rows.retain(|row| row.channel == key);
        let mut found = HashMap::new();
        for message in store::messages(&state, view.db(), &user, rows).await? {
            found.insert(message.id.clone(), message);
        }
        events
            .iter()
            .enumerate()
            .map(|(at, event)| {
                if event.kind != "message" {
                    return Ok(Some(event.data.clone()));
                }
                let message = subject(event)
                    .filter(|id| last.get(id) == Some(&at))
                    .and_then(|id| found.remove(&id));
                Ok(message.map(serde_json::to_value).transpose()?)
            })
            .collect()
    }

    async fn signal(view: &mut View, key: &str, kind: &str, data: Value) -> Result<Value> {
        if kind != "typing" {
            return Err(Error::invalid("This stream doesn't know that signal."));
        }
        let typing: Typing = serde_json::from_value(data)
            .map_err(|_| Error::invalid("The signal has missing or malformed fields."))?;
        let (user, now) = (view.caller.user.clone(), view.now);
        let scope = Scope::Channel(channel(key)?);
        // This also refuses a timeout and an archived channel. Whoever can't
        // write may still read, and a denied signal would end their stream.
        let ignored = || Error::invalid("You can't write here.");
        let member = allowed(view.db(), &user, Permission::SendMessages, &scope, now)
            .await
            .map_err(|error| match error.code() {
                Code::Denied => ignored(),
                _ => error,
            })?;
        let replies = typing.thread.is_none() || member.has(Permission::SendInThreads);
        if !member.has(Permission::ViewChannel) || !replies {
            return Err(ignored());
        }
        Ok(serde_json::to_value(Typist {
            user,
            thread: typing.thread,
            until: if typing.typing { now + TYPING_MS } else { now },
        })?)
    }
}

/// The message that an event is about.
fn subject(event: &Event) -> Option<Id> {
    if event.kind != "message" {
        return None;
    }
    Id::new(event.data["id"].as_str()?)
}

/// Costs a reader a few counts for each burst of messages, and no content. It is
/// for the channels in a list that aren't open.
pub(super) struct Activity;
impl Stream for Activity {
    const PREFIX: &'static str = "activity";
    const BESIDE: bool = true;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        unread::counts(view.db(), &user, &channel(key)?, now).await
    }

    async fn allowed(view: &mut View, keys: &[String]) -> Result<Vec<bool>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        may_follow(view.db(), &user, keys, now, unread::counted).await
    }

    async fn snapshot(view: &mut View, key: &str) -> Result<Value> {
        let user = view.caller.user.clone();
        let counts = unread::load(view.db(), &user, &[key.to_owned()]).await?;
        let counts = counts.into_iter().next().ok_or_else(Error::not_found)?;
        Ok(serde_json::to_value(counts)?)
    }

    async fn snapshots(view: &mut View, keys: &[String]) -> Result<Vec<Value>> {
        let user = view.caller.user.clone();
        // In the order of the keys.
        let counts = unread::load(view.db(), &user, keys).await?;
        let counts = counts.into_iter().map(serde_json::to_value);
        Ok(counts.collect::<std::result::Result<_, _>>()?)
    }

    async fn hydrate(view: &mut View, key: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let mut data = vec![None; events.len()];
        if let Some(last) = data.last_mut() {
            *last = Some(Self::snapshot(view, key).await?);
        }
        Ok(data)
    }
}
