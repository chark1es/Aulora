//! Lets the published 1.x SDKs for TypeScript and Python go on working.
//!
//! They call functions of Convex by name. This answers the ones that the SDKs
//! have methods for, in the shapes that they read, and turns each into the
//! command or query of 2.0. So the same rights, limits and receipts apply.
//! Every other name is refused with a message that says why. The bridge is for
//! the time of 2.x: a new program should use the ordinary addresses.
use super::{answer, events, store};
use crate::{Caller, Error, Result, State, command, http::Body, new_id, stored_id, view};
use aulora_api::{
    Call, Code, Command, Id, Query,
    access::{Access, Channels, Cursor, MemberView, Members, Page},
    bots::{Ask, Events, Happened},
    chat::{
        Anchor, Delete, Edit, History, Mentions, Message, MessagesById, React, SendMessage, Sent,
        Window,
    },
};
use axum::{
    extract::{Path, State as Shared},
    http::StatusCode,
    response::Response,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::HashMap;

/// A workspace's members in one answer, as 1.x gave them.
const MAX_MEMBERS: usize = 20_000;

/// What an SDK sends for every call.
#[derive(Deserialize)]
pub(super) struct Wanted {
    path: String,
    #[serde(default)]
    args: Value,
}

/// `POST /bots/v1/api/query`, `/mutation` or `/action`.
pub(super) async fn call(
    Shared(state): Shared<State>,
    Path(kind): Path<String>,
    caller: Result<Caller>,
    Body(wanted): Body<Wanted>,
) -> Response {
    let result = match caller {
        Ok(caller) => run(&state, &caller, &kind, wanted).await,
        Err(e) => Err(e),
    };
    let failure = match result {
        Ok(value) => {
            return answer(StatusCode::OK, json!({"status": "success", "value": value}));
        }
        Err(e) => e.into_failure(),
    };
    match failure.code {
        // The SDKs get another session and try once more.
        Code::SignInRequired => answer(
            StatusCode::UNAUTHORIZED,
            json!({"code": "unauthenticated", "message": "Unauthenticated"}),
        ),
        // They repeat a query after this, and never a mutation.
        Code::Unavailable => answer(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "unavailable", "message": failure.message}),
        ),
        _ => answer(
            StatusCode::OK,
            json!({
                "status": "error",
                "errorMessage": failure.message,
                "errorData": failure.message,
            }),
        ),
    }
}

async fn run(state: &State, caller: &Caller, kind: &str, wanted: Wanted) -> Result<Value> {
    {
        let mut db = state.pool().acquire().await?;
        if store::by_user(&mut db, &caller.user).await?.is_none() {
            return Err(Error::new(Code::Denied, "Only bots can use this address."));
        }
    }
    let bridge = Bridge { state, caller };
    let args = wanted.args;
    match (kind, wanted.path.as_str()) {
        ("query", "botEvents:poll") => bridge.poll(read(args)?).await,
        ("query", "channels:list") => bridge.channels(read(args)?).await,
        ("query", "messages:list") => bridge.messages(read(args)?).await,
        ("query", "members:list") => bridge.members().await,
        ("mutation", "messages:send") => bridge.send(read(args)?).await,
        ("mutation", "messages:edit") => bridge.edit(read(args)?).await,
        ("mutation", "messages:remove") => bridge.remove(read(args)?).await,
        ("mutation", "reactions:toggle") => bridge.toggle(read(args)?).await,
        (_, path) => Err(Error::invalid(format!(
            "Aulora 2.0 has no function {path}. bot.call reaches only what the SDK has methods \
             for. Use the Aulora 2.0 API for the rest."
        ))),
    }
}

/// An unknown argument is refused, as Convex did. Dropping it would do something
/// else than the program asked for.
fn read<T: DeserializeOwned>(args: Value) -> Result<T> {
    serde_json::from_value(args)
        .map_err(|_| Error::invalid("The arguments don't fit that function."))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Paging {
    num_items: f64,
    cursor: Option<String>,
}

impl Paging {
    fn limit(&self) -> u32 {
        // Also for what isn't a number: the cast ends at the limits.
        (self.num_items as u32).clamp(1, 100)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PollArgs {
    cursor: Option<f64>,
    #[serde(default)]
    limit: Option<f64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChannelArgs {
    #[serde(default)]
    pagination_opts: Option<Paging>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageArgs {
    channel_id: Id,
    pagination_opts: Paging,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendArgs {
    channel_id: Id,
    body: String,
    #[serde(default)]
    thread_root_id: Option<Id>,
    #[serde(default)]
    reply_to_id: Option<Id>,
    #[serde(default)]
    attachment_ids: Vec<Id>,
    #[serde(default)]
    mention_user_ids: Vec<Id>,
    #[serde(default)]
    mention_role_ids: Vec<Id>,
    #[serde(default)]
    mention_channel_ids: Vec<Id>,
    #[serde(default)]
    mention_category_ids: Vec<Id>,
    #[serde(default)]
    mention_everyone: bool,
    #[serde(default)]
    mention_here: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditArgs {
    message_id: Id,
    body: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoveArgs {
    message_id: Id,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ToggleArgs {
    message_id: Id,
    emoji: String,
}

struct Bridge<'a> {
    state: &'a State,
    caller: &'a Caller,
}

impl Bridge<'_> {
    async fn ask<Q: Query>(&self, question: Q) -> Result<Q::Output> {
        let args = serde_json::to_value(question)?;
        let output = view::query(self.state, self.caller, Q::NAME, args).await?;
        Ok(serde_json::from_value(output)?)
    }

    /// The SDKs never repeat a mutation, so each one is an operation of its own.
    async fn order<C: Command>(&self, command: C) -> Result<C::Output> {
        let now = self.state.now();
        let call = Call::new(new_id(now), now, &command)?;
        let output = command::execute(self.state, self.caller, &call).await?;
        Ok(serde_json::from_value(output)?)
    }

    async fn poll(&self, args: PollArgs) -> Result<Value> {
        let wanted = Ask {
            cursor: args.cursor.map(|cursor| cursor as i64),
            limit: args.limit.map(|limit| limit as u32),
        };
        let Events { events, cursor, .. } = events::poll(self.state, self.caller, wanted).await?;
        let me = self.caller.user.as_str();
        let events: Vec<Value> = events
            .into_iter()
            .map(|event| {
                let (kind, message, reaction) = match event.what {
                    Happened::Posted { message } => ("message.created", Some(message), None),
                    Happened::Edited { message } => ("message.updated", Some(message), None),
                    Happened::Deleted { message } => ("message.deleted", Some(message), None),
                    Happened::Reacted {
                        message,
                        user,
                        emoji,
                        added,
                    } => {
                        let reaction =
                            json!({"messageId": message, "userId": user, "emoji": emoji});
                        let kind = if added {
                            "reaction.added"
                        } else {
                            "reaction.removed"
                        };
                        (kind, None, Some(reaction))
                    }
                };
                json!({
                    "seq": event.seq,
                    "type": kind,
                    "channelId": event.channel,
                    "message": message.map(|message| old_message(message, me)),
                    "reaction": reaction,
                    "self": event.own,
                })
            })
            .collect();
        let mut db = self.state.pool().acquire().await?;
        let bot = store::by_user(&mut db, &self.caller.user).await?;
        let name = bot.map(|(_, name)| name).unwrap_or_default();
        Ok(json!({"events": events, "cursor": cursor, "me": {"userId": me, "name": name}}))
    }

    async fn channels(&self, args: ChannelArgs) -> Result<Value> {
        let cursor = args.pagination_opts.and_then(|paging| paging.cursor);
        let after = cursor.map(stored_id).transpose();
        let after = after.map_err(|_| Error::invalid("That cursor isn't one of ours."))?;
        let found: Access = match self.ask(Channels { after }).await {
            // A bot without a single right saw an empty list, and no error.
            Err(e) if e.code() == Code::Denied => {
                return Ok(json!({"page": [], "isDone": true, "continueCursor": ""}));
            }
            other => other?,
        };
        let last = found.channels.last().map(|channel| channel.id.clone());
        let page: Vec<Value> = found
            .channels
            .into_iter()
            .map(|channel| {
                json!({
                    "id": channel.id,
                    "kind": channel.kind,
                    "categoryId": channel.category,
                    "name": channel.name,
                    "topic": channel.topic,
                    "archived": channel.archived,
                    "isPrivate": channel.private,
                    // Only who manages channels reads these in 2.0.
                    "overrides": [],
                    "position": channel.position,
                    "hidden": false,
                    "muted": false,
                    "pinned": false,
                    "pinnedAt": null,
                })
            })
            .collect();
        Ok(json!({
            "page": page,
            "isDone": !found.more,
            "continueCursor": last,
        }))
    }

    async fn messages(&self, args: MessageArgs) -> Result<Value> {
        let from = match args.pagination_opts.cursor.as_deref() {
            None | Some("") => Anchor::Newest,
            Some(cursor) => Anchor::Before(
                cursor
                    .parse()
                    .map_err(|_| Error::invalid("That cursor isn't one of ours."))?,
            ),
        };
        let window: Window = self
            .ask(History {
                channel: args.channel_id,
                from,
                limit: Some(args.pagination_opts.limit()),
            })
            .await?;
        let first = window.messages.first().map(|message| message.seq);
        let me = self.caller.user.as_str();
        let page: Vec<Value> = window
            .messages
            .into_iter()
            .map(|message| old_message(message, me))
            .collect();
        Ok(json!({
            "page": page,
            "isDone": !window.older,
            "continueCursor": first.map(|seq| seq.to_string()).unwrap_or_default(),
        }))
    }

    async fn members(&self) -> Result<Value> {
        let mut found: Vec<MemberView> = Vec::new();
        let mut after: Option<Cursor> = None;
        loop {
            let page: Page<MemberView> = self.ask(Members { after }).await?;
            found.extend(page.items);
            after = page.next;
            if after.is_none() || found.len() >= MAX_MEMBERS {
                break;
            }
        }
        let ids: Vec<String> = found.iter().map(|member| member.user.to_string()).collect();
        // Never the address. A bot has no use for it, and 1.x didn't give it.
        let names: HashMap<String, String> = sqlx::query_as::<_, (String, String)>(
            "SELECT user_id, name FROM accounts WHERE user_id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(self.state.pool())
        .await?
        .into_iter()
        .collect();
        let members = found.iter().map(|member| {
            let account = names.get(member.user.as_str());
            json!({
                "id": member.user,
                "userId": member.user,
                "nickname": member.nickname,
                "accountName": account.or(member.nickname.as_ref().filter(|_| member.bot)),
                "roleIds": member.roles,
                "joinedAt": member.joined_at,
                "timeoutUntil": member.timeout_until,
                "avatarUrl": null,
                "isBot": member.bot,
            })
        });
        Ok(members.collect())
    }

    async fn send(&self, args: SendArgs) -> Result<Value> {
        let sent: Sent = self
            .order(SendMessage {
                channel: args.channel_id,
                body: args.body,
                thread: args.thread_root_id,
                reply_to: args.reply_to_id,
                attachments: args.attachment_ids,
                mentions: Mentions {
                    users: args.mention_user_ids,
                    roles: args.mention_role_ids,
                    channels: args.mention_channel_ids,
                    categories: args.mention_category_ids,
                    everyone: args.mention_everyone,
                    here: args.mention_here,
                },
            })
            .await?;
        Ok(json!(sent.id))
    }

    async fn edit(&self, args: EditArgs) -> Result<Value> {
        self.order(Edit {
            message: args.message_id,
            body: args.body,
        })
        .await?;
        Ok(Value::Null)
    }

    async fn remove(&self, args: RemoveArgs) -> Result<Value> {
        self.order(Delete {
            message: args.message_id,
        })
        .await?;
        Ok(Value::Null)
    }

    /// 2.0 says whether a reaction should be there. The SDKs look at the answer
    /// and call once more if it went the wrong way.
    async fn toggle(&self, args: ToggleArgs) -> Result<Value> {
        let messages: Vec<Message> = self
            .ask(MessagesById {
                messages: vec![args.message_id.clone()],
            })
            .await?;
        let there = messages.iter().any(|message| {
            let mut reactions = message.reactions.iter();
            reactions.any(|reaction| reaction.mine && reaction.emoji == args.emoji)
        });
        self.order(React {
            message: args.message_id,
            emoji: args.emoji,
            on: !there,
        })
        .await?;
        Ok(json!({"added": !there}))
    }
}

/// A message as 1.x showed it.
fn old_message(message: Message, me: &str) -> Value {
    let mut users: Vec<String> = message
        .mentions
        .users
        .into_iter()
        .map(String::from)
        .collect();
    // 1.x wrote everyone with a mentioned role into this list, and the SDKs look
    // here to see whether a bot is meant.
    if message.mentions_me && !users.iter().any(|user| user == me) {
        users.push(me.into());
    }
    let replies = message.replies.as_ref();
    json!({
        "id": message.id,
        "channelId": message.channel,
        "authorId": message.author,
        "body": message.body.unwrap_or_default(),
        "threadRootId": message.thread,
        "replyToId": message.reply_to.map(|quote| quote.id),
        "attachmentIds": message.attachments,
        "mentionEveryone": message.mentions.everyone,
        "mentionHere": message.mentions.here,
        "mentionUserIds": users,
        "mentionChannelIds": message.mentions.channels,
        "mentionCategoryIds": message.mentions.categories,
        "editedAt": message.edited_at,
        "deletedAt": message.deleted_at,
        "pinnedAt": message.pinned_at,
        "replyCount": replies.map_or(0, |replies| replies.count),
        "lastReplyAt": replies.map(|replies| replies.last_at),
        "createdAt": message.at,
    })
}
