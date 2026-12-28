use crate::{Bot, Error, Identity, Message, Result};
use aulora_api::{
    Id,
    bots::{Ask, BotEvent, Happened, path},
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;

/// The contract of events that this version reads.
const VERSION: u32 = 1;
const PAGE: u32 = 100;
const EVERY: Duration = Duration::from_secs(1);

/// What a bot hears about, in channels that it may read.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Event {
    /// Once, before everything else.
    Ready(Identity),
    Message(Message),
    MessageUpdate(Message),
    /// It has no text any more.
    MessageDelete(Message),
    ReactionAdd(Reaction),
    ReactionRemove(Reaction),
    /// The bot was away for more than an hour, and events before the next one
    /// are gone. Read the history of the channels if that matters.
    Missed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub channel: Id,
    pub message: Id,
    pub user: Id,
    pub emoji: String,
}

/// The answer without its events, which are read one by one: a newer server can
/// have kinds that this version doesn't know.
#[derive(Deserialize)]
struct Answer {
    version: u32,
    events: Vec<Value>,
    cursor: i64,
    missed: bool,
}

/// Asks for events as long as someone calls [`next`](Self::next).
#[derive(Debug)]
pub struct Events {
    bot: Bot,
    every: Duration,
    own: bool,
    ready: bool,
    /// After everything that has arrived, and after everything handed out. Only the
    /// second is for the next run, which would miss what still waits here.
    arrived: Option<i64>,
    handed_out: Option<i64>,
    /// With the place of each. `None` for what the server doesn't count.
    waiting: VecDeque<(Option<i64>, Event)>,
    /// When to ask again.
    at: Instant,
}

impl Bot {
    /// Everything that happens from now on.
    pub fn listen(&self) -> Events {
        self.listen_from(None)
    }

    /// Goes on after a [`cursor`](Events::cursor) from an earlier run, up to an
    /// hour back.
    pub fn listen_from(&self, cursor: Option<i64>) -> Events {
        Events {
            bot: self.clone(),
            every: EVERY,
            own: false,
            ready: false,
            arrived: cursor,
            handed_out: cursor,
            waiting: VecDeque::new(),
            at: Instant::now(),
        }
    }
}

impl Events {
    /// How often to ask. A second, unless something else is set here.
    pub fn every(mut self, pause: Duration) -> Self {
        self.every = pause;
        self
    }

    /// Also hear about what the bot does itself. Take care that it doesn't answer
    /// its own messages.
    pub fn with_own(mut self) -> Self {
        self.own = true;
        self
    }

    /// Where the next run can go on without hearing anything twice.
    pub fn cursor(&self) -> Option<i64> {
        self.handed_out
    }

    /// Waits for the next event. An error isn't the end: the next call goes on
    /// after a longer pause, and nothing is lost. If it
    /// [`is_final`](Error::is_final), stop. The future can be dropped at any
    /// time, for example in `select!`.
    pub async fn next(&mut self) -> Result<Event> {
        loop {
            if let Some((place, event)) = self.waiting.pop_front() {
                if place.is_some() {
                    self.handed_out = place;
                }
                if self.waiting.is_empty() {
                    self.handed_out = self.arrived;
                }
                return Ok(event);
            }
            tokio::time::sleep_until(self.at).await;
            if let Err(e) = self.poll().await {
                self.at = Instant::now() + self.every * 5;
                return Err(e);
            }
        }
    }

    async fn poll(&mut self) -> Result<()> {
        let question = serde_json::to_vec(&Ask {
            cursor: self.arrived,
            limit: Some(PAGE),
        })?;
        let answer = self
            .bot
            .post(path::EVENTS, &|_| Ok(question.clone()))
            .await?;
        let answer: Answer = serde_json::from_value(answer)?;
        if answer.version != VERSION {
            return Err(Error::Unexpected(
                "its events need a newer version of aulora-bot".into(),
            ));
        }
        if !self.ready {
            let me = self.bot.me().await?;
            self.waiting.push_back((None, Event::Ready(me)));
            self.ready = true;
        }
        if answer.missed {
            self.waiting.push_back((None, Event::Missed));
        }
        let full = answer.events.len() >= PAGE as usize;
        for event in answer.events {
            // Of a kind that this version doesn't know.
            let Ok(event) = serde_json::from_value::<BotEvent>(event) else {
                continue;
            };
            if event.own && !self.own {
                continue;
            }
            let place = Some(event.seq);
            let event = self.read(event);
            self.waiting.push_back((place, event));
        }
        self.arrived = Some(answer.cursor);
        if self.waiting.is_empty() {
            self.handed_out = self.arrived;
        }
        self.at = Instant::now() + if full { Duration::ZERO } else { self.every };
        Ok(())
    }

    fn read(&self, event: BotEvent) -> Event {
        match event.what {
            Happened::Posted { message } => Event::Message(self.bot.wrap(message)),
            Happened::Edited { message } => Event::MessageUpdate(self.bot.wrap(message)),
            Happened::Deleted { message } => Event::MessageDelete(self.bot.wrap(message)),
            Happened::Reacted {
                message,
                user,
                emoji,
                added,
            } => {
                let reaction = Reaction {
                    channel: event.channel,
                    message,
                    user,
                    emoji,
                };
                if added {
                    Event::ReactionAdd(reaction)
                } else {
                    Event::ReactionRemove(reaction)
                }
            }
        }
    }
}
