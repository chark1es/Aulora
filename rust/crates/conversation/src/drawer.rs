//! Everything that works on an account's store, for an app that keeps the store in a thread
//! of its own. [`Talks`](crate::Talks) hands out jobs, and takes back what came of them.

use std::{collections::BTreeSet, time::Duration};

use aulora_api::{
    Failure, Id,
    chat::{ArchivePage, SendMessage, Window},
};
use aulora_client_chat::{
    Unsent,
    outbox::{Answer, Next as Leaving, Posted, Posting},
};
use aulora_client_emoji::recent::SETTING;
use aulora_storage::{Hit, Store};
use serde_json::Value;

use crate::{
    Archives, Edge, Found, Keep, Kept, Next, Post, Shelf, Slot, Unfinished,
    files::{Fresh, Waiting},
};

/// Work for [`Drawer::run`]. Do it in the order in which it was handed out.
#[derive(Debug, PartialEq)]
pub struct Job(pub(crate) Work);

/// What came of a [`Job`], for [`Talks::back`](crate::Talks::back).
#[derive(Debug, PartialEq)]
pub struct Back(pub(crate) Came);

/// What the connection said about a message that was on its way.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Said {
    Done(Value),
    Failed(Failure),
    Absent,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Work {
    Open(Id),
    Draft(Id, Slot),
    Unfinished(Id),
    Older {
        channel: Id,
        ask: u64,
        before: Edge,
    },
    Keep(Id, Keep),
    /// Only reads what waits to be sent.
    Refresh,
    /// The server takes this account, so what is stored can be read again.
    Authorize,
    /// Nobody may see this stream any more.
    Purge(String),
    /// Nor any other than this one.
    Leave(String),
    Send {
        id: Id,
        message: Box<SendMessage>,
        copy: Option<Id>,
        slot: Option<Slot>,
    },
    Retry {
        failed: Id,
        id: Id,
    },
    Discard(Id),
    /// Any other command, for the outbox.
    Post(Box<Posting>),
    /// The emojis that someone used last, and their skin tone.
    Recent,
    KeepRecent(String),
    /// Reads the files and messages that wait, from the person's own stream.
    Files(String),
    KeepFiles {
        own: String,
        waiting: Box<Waiting>,
        /// These are new in it.
        messages: Vec<Fresh>,
        rests: bool,
    },
    Due {
        epoch: i64,
        now: u64,
    },
    Left {
        leaving: Vec<Leaving>,
        count: usize,
    },
    Offline,
    Answered {
        op: Id,
        said: Said,
        now: u64,
    },
    Cursor(Id),
    Next(Vec<Id>),
    Fill(Option<ArchivePage>),
    Look {
        ask: u64,
        words: String,
        channels: Vec<Id>,
        after: Option<Hit>,
    },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Came {
    Opened(Id, Option<Kept>),
    Draft(Id, Slot, String),
    Unfinished(Id, Unfinished),
    Older {
        channel: Id,
        ask: u64,
        found: Option<Window>,
    },
    Saved {
        channel: Id,
        id: Id,
        result: Result<(), &'static str>,
    },
    Retried(Result<(), &'static str>),
    /// As it is stored, if there is any.
    Recent(Option<String>),
    Files(Box<Waiting>),
    KeptFiles {
        messages: Vec<Fresh>,
        kept: bool,
        rests: bool,
    },
    /// What waits in the outbox: messages, and everything else.
    Unsent(Vec<Unsent>, Vec<Posted>),
    Posted {
        id: Id,
        result: Result<(), &'static str>,
    },
    Leave {
        /// Of the connection that was asked for.
        epoch: i64,
        now: Vec<Leaving>,
        again: Option<Duration>,
    },
    /// Something may be due now.
    Answered,
    Cursor(Id, Option<i64>),
    Next(Next, (usize, usize)),
    Looked(u64, Result<Found, &'static str>),
}

fn waiting(post: &Post) -> Came {
    Came::Unsent(post.unsent().to_vec(), post.posted().to_vec())
}

/// Lives beside the store of one account.
#[derive(Default)]
pub struct Drawer {
    shelf: Shelf,
    post: Post,
    archives: Archives,
}

impl Drawer {
    /// Can wait for the disk, so never call it where something is drawn.
    pub fn run(&mut self, store: &mut Store, job: Job) -> Vec<Back> {
        let (shelf, post) = (&mut self.shelf, &mut self.post);
        let out = match job.0 {
            Work::Open(channel) => {
                let kept = shelf.open(store, &channel);
                vec![Came::Opened(channel, kept)]
            }
            Work::Draft(channel, slot) => {
                let text = shelf.draft(store, &channel, &slot);
                vec![Came::Draft(channel, slot, text)]
            }
            Work::Unfinished(channel) => {
                let found = shelf.unfinished(store, &channel);
                vec![Came::Unfinished(channel, found)]
            }
            Work::Older {
                channel,
                ask,
                before,
            } => {
                let found = shelf.older(store, &channel, &before);
                vec![Came::Older {
                    channel,
                    ask,
                    found,
                }]
            }
            Work::Keep(channel, keep) => {
                // Without it, the next start asks the server for more.
                let _ = shelf.keep(store, &channel, &keep);
                if keep == Keep::Purge && post.refresh(store) {
                    vec![waiting(post)]
                } else {
                    vec![]
                }
            }
            Work::Refresh => {
                post.refresh(store);
                vec![waiting(post)]
            }
            Work::Authorize => {
                // Without the disk it works all the same, and the next connection asks again.
                let _ = store.authorize();
                // Whatever couldn't be forgotten earlier stays hidden, and goes now.
                let _ = store.purge(&[]);
                post.refresh(store);
                vec![waiting(post)]
            }
            Work::Purge(stream) => {
                // It is hidden in any case. The rest is tried again with the next connection.
                let _ = store.purge(&[stream.as_str()]);
                post.refresh(store);
                vec![waiting(post)]
            }
            Work::Leave(own) => {
                let _ = store.retain("", &BTreeSet::from([own.as_str()]));
                post.refresh(store);
                vec![waiting(post)]
            }
            Work::Send {
                id,
                message,
                copy,
                slot,
            } => {
                let slot = slot.as_ref();
                let result = post.send(store, shelf, &id, &message, copy.as_ref(), slot);
                let channel = message.channel;
                vec![
                    Came::Saved {
                        channel,
                        id,
                        result,
                    },
                    waiting(post),
                ]
            }
            Work::Retry { failed, id } => {
                let result = post.retry(store, &failed, &id);
                vec![Came::Retried(result), waiting(post)]
            }
            Work::Discard(id) => {
                post.discard(store, &id);
                vec![waiting(post)]
            }
            Work::Post(posting) => {
                let result = post.post(store, &posting);
                let id = posting.id;
                vec![Came::Posted { id, result }, waiting(post)]
            }
            Work::Recent => vec![Came::Recent(store.setting(SETTING).ok().flatten())],
            Work::KeepRecent(text) => {
                // Without the disk they are only forgotten with the next start.
                let _ = store.save_setting(SETTING, &text);
                vec![]
            }
            Work::Files(own) => {
                let waiting = shelf.files(store, &own);
                vec![Came::Files(Box::new(waiting))]
            }
            Work::KeepFiles {
                own,
                waiting,
                messages,
                rests,
            } => {
                let kept = shelf.keep_files(store, &own, &waiting).is_ok();
                vec![Came::KeptFiles {
                    messages,
                    kept,
                    rests,
                }]
            }
            Work::Due { epoch, now } => {
                let leave = post.due(store, epoch, now);
                let changed = leave.changed.then(|| waiting(post));
                let leaves = Came::Leave {
                    epoch,
                    now: leave.now,
                    again: leave.again,
                };
                changed.into_iter().chain([leaves]).collect()
            }
            Work::Left { leaving, count } => {
                post.left(store, &leaving, count);
                vec![]
            }
            Work::Offline => {
                post.offline();
                vec![]
            }
            Work::Answered { op, said, now } => {
                let answer = match &said {
                    Said::Done(output) => Answer::Done(output),
                    Said::Failed(failure) => Answer::Failed(failure),
                    Said::Absent => Answer::Absent,
                };
                if post.answered(store, &op, answer, now) {
                    vec![waiting(post), Came::Answered]
                } else {
                    vec![Came::Answered]
                }
            }
            Work::Cursor(channel) => {
                let cursor = shelf.cursor(store, &channel);
                vec![Came::Cursor(channel, cursor)]
            }
            Work::Next(channels) => {
                let next = self.archives.next(store, shelf, &channels);
                let progress = self.archives.progress(store, &channels);
                vec![Came::Next(next, progress)]
            }
            Work::Fill(page) => {
                self.archives.save(store, page.as_ref());
                vec![]
            }
            Work::Look {
                ask,
                words,
                channels,
                after,
            } => {
                let found = self.archives.look(store, &words, &channels, after.as_ref());
                vec![Came::Looked(ask, found)]
            }
        };
        out.into_iter().map(Back).collect()
    }
}
