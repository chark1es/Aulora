//! The engine's side of the server. The accounts belong to the app's main thread, so each
//! request goes there as an [`Order`], and its answer comes back from there.

use aulora_account::{Accounts, Do, Now};
use aulora_api::{Code, Command, Failure, Id, Query, calls as api, meetings, transcripts};
use aulora_media::control::{
    AudioTicket, CallControl, CallId, Generation, Grant, JoinTarget, Joined, MediaNews, Refusal,
    ServerEvent, ShareId, TranscriptId, VideoCodec,
};
use futures_util::future::{BoxFuture, join};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    oneshot,
};

use crate::convert;

/// What an answer is found by.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Question(u64),
    Change(Id),
}

/// A question is answered with text, and a change with a value.
pub enum Answer {
    Text(String),
    Value(Value),
}

pub type Begin = Box<dyn FnOnce(&mut Accounts, u64, Now) -> Option<(Key, Vec<Do>)> + Send>;
pub type Finish = Box<dyn FnOnce(Result<Answer, Failure>) + Send>;

pub enum Order {
    /// Dropping `finish` is an answer too: the server can't be reached.
    Request { begin: Begin, finish: Finish },
    /// The engine wants to hear of every call from now on, and of those there are.
    Listen(UnboundedSender<ServerEvent>),
}

pub struct Control {
    /// Must return at once, on any thread.
    pub give: Box<dyn Fn(Order) + Send + Sync>,
    /// This installation of the app.
    pub client: Id,
    /// The server's address.
    pub site: String,
}

/// IDs come from the server, so one that it couldn't have made is a mistake of ours.
fn id(text: &str) -> Option<Id> {
    Id::new(text)
}

impl Control {
    /// Sends the command now, whether anybody waits for what `read` makes of the answer or
    /// not.
    fn change<C: Command, T: Send + 'static>(
        &self,
        command: Option<C>,
        read: impl FnOnce(Result<C::Output, Code>) -> T + Send + 'static,
    ) -> BoxFuture<'static, T>
    where
        C::Output: 'static,
    {
        let begin = command.map(|command| -> Begin {
            Box::new(move |accounts, number, now| {
                let (op, out) = accounts.change(number, &command, now)?;
                Some((Key::Change(op), out))
            })
        });
        self.request(begin, read)
    }

    fn ask<Q: Query, T: Send + 'static>(
        &self,
        question: Option<Q>,
        read: impl FnOnce(Result<Q::Output, Code>) -> T + Send + 'static,
    ) -> BoxFuture<'static, T>
    where
        Q::Output: 'static,
    {
        let begin = question.map(|question| -> Begin {
            Box::new(move |accounts, number, _| {
                let (ticket, out) = accounts.ask(number, &question)?;
                Some((Key::Question(ticket), out))
            })
        });
        self.request(begin, read)
    }

    fn request<O, T>(
        &self,
        begin: Option<Begin>,
        read: impl FnOnce(Result<O, Code>) -> T + Send + 'static,
    ) -> BoxFuture<'static, T>
    where
        O: DeserializeOwned + Send + 'static,
        T: Send + 'static,
    {
        let (reply, answer) = oneshot::channel::<Result<O, Code>>();
        match begin {
            Some(begin) => {
                let finish = Box::new(move |answer: Result<Answer, Failure>| {
                    let read = match answer {
                        Ok(Answer::Text(text)) => serde_json::from_str(&text),
                        Ok(Answer::Value(value)) => serde_json::from_value(value),
                        Err(failure) => {
                            let _ = reply.send(Err(failure.code));
                            return;
                        }
                    };
                    // A server so new that this app can't read it.
                    let _ = reply.send(read.map_err(|_| Code::Invalid));
                });
                (self.give)(Order::Request { begin, finish });
            }
            None => {
                let _ = reply.send(Err(Code::Invalid));
            }
        }
        Box::pin(async move { read(answer.await.unwrap_or(Err(Code::Unavailable))) })
    }
}

fn done(answer: Result<(), Code>) -> Result<(), Refusal> {
    answer.map_err(convert::refusal)
}

impl CallControl for Control {
    fn join(
        &self,
        target: JoinTarget,
        takeover: bool,
        decodes: Vec<VideoCodec>,
    ) -> BoxFuture<'static, Result<Joined, Refusal>> {
        let client = self.client.clone();
        let decodes = convert::decodes(decodes);
        match target {
            JoinTarget::Channel {
                channel,
                kind,
                ring,
            } => {
                let command = id(&channel.0).map(|channel| api::StartCall {
                    channel,
                    kind: convert::kind(kind),
                    ring: ring.map(|people| people.iter().filter_map(|user| id(&user.0)).collect()),
                    client,
                    takeover,
                    decodes,
                });
                self.change(command, |answer| match answer {
                    // The channel is gone, not a call.
                    Err(Code::NotFound) => Err(Refusal::Forbidden),
                    answer => convert::joined(answer),
                })
            }
            JoinTarget::Call(call) => {
                let command = id(&call.0).map(|call| api::JoinCall {
                    call,
                    client,
                    takeover,
                    decodes,
                });
                self.change(command, convert::joined)
            }
            JoinTarget::Meeting {
                meeting,
                call,
                claim,
            } => {
                let command = id(&meeting.0).map(|meeting| meetings::JoinMeeting {
                    meeting,
                    client,
                    takeover,
                    decodes,
                    claim: claim.and_then(|claim| {
                        Some(meetings::Claim {
                            call: id(&claim.call.0)?,
                            seen: claim.seen,
                        })
                    }),
                });
                self.change(command, move |answer| convert::met(answer, meeting, call))
            }
        }
    }

    fn grant(&self, call: CallId, seat: Generation) -> BoxFuture<'static, Result<Grant, Refusal>> {
        let generation = convert::signed(seat);
        let question = id(&call.0).map(|call| api::GetGrant { call, generation });
        let grant = self.ask(question, |answer| answer);
        let relay = self.ask(Some(api::GetRelay {}), |answer| answer);
        Box::pin(async move {
            let (grant, relay) = join(grant, relay).await;
            convert::grant(grant, relay)
        })
    }

    fn leave(&self, call: CallId, seat: Generation) -> BoxFuture<'static, ()> {
        let generation = convert::signed(seat);
        let command = id(&call.0).map(|call| api::LeaveCall { call, generation });
        self.change(command, |_| ())
    }

    fn end(&self, call: CallId) -> BoxFuture<'static, Result<(), Refusal>> {
        self.change(id(&call.0).map(|call| api::EndCall { call }), done)
    }

    fn decline(&self, call: CallId) -> BoxFuture<'static, Result<(), Refusal>> {
        self.change(id(&call.0).map(|call| api::DeclineCall { call }), done)
    }

    fn stay(&self, call: CallId, seat: Generation) -> BoxFuture<'static, Result<(), Refusal>> {
        let generation = convert::signed(seat);
        let command = id(&call.0).map(|call| api::StayInCall { call, generation });
        self.change(command, convert::seat)
    }

    fn connected(&self, call: CallId, seat: Generation) -> BoxFuture<'static, Result<(), Refusal>> {
        let generation = convert::signed(seat);
        let command = id(&call.0).map(|call| api::ReportConnected { call, generation });
        self.change(command, convert::seat)
    }

    fn media(
        &self,
        call: CallId,
        seat: Generation,
        news: MediaNews,
    ) -> BoxFuture<'static, Result<(), Refusal>> {
        let command = id(&call.0).map(|call| api::SetMedia {
            call,
            generation: convert::signed(seat),
            muted: Some(news.muted),
            deafened: Some(news.deafened),
            camera: Some(news.camera),
        });
        self.change(command, convert::seat)
    }

    fn share(
        &self,
        call: CallId,
        seat: Generation,
        share: ShareId,
        on: bool,
    ) -> BoxFuture<'static, Result<bool, Refusal>> {
        let generation = convert::signed(seat);
        let command = id(&call.0)
            .zip(id(&share.0))
            .map(|(call, share)| api::ShareScreen {
                call,
                generation,
                share,
                on,
            });
        self.change(command, convert::share)
    }

    fn audio_ticket(
        &self,
        transcript: TranscriptId,
    ) -> BoxFuture<'static, Result<AudioTicket, Refusal>> {
        let site = self.site.clone();
        let question = id(&transcript.0);
        let question = question.map(|transcript| transcripts::GetAudioTicket { transcript });
        self.ask(question, move |answer| convert::ticket(answer, &site))
    }

    fn opt_out(
        &self,
        transcript: TranscriptId,
        out: bool,
    ) -> BoxFuture<'static, Result<(), Refusal>> {
        let command = id(&transcript.0);
        let command = command.map(|transcript| transcripts::OptOut { transcript, out });
        self.change(command, done)
    }

    fn events(&self) -> UnboundedReceiver<ServerEvent> {
        let (tell, events) = unbounded_channel();
        (self.give)(Order::Listen(tell));
        events
    }
}
