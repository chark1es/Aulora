//! A list of messages on screen: the messages of a channel, or of one thread.
//! It joins what `aulora-client-chat` decides with the rows of the timeline.
use crate::{shelf, when};
use aulora_api::{
    Failure, Id,
    chat::{Anchor, GetThread, History, Message, ThreadView, Window},
};
// Under another name, because Leptos has a trait `Track`.
use aulora_client_chat::{Track as Messages, track::together};
use aulora_web_client::Link;
use aulora_web_shell::Shell;
use aulora_web_ui::Rows;
use leptos::{prelude::*, task::spawn_local};
use std::collections::HashMap;

/// A first guess at the height of a message, in pixels.
const ESTIMATE: f64 = 64.;

struct Inner {
    track: Messages,
    /// The number of the first message's row.
    first: i64,
    /// The messages that are in the page now, by row.
    drawn: HashMap<i64, RwSignal<Message>>,
    /// A page is on its way. There is never more than one.
    loading: bool,
    /// Another one was wanted meanwhile.
    missed: bool,
    /// Events since the question whose answer will replace everything.
    pending: Option<Vec<Message>>,
    /// The number of that question, and the last one that was given. The answers
    /// to the ones before it are for nobody any more.
    awaited: Option<u32>,
    asked: u32,
    /// Counts replacements, so that a late page isn't joined to another list.
    round: u32,
}

/// What stands over a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Lead {
    pub day: Option<String>,
    /// The unread messages begin here.
    pub fresh: bool,
    /// Who wrote it, and when.
    pub name: bool,
}

#[derive(Clone, Copy)]
pub struct Line {
    shell: Shell,
    channel: StoredValue<Id>,
    thread: StoredValue<Option<Id>>,
    inner: StoredValue<Inner, LocalStorage>,
    pub rows: Rows,
    /// Something is here to show, even if it is nothing.
    pub loaded: RwSignal<bool>,
    /// Newer messages exist that aren't loaded.
    pub behind: RwSignal<bool>,
    pub problem: RwSignal<Option<String>>,
    /// Grows when messages were added before others.
    edge: RwSignal<u32>,
    /// The mark from when the reader came. The line stays there while they
    /// read on.
    pub mark: RwSignal<Option<i64>>,
    /// Of a thread: whether this account follows it.
    pub following: RwSignal<bool>,
    /// The same as it was chosen or heard since the thread was asked for. The answer can be older.
    pub followed: StoredValue<Option<bool>>,
}

impl Line {
    pub fn new(shell: Shell, channel: Id, thread: Option<Id>) -> Self {
        let line = Self {
            shell,
            channel: StoredValue::new(channel),
            thread: StoredValue::new(thread),
            inner: StoredValue::new_local(Inner {
                track: Messages::default(),
                first: 0,
                drawn: HashMap::new(),
                loading: false,
                missed: false,
                pending: None,
                awaited: None,
                asked: 0,
                round: 0,
            }),
            rows: Rows::new(0, ESTIMATE),
            loaded: RwSignal::new(false),
            behind: RwSignal::new(false),
            problem: RwSignal::new(None),
            edge: RwSignal::new(0),
            mark: RwSignal::new(None),
            following: RwSignal::new(false),
            followed: StoredValue::new(None),
        };
        let (start, end) = (line.rows.near_start(), line.rows.near_end());
        let link = shell.link();
        let online = Memo::new(move |_| link.get() == Link::Online);
        Effect::new(move |_| {
            start.track();
            end.track();
            // Set by whatever takes the place of the list, too.
            line.behind.track();
            // What failed without a connection is asked for again.
            let _ = online.get();
            line.fill();
        });
        line
    }

    /// False once its view is gone. Nothing else here may run then.
    pub fn alive(&self) -> bool {
        self.inner.try_with_value(|_| ()).is_some()
    }

    /// Whether both are the same list.
    pub fn is(&self, other: &Self) -> bool {
        self.inner == other.inner
    }

    fn stream(&self) -> String {
        self.channel.with_value(|c| format!("chat:{c}"))
    }

    pub fn thread(&self) -> Option<Id> {
        self.thread.get_value()
    }

    /// This account follows the thread from now on, or not any more.
    pub fn follows(&self, now: bool) {
        self.followed.try_set_value(Some(now));
        self.following.try_set(now);
    }

    /// Call before asking for what [`Line::show`] gets. The answer can be
    /// older than an event that comes first, and even a deletion would be lost.
    /// Returns the number of the question, for [`Line::awaits`].
    pub fn expect(&self) -> u32 {
        let next = self.inner.try_update_value(|i| {
            i.asked += 1;
            i.awaited = Some(i.asked);
            i.pending = Some(vec![]);
            i.asked
        });
        next.unwrap_or_default()
    }

    /// Whether the answer still takes the place of everything. Nothing newer
    /// has done that or was asked for, and the view is still there.
    pub fn awaits(&self, ask: u32) -> bool {
        let awaited = self.inner.try_with_value(|i| i.awaited);
        awaited.flatten() == Some(ask)
    }

    /// Replaces everything.
    pub fn show(&self, window: Window) {
        let count = window.messages.len();
        let thread = self.thread.get_value();
        let behind = window.newer;
        self.rows.set_live(!behind);
        let first = self.rows.reset(count);
        let mut pending = None;
        self.inner.update_value(|i| {
            pending = i.pending.take();
            i.awaited = None;
            i.track = Messages::new(thread, window);
            i.first = first;
            i.drawn.clear();
            i.loading = false;
            i.missed = false;
            i.round += 1;
        });
        self.behind.set(behind);
        self.problem.set(None);
        self.loaded.set(true);
        for message in pending.into_iter().flatten() {
            self.receive(&message);
        }
    }

    /// Takes a message from an event. Returns whether it is new here. As long as
    /// nothing is loaded, it only waits for that.
    pub fn receive(&self, message: &Message) -> bool {
        let loaded = self.loaded.get_untracked();
        let mut changed = vec![];
        let mut appended = false;
        self.inner.update_value(|i| {
            if let Some(pending) = &mut i.pending {
                pending.push(message.clone());
            }
            if !loaded {
                return;
            }
            let found = i.track.receive(message);
            appended = found.appended;
            for at in found.messages {
                if let Some(signal) = i.drawn.get(&(i.first + at as i64)) {
                    changed.push((*signal, i.track.messages()[at].clone()));
                }
            }
        });
        for (signal, message) in changed {
            signal.try_set(message);
        }
        if appended {
            self.rows.append(1);
        }
        appended
    }

    /// The answer after [`Line::expect`] didn't come, or isn't needed.
    pub fn gave_up(&self) {
        self.inner.update_value(|i| {
            i.awaited = None;
            i.pending = None;
        });
    }

    pub fn message(&self, row: i64) -> Option<Message> {
        self.inner.with_value(|i| {
            let at = usize::try_from(row - i.first).ok()?;
            i.track.messages().get(at).cloned()
        })
    }

    pub fn row_of(&self, message: &Id) -> Option<i64> {
        self.inner
            .with_value(|i| Some(i.first + i.track.position(message)? as i64))
    }

    pub fn first(&self) -> Option<Message> {
        self.inner.with_value(|i| i.track.first().cloned())
    }

    pub fn last(&self) -> Option<Message> {
        self.inner.with_value(|i| i.track.last().cloned())
    }

    /// The message of a row while that row is in the page.
    pub fn drawn(&self, row: i64, message: Message) -> RwSignal<Message> {
        let signal = RwSignal::new(message);
        let inner = self.inner;
        inner.update_value(|i| {
            i.drawn.insert(row, signal);
        });
        on_cleanup(move || {
            inner.try_update_value(|i| {
                // The row can already be drawn again.
                if i.drawn.get(&row) == Some(&signal) {
                    i.drawn.remove(&row);
                }
            });
        });
        signal
    }

    /// Tracks, because an older page can change what stands before a row.
    pub fn lead(&self, row: i64, reader: Option<&Id>) -> Lead {
        self.edge.track();
        let mark = self.mark.get();
        let plain = Lead {
            day: None,
            fresh: false,
            name: true,
        };
        self.inner
            .try_with_value(|i| {
                let at = usize::try_from(row - i.first).ok()?;
                let messages = i.track.messages();
                let own = messages.get(at)?;
                let before = at.checked_sub(1).and_then(|at| messages.get(at));
                let new_day = before.is_none_or(|b| !when::same_day(b.at, own.at));
                let fresh = reader
                    .zip(mark)
                    .is_some_and(|(reader, mark)| i.track.first_unread(mark, reader) == Some(at));
                Some(Lead {
                    day: new_day.then(|| when::day(own.at)),
                    fresh,
                    name: new_day || fresh || before.is_none_or(|b| !together(b, own)),
                })
            })
            .flatten()
            .unwrap_or(plain)
    }

    /// The row where the unread messages begin, if it is loaded.
    pub fn first_unread(&self, reader: &Id) -> Option<i64> {
        let mark = self.mark.get_untracked()?;
        self.inner
            .with_value(|i| Some(i.first + i.track.first_unread(mark, reader)? as i64))
    }

    /// Whether something unread is older than what is loaded.
    pub fn unread_before(&self) -> bool {
        let mark = self.mark.get_untracked();
        self.inner.with_value(|i| {
            i.track.older
                && i.track
                    .first()
                    .zip(mark)
                    .is_some_and(|(first, mark)| mark > 0 && first.seq > mark + 1)
        })
    }

    // Pages.

    pub async fn ask(&self, from: Anchor) -> Result<Window, Failure> {
        let http = self.shell.http();
        match self.thread.get_value() {
            None => {
                let channel = self.channel.get_value();
                http.ask(&History {
                    channel,
                    from,
                    limit: None,
                })
                .await
            }
            Some(thread) => {
                let question = GetThread {
                    thread,
                    from,
                    limit: None,
                };
                let ThreadView { replies, .. } = http.ask(&question).await?;
                Ok(replies)
            }
        }
    }

    /// Marks a request as running, and returns its round. `None` if one is.
    fn begin(&self) -> Option<u32> {
        self.inner
            .try_update_value(|i| {
                i.missed = i.loading;
                if i.loading {
                    return None;
                }
                i.loading = true;
                i.track.asked();
                Some(i.round)
            })
            .flatten()
    }

    /// Whether the answer still belongs here.
    fn end(&self, round: u32) -> bool {
        self.inner
            .try_update_value(|i| {
                let same = i.round == round;
                if same {
                    i.loading = false;
                }
                same
            })
            .unwrap_or(false)
    }

    /// Loads the page at an edge that is near. The edge says only once that it is,
    /// so this has to run again after each page.
    fn fill(&self) {
        let older = self.inner.with_value(|i| i.track.older);
        if older && self.rows.near_start().get_untracked() {
            self.load_older();
        } else if self.behind.get_untracked() && self.rows.near_end().get_untracked() {
            self.load_newer();
        }
    }

    /// The page didn't come. Only one that was wanted meanwhile is asked for now,
    /// or this would go on for as long as nothing answers.
    fn failed(&self) {
        let mut missed = false;
        self.inner.update_value(|i| {
            i.track.gave_up();
            missed = std::mem::take(&mut i.missed);
        });
        if missed {
            self.fill();
        }
    }

    fn load_older(&self) {
        let first = self
            .inner
            .with_value(|i| i.track.first().filter(|_| i.track.older).cloned());
        let Some(first) = first else { return };
        let Some(round) = self.begin() else { return };
        let line = *self;
        let stream = self.stream();
        let local = self.shell.local().filter(|_| self.thread().is_none());
        spawn_local(async move {
            let kept = local
                .as_ref()
                .and_then(|local| shelf::older(local, &stream, &first));
            let page = if let Some(page) = kept {
                Ok(page)
            } else {
                // The page is at least as new as what is here now.
                let as_of = local.as_ref().and_then(|l| shelf::cursor(l, &stream));
                let page = line.ask(Anchor::Before(first.seq)).await;
                if let (Some(local), Some(as_of), Ok(page)) = (&local, as_of, &page) {
                    shelf::page(local, &stream, as_of, first.seq, page);
                }
                page
            };
            if !line.end(round) {
                return;
            }
            match page {
                Ok(page) => {
                    let mut count = 0;
                    line.inner.update_value(|i| {
                        count = i.track.add_older(page);
                        i.first -= count as i64;
                    });
                    if count > 0 {
                        line.rows.prepend(count);
                        line.edge.update(|n| *n = n.wrapping_add(1));
                    }
                    // A page of replies only, or a short one.
                    line.fill();
                }
                Err(_) => line.failed(),
            }
        });
    }

    fn load_newer(&self) {
        let last = self.last();
        let Some(last) = last else { return };
        let Some(round) = self.begin() else { return };
        let line = *self;
        spawn_local(async move {
            let page = line.ask(Anchor::After(last.seq)).await;
            if !line.end(round) {
                return;
            }
            let Ok(page) = page else {
                line.failed();
                return;
            };
            let live = !page.newer;
            let mut count = 0;
            line.inner.update_value(|i| count = i.track.add_newer(page));
            line.rows.append(count);
            // After the rows are there, or the list would jump to their end.
            line.rows.set_live(live);
            line.behind.set(!live);
            // Someone can have gone to the start meanwhile.
            line.fill();
        });
    }

    /// Goes to where the list ends now, loading it if needed.
    pub fn newest(&self) {
        if !self.behind.get_untracked() {
            self.rows.follow();
            return;
        }
        self.jump(Anchor::Newest);
    }

    /// Replaces the list with the messages at another place.
    pub fn jump(&self, from: Anchor) {
        let line = *self;
        let ask = self.expect();
        spawn_local(async move {
            let found = line.ask(from).await;
            if !line.awaits(ask) {
                return;
            }
            match found {
                Ok(window) => {
                    line.show(window);
                    let reader = line.shell.user().get_untracked();
                    let row = reader.and_then(|reader| line.first_unread(&reader));
                    if let (Anchor::Around(_), Some(row)) = (from, row) {
                        line.rows.focus(row);
                    }
                }
                Err(failure) => {
                    line.gave_up();
                    line.shell.tell(failure.message);
                }
            }
        });
    }
}
