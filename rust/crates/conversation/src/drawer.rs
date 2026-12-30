//! Everything that works on an account's store, for an app that keeps the store in a thread
//! of its own. [`Talks`](crate::Talks) hands out jobs, and takes back what came of them.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use aulora_api::{
    Failure, Id,
    chat::{ArchivePage, SendMessage, Window},
};
use aulora_client_chat::{
    Unsent,
    outbox::{Answer, Next as Leaving, Posted, Posting},
};
use aulora_client_emoji::recent::SETTING;
use aulora_storage::{Error, Hit, Store};
use serde_json::Value;

use crate::{
    Archives, Edge, Found, Keep, Kept, Next, Post, Rescued, Shelf, Slot, Unfinished,
    files::{Fresh, Waiting},
    shelf::{stream, written},
};

/// Work for [`Drawer::run`]. Do it in the order in which it was handed out.
#[derive(Debug, PartialEq)]
pub struct Job(pub(crate) Work);

/// Channels that nobody may see any more.
pub(crate) type Lost = BTreeMap<Id, Loss>;

/// What is known of the words in one of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Loss {
    /// Words that aren't in the store.
    pub words: Vec<Rescued>,
    /// The person has the words of these places already, and of all that waits to be sent, if the
    /// conversation was open.
    pub known: BTreeSet<Slot>,
    pub is_open: bool,
    /// How often the store couldn't say what is there.
    pub tries: u32,
}

impl Loss {
    pub fn of(words: Vec<Rescued>) -> Self {
        Self {
            words,
            ..Self::default()
        }
    }

    /// The conversation is open, or was until now.
    pub fn open(known: BTreeSet<Slot>) -> Self {
        Self {
            known,
            is_open: true,
            ..Self::default()
        }
    }

    /// With what was known of the same channel before.
    pub fn join(&mut self, old: Option<Self>) {
        let Some(old) = old else { return };
        self.words.extend(old.words);
        self.known.extend(old.known);
        self.is_open |= old.is_open;
        self.tries = self.tries.max(old.tries);
    }
}

/// How often that may be. After this it goes without another look.
const TRIES: u32 = 3;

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
    /// Nobody may see this stream any more. Nothing in it is the person's own.
    Purge(String),
    /// Nor these channels. First their words are read, for the person to copy.
    Lose(Lost),
    /// Nor any channel but these.
    Retain(BTreeSet<Id>),
    /// Nor any stream but the person's own.
    Leave {
        own: String,
        lost: Lost,
    },
    Send {
        id: Id,
        message: Box<SendMessage>,
        copy: Option<Id>,
        slot: Option<Slot>,
    },
    /// This message waits for its files, and came from the draft in this slot.
    Submitted {
        message: Id,
        channel: Id,
        slot: Slot,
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
    /// The same for all of these, to see where something is new.
    Cursors(Vec<Id>),
    Next(Vec<Id>),
    Fill(Option<ArchivePage>),
    Look {
        ask: u64,
        words: String,
        channels: Vec<Id>,
        after: Option<Hit>,
    },
}

impl Work {
    /// Whether this reads something of a channel.
    pub(crate) fn is_about(&self, channel: &Id) -> bool {
        matches!(self, Self::Draft(of, _) | Self::Unfinished(of) if of == channel)
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Came {
    Opened(Id, Option<Kept>),
    Draft(Id, Slot, String),
    Unfinished(Id, Unfinished),
    /// The store can't be read now, so nobody knows what is in there. Do this again once it
    /// can.
    Unread(Work),
    /// This couldn't be written, for this reason. Nobody else has it.
    Unkept(Id, Keep, &'static str),
    /// And now the same place could, by the name of its draft.
    Kept(Id, String),
    /// What someone wrote in a channel that is gone now.
    Lost(Id, Vec<Rescued>),
    /// There may have been more in such a channel. Nobody could read it.
    PerhapsLost,
    /// What someone had written before and not sent is damaged. It is given up.
    Damaged,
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
    Cursors(Vec<(Id, i64)>),
    Next(Next, (usize, usize)),
    Looked(u64, Result<Found, &'static str>),
}

/// Why what someone writes can't be stored, for the person.
fn why(error: &Error) -> &'static str {
    match error {
        Error::LeaseExpired => {
            "This device was offline too long to save what you write. Connect to the server, and \
             keep Aulora open until then."
        }
        _ => {
            "What you write can’t be saved on this device. Its disk may be full. Keep Aulora \
             open until there is room again."
        }
    }
}

/// Reads what someone would miss of these channels, and then purges them. Where the store can't be
/// read, the person's words stay for a while and are looked for again. What others wrote goes at
/// once in any case.
fn lose(store: &mut Store, shelf: &mut Shelf, post: &mut Post, gone: Lost) -> Vec<Came> {
    post.refresh(store);
    let (mut came, mut later) = (vec![], Lost::new());
    let (mut names, mut is_unsure) = (vec![], false);
    for (channel, loss) in gone {
        let name = stream(&channel);
        let mut words = loss.words;
        let is_over = match written(store, &channel, &loss.known) {
            Ok(found) => {
                words.extend(found.words);
                is_unsure |= found.is_damaged;
                true
            }
            // It is purged already.
            Err(Error::Denied) => true,
            Err(_) if loss.tries < TRIES => {
                // This takes the place of all messages, and leaves the drafts.
                let _ = store.snapshot(&name, 0, &[]);
                let again = Loss {
                    words: vec![],
                    known: loss.known,
                    is_open: loss.is_open,
                    tries: loss.tries + 1,
                };
                later.insert(channel.clone(), again);
                false
            }
            Err(_) => {
                is_unsure = true;
                true
            }
        };
        if is_over {
            if !loss.is_open {
                let unsent = post.unsent().iter().map(|unsent| &unsent.message);
                let unsent = unsent.filter(|message| message.channel == channel);
                words.extend(unsent.map(Rescued::from));
            }
            shelf.forget(&channel);
            names.push(name);
        }
        // The same words can be in the memory and in the store.
        let mut all: Vec<Rescued> = vec![];
        for one in words {
            if !one.text.trim().is_empty() && all.iter().all(|other| other.text != one.text) {
                all.push(one);
            }
        }
        if !all.is_empty() {
            came.push(Came::Lost(channel, all));
        }
    }
    if !names.is_empty() {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        // They are hidden in any case. The rest is tried again with the next connection.
        let _ = store.purge(&names);
        post.refresh(store);
    }
    if is_unsure {
        came.push(Came::PerhapsLost);
    }
    if !later.is_empty() {
        came.push(Came::Unread(Work::Lose(later)));
    }
    came.push(waiting(post));
    came
}

/// The channels of these streams, together with those that are known already.
fn with(mut lost: Lost, streams: BTreeSet<String>) -> Lost {
    let channels = streams.iter().filter_map(|name| name.strip_prefix("chat:"));
    for channel in channels.filter_map(Id::new) {
        lost.entry(channel).or_default();
    }
    lost
}

/// What a draft says, and whether there was one that nobody can read any more. `give_up` empties
/// that, or nothing new could be saved in its place.
fn unless_damaged<T>(
    store: &mut Store,
    mut read: impl FnMut(&Store) -> Result<T, Error>,
    give_up: impl FnOnce(&mut Store) -> Result<(), Error>,
) -> (Result<T, Error>, Option<Came>) {
    let found = read(store);
    let is_damaged = matches!(found, Err(Error::Damaged(_)));
    if is_damaged && give_up(store).is_ok() {
        return (read(store), Some(Came::Damaged));
    }
    (found, None)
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
    /// What couldn't be written the last time, by its channel and the name of its draft.
    unkept: BTreeSet<(Id, String)>,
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
                let shelf = RefCell::new(shelf);
                let (text, damaged) = unless_damaged(
                    store,
                    |store| shelf.borrow_mut().draft(store, &channel, &slot),
                    |store| shelf.borrow_mut().give_up(store, &channel, Some(&slot)),
                );
                let came = match text {
                    Ok(text) => Came::Draft(channel, slot, text),
                    Err(_) => Came::Unread(Work::Draft(channel, slot)),
                };
                damaged.into_iter().chain([came]).collect()
            }
            Work::Unfinished(channel) => {
                let shelf = RefCell::new(shelf);
                let (found, damaged) = unless_damaged(
                    store,
                    |store| shelf.borrow_mut().unfinished(store, &channel),
                    |store| shelf.borrow_mut().give_up(store, &channel, None),
                );
                let came = match found {
                    Ok(found) => Came::Unfinished(channel, found),
                    Err(_) => Came::Unread(Work::Unfinished(channel)),
                };
                damaged.into_iter().chain([came]).collect()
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
                let kept = shelf.keep(store, &channel, &keep);
                if keep == Keep::Purge {
                    self.unkept.retain(|(of, _)| *of != channel);
                    let changed = post.refresh(store);
                    return changed.then(|| Back(waiting(post))).into_iter().collect();
                }
                // Without anything else, the next start asks the server for more.
                let Some(name) = keep.own() else {
                    return vec![];
                };
                let place = (channel, name);
                match kept {
                    Ok(()) if self.unkept.remove(&place) => vec![Came::Kept(place.0, place.1)],
                    Ok(()) => vec![],
                    Err(error) => {
                        self.unkept.insert(place.clone());
                        vec![Came::Unkept(place.0, keep, why(&error))]
                    }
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
            Work::Lose(lost) => {
                let gone: BTreeSet<Id> = lost.keys().cloned().collect();
                self.unkept.retain(|(of, _)| !gone.contains(of));
                lose(store, shelf, post, lost)
            }
            Work::Retain(channels) => {
                let streams: Vec<String> = channels.iter().map(stream).collect();
                let streams = streams.iter().map(String::as_str).collect();
                let gone = store.unauthorized("chat:", &streams);
                if gone.is_empty() {
                    return vec![];
                }
                lose(store, shelf, post, with(Lost::new(), gone))
            }
            Work::Leave { own, lost } => {
                let gone = store.unauthorized("chat:", &BTreeSet::new());
                let mut came = lose(store, shelf, post, with(lost, gone));
                // Where somebody's own words couldn't be read, nothing else is left by now.
                let later = came.iter().find_map(|came| match came {
                    Came::Unread(Work::Lose(later)) => Some(later),
                    _ => None,
                });
                let later: Vec<String> =
                    later.into_iter().flat_map(Lost::keys).map(stream).collect();
                let stays = later.iter().map(String::as_str).chain([own.as_str()]);
                let _ = store.retain("", &stays.collect());
                // The last one says what waits, and that is nothing now.
                post.refresh(store);
                came.retain(|came| !matches!(came, Came::Unsent(..)));
                came.push(waiting(post));
                came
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
            Work::Submitted {
                message,
                channel,
                slot,
            } => {
                shelf.submit(message, channel, &slot);
                vec![]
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
                let shelf = RefCell::new(shelf);
                let (waiting, damaged) = unless_damaged(
                    store,
                    |store| shelf.borrow_mut().files(store, &own),
                    |store| shelf.borrow_mut().give_up_files(store, &own),
                );
                let came = match waiting {
                    Ok(waiting) => Came::Files(Box::new(waiting)),
                    Err(_) => Came::Unread(Work::Files(own)),
                };
                damaged.into_iter().chain([came]).collect()
            }
            Work::KeepFiles {
                own,
                waiting,
                messages,
                rests,
            } => {
                let kept = shelf.keep_files(store, &own, &waiting).is_ok();
                for (_, message, _) in &messages {
                    if kept {
                        shelf.sent(store, message);
                    } else {
                        shelf.unsubmit(message);
                    }
                }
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
            Work::Cursors(channels) => {
                let all = channels.into_iter();
                let all = all.filter_map(|id| shelf.cursor(store, &id).map(|cursor| (id, cursor)));
                vec![Came::Cursors(all.collect())]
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
