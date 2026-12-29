use crate::{Error, Message, Result};
use aulora_api::{
    COMMAND, Call, Code, Command, Failure, Id, QUERY, Query,
    access::{Access as Seen, Channel, Channels, Cursor, MemberView, Members, Page},
    bots::{ACCESS_MS, Access, path},
    chat::{self, Anchor, Delete, Edit, GetThread, History, Mentions, React, SendMessage, Sent},
};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::Value;
use std::{
    fmt,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex, time::Instant};

const TIMEOUT: Duration = Duration::from_secs(30);
/// A session is renewed when this much of its hour has passed.
const SESSION: Duration = Duration::from_secs(55 * 60);

/// Who the bot is.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub bot: Id,
    /// The author of its messages.
    pub user: Id,
    pub name: String,
}

#[derive(Clone)]
struct Session {
    bearer: String,
    me: Identity,
    until: Instant,
    /// How far the server's clock is ahead of this one.
    ahead: i64,
}

struct Inner {
    http: reqwest::Client,
    /// Without a slash at the end.
    url: String,
    token: String,
    session: Mutex<Option<Session>>,
}

/// A bot on one workspace. Copies are cheap and share the session.
///
/// It signs in by itself with the first request. A request that the server
/// couldn't answer is sent again a few times. That never does something twice,
/// because each command has an ID that the server remembers.
#[derive(Clone)]
pub struct Bot(Arc<Inner>);

impl fmt::Debug for Bot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bot({})", self.0.url)
    }
}

/// The names that a refused token comes with.
#[derive(Deserialize)]
struct Named {
    error: String,
}

fn local_time() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

/// What an answer without a success means. Not every one comes from Aulora: a
/// proxy in front of it has pages of its own.
fn failure(status: StatusCode, body: &[u8]) -> Error {
    if let Ok(failure) = serde_json::from_slice::<Failure>(body) {
        return Error::Refused(failure);
    }
    match status {
        StatusCode::TOO_MANY_REQUESTS => {
            Error::refused(Code::RateLimited, "the server asks to wait")
        }
        StatusCode::PAYLOAD_TOO_LARGE => Error::refused(Code::Invalid, "that is too large"),
        status if status.is_server_error() => {
            Error::refused(Code::Unavailable, "the server isn't available")
        }
        status => Error::Unexpected(format!("status {status}")),
    }
}

impl Bot {
    /// From `AULORA_TOKEN` and `AULORA_SITE_URL`, which have the same names as
    /// for the other SDKs.
    pub fn from_env() -> Result<Self> {
        let read = |name: &str| {
            std::env::var(name).map_err(|_| Error::Config(format!("{name} isn't set")))
        };
        Self::new(&read("AULORA_SITE_URL")?, &read("AULORA_TOKEN")?)
    }

    /// The address of the workspace, such as `https://team.example`, and the API
    /// token that Aulora showed once.
    pub fn new(url: &str, token: &str) -> Result<Self> {
        let parsed = reqwest::Url::parse(url.trim())
            .map_err(|_| Error::Config("the address of the workspace isn't a URL".into()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(Error::Config("the address has to use https or http".into()));
        }
        let token = token.trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::Config("that isn't an API token".into()));
        }
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            // Another address must not get the token.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Error::Config(e.to_string()))?;
        Ok(Self(Arc::new(Inner {
            http,
            url: parsed.as_str().trim_end_matches('/').to_owned(),
            token: token.to_owned(),
            session: Mutex::new(None),
        })))
    }

    /// Changes the token for a session.
    async fn exchange(&self) -> Result<Session> {
        let Inner {
            http, url, token, ..
        } = &*self.0;
        let reply = http
            .post(format!("{url}{}", path::TOKEN))
            .header("authorization", format!("Bot {token}"))
            .send()
            .await?;
        let status = reply.status();
        let body = reply.bytes().await?;
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            let named = serde_json::from_slice::<Named>(&body);
            return Err(named.map_or_else(|_| failure(status, &body), |n| Error::Token(n.error)));
        }
        if !status.is_success() {
            return Err(failure(status, &body));
        }
        let access: Access = serde_json::from_slice(&body)?;
        Ok(Session {
            bearer: format!("Bearer {}", access.token),
            me: Identity {
                bot: access.bot_id,
                user: access.user_id,
                name: access.name,
            },
            until: Instant::now() + SESSION,
            ahead: access.expires_at - ACCESS_MS - local_time(),
        })
    }

    /// The current session, or a new one. Whoever asks meanwhile waits for it.
    async fn session(&self) -> Result<Session> {
        let mut held = self.0.session.lock().await;
        if let Some(session) = &*held
            && session.until > Instant::now()
        {
            return Ok(session.clone());
        }
        let session = self.exchange().await?;
        *held = Some(session.clone());
        Ok(session)
    }

    /// One request. A session that the server doesn't take is forgotten, unless
    /// someone else has renewed it already.
    async fn once(
        &self,
        path: &str,
        body: &(dyn Fn(i64) -> Result<Vec<u8>> + Sync),
    ) -> Result<Value> {
        let session = self.session().await?;
        let reply = self
            .0
            .http
            .post(format!("{}{path}", self.0.url))
            .header("authorization", &session.bearer)
            .header("content-type", "application/json")
            .body(body(local_time() + session.ahead)?)
            .send()
            .await?;
        let status = reply.status();
        let answer = reply.bytes().await?;
        if status.is_success() {
            return Ok(serde_json::from_slice(&answer)?);
        }
        if status == StatusCode::UNAUTHORIZED {
            let mut held = self.0.session.lock().await;
            if held.as_ref().is_some_and(|s| s.bearer == session.bearer) {
                *held = None;
            }
            return Err(Error::refused(
                Code::SignInRequired,
                "the session has ended",
            ));
        }
        Err(failure(status, &answer))
    }

    /// The same until it works, or until trying again can't help. `body` gets
    /// the server's time.
    pub(crate) async fn post(
        &self,
        path: &str,
        body: &(dyn Fn(i64) -> Result<Vec<u8>> + Sync),
    ) -> Result<Value> {
        let (mut tries, mut renewed) = (0, false);
        loop {
            match self.once(path, body).await {
                Err(e) if e.code() == Some(Code::SignInRequired) && !renewed => renewed = true,
                Err(e) => e.wait(&mut tries).await?,
                answer => return answer,
            }
        }
    }

    /// Who the bot is.
    pub async fn me(&self) -> Result<Identity> {
        let mut tries = 0;
        loop {
            match self.session().await {
                Ok(session) => return Ok(session.me),
                Err(e) => e.wait(&mut tries).await?,
            }
        }
    }

    /// Any query of the server, under the bot's rights. See [`api`](crate::api).
    pub async fn ask<Q: Query>(&self, question: Q) -> Result<Q::Output> {
        let body = serde_json::to_vec(&question)?;
        let path = format!("{QUERY}/{}", Q::NAME);
        let answer = self.post(&path, &|_| Ok(body.clone())).await?;
        Ok(serde_json::from_value(answer)?)
    }

    /// Any command of the server, under the bot's rights. It happens at most
    /// once, however often it had to be sent.
    pub async fn order<C: Command>(&self, command: C) -> Result<C::Output> {
        let op = Id::new(format!("{:032x}", rand::random::<u128>()))
            .ok_or_else(|| Error::Unexpected("an ID of this program is malformed".into()))?;
        let call = Call::new(op, 0, &command)?;
        let body = |now: i64| -> Result<Vec<u8>> {
            let call = Call {
                epoch: now,
                ..call.clone()
            };
            Ok(serde_json::to_vec(&call)?)
        };
        let answer = self.post(COMMAND, &body).await?;
        Ok(serde_json::from_value(answer)?)
    }

    pub(crate) fn wrap(&self, data: chat::Message) -> Message {
        Message::new(self.clone(), data)
    }

    /// Every channel that the bot sees.
    pub async fn channels(&self) -> Result<Vec<Channel>> {
        let mut channels: Vec<Channel> = Vec::new();
        loop {
            let after = channels.last().map(|channel| channel.id.clone());
            let page: Seen = self.ask(Channels { after }).await?;
            let more = page.more && !page.channels.is_empty();
            channels.extend(page.channels);
            if !more {
                return Ok(channels);
            }
        }
    }

    /// The newest messages of a channel without its threads, oldest first. At
    /// most a hundred. [`History`] reads further back.
    pub async fn messages(&self, channel: &Id, limit: u32) -> Result<Vec<Message>> {
        let question = History {
            channel: channel.clone(),
            from: Anchor::Newest,
            limit: Some(limit),
        };
        let window = self.ask(question).await?;
        Ok(window.messages.into_iter().map(|m| self.wrap(m)).collect())
    }

    /// The newest replies in a thread, oldest first.
    pub async fn thread(&self, first: &Id, limit: u32) -> Result<Vec<Message>> {
        let question = GetThread {
            thread: first.clone(),
            from: Anchor::Newest,
            limit: Some(limit),
        };
        let replies = self.ask(question).await?.replies.messages;
        Ok(replies.into_iter().map(|m| self.wrap(m)).collect())
    }

    /// Everyone in the workspace, bots included.
    pub async fn members(&self) -> Result<Vec<MemberView>> {
        let mut members = Vec::new();
        let mut after: Option<Cursor> = None;
        loop {
            let page: Page<MemberView> = self.ask(Members { after }).await?;
            members.extend(page.items);
            after = page.next;
            if after.is_none() {
                return Ok(members);
            }
        }
    }

    /// Sends a text to a channel.
    pub async fn send(&self, channel: &Id, body: impl Into<String>) -> Result<Message> {
        self.send_message(SendMessage {
            channel: channel.clone(),
            body: body.into(),
            thread: None,
            reply_to: None,
            attachments: Vec::new(),
            mentions: Mentions::default(),
        })
        .await
    }

    /// The same with everything that a message can have. A name in the text
    /// alone tells nobody: `mentions` says whom it means.
    ///
    /// The server answers with the ID alone. So what comes back has no `reply_to`, even if it
    /// quotes something. [`Message::reply`] has it, and so has what [`Bot::messages`] returns.
    pub async fn send_message(&self, message: SendMessage) -> Result<Message> {
        let author = self.me().await?.user;
        let Sent { id, seq, at } = self.order(message.clone()).await?;
        Ok(self.wrap(chat::Message {
            id,
            channel: message.channel,
            seq,
            author,
            at,
            body: Some(message.body),
            thread: message.thread,
            reply_to: None,
            attachments: message.attachments,
            mentions: message.mentions,
            mentions_me: false,
            reactions: Vec::new(),
            replies: None,
            edited_at: None,
            deleted_at: None,
            pinned_at: None,
            system: None,
        }))
    }

    /// Changes a message of the bot. Those of others need `ManageMessages`.
    pub async fn edit(&self, message: &Id, body: impl Into<String>) -> Result<()> {
        self.order(Edit {
            message: message.clone(),
            body: body.into(),
        })
        .await
    }

    /// Deletes a message for good, with the same rights.
    pub async fn delete(&self, message: &Id) -> Result<()> {
        self.order(Delete {
            message: message.clone(),
        })
        .await
    }

    /// Adds the bot's reaction. Doing it again changes nothing.
    pub async fn react(&self, message: &Id, emoji: &str) -> Result<()> {
        self.reaction(message, emoji, true).await
    }

    /// Takes the bot's reaction back.
    pub async fn unreact(&self, message: &Id, emoji: &str) -> Result<()> {
        self.reaction(message, emoji, false).await
    }

    async fn reaction(&self, message: &Id, emoji: &str, on: bool) -> Result<()> {
        self.order(React {
            message: message.clone(),
            emoji: emoji.into(),
            on,
        })
        .await
    }
}
