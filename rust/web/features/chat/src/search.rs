//! Search in this browser. The server has no index of what people wrote, so
//! this fills one here, a page at a time, and asks the server about each hit
//! before it is shown.
use crate::{counts::counts, dialogs::Late, parts, row::card, shelf};
use aulora_api::{
    Code, Id,
    access::Permission,
    chat::{Archive, ChannelSnapshot, Heads, MAX_MESSAGES, Message, MessagesById},
    read,
};
use aulora_client_chat::{
    ById,
    track::{is_newer, searchable},
};
use aulora_storage::{ArchivePage, Hit, matches};
use aulora_web_client::{Link, StreamUpdate};
use aulora_web_shell::{Route, Shell, pause, piece};
use aulora_web_storage::BrowserUnicode;
use aulora_web_ui::{Dialog, TextField};
use aulora_web_workspace::{Workspace, chat_stream, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::Cell, rc::Rc, time::Duration};

/// Filling the index can wait until the page has settled.
const START: Duration = Duration::from_secs(5);
/// Between two channels. The server keeps a stream for a while after it is
/// dropped, and allows only so many.
const BETWEEN: Duration = Duration::from_millis(200);
/// Longer than the store's own pause between two pages.
const PAGE: Duration = Duration::from_millis(550);
const PATIENCE: u32 = 100;
const HITS: usize = 50;

/// Whether something is new in a channel: how far it is, and its last message. An edit and a
/// reply in a thread only move the first. A server that doesn't know the question gives the
/// second.
type Mark = (Option<i64>, Option<i64>);

#[derive(Clone, Copy)]
pub struct Index {
    workspace: Workspace,
    running: StoredValue<bool>,
    /// Someone has asked for what is new while it was running.
    again: StoredValue<bool>,
    /// How far each channel is, as the server said last.
    heads: StoredValue<ById<i64>>,
    /// What each channel had when it was brought up to date.
    visited: StoredValue<ById<Mark>>,
    /// Grows when something new came into the index, so that a search looks again.
    news: RwSignal<u32>,
    /// The messages that the open search shows, and those that it has just asked the server about.
    asked: StoredValue<Vec<Id>>,
    /// Those of them that a stream has told of since.
    changed: RwSignal<ById<Message>>,
    /// Channels that are searched in full, and all of them. While someone searches in one
    /// channel, only that one counts.
    progress: RwSignal<(usize, usize)>,
    /// The search that was opened last.
    hunt: StoredValue<Option<Hunt>>,
    /// It shows as many messages as it can.
    full: StoredValue<bool>,
}

/// What came of looking for a page of the past.
enum Step {
    Read,
    /// Nothing just now, such as after a failure. Others can have their turn.
    Rests,
    /// Everything is here.
    Done,
}

thread_local! {
    static INDEX: Cell<Option<Index>> = const { Cell::new(None) };
}

pub fn index() -> Index {
    INDEX.get().expect("begin ran first")
}

pub(crate) fn begin(shell: Shell) {
    let index = Index {
        workspace: workspace(),
        running: StoredValue::new(false),
        again: StoredValue::new(false),
        heads: StoredValue::new(ById::new()),
        visited: StoredValue::new(ById::new()),
        news: RwSignal::new(0),
        asked: StoredValue::new(vec![]),
        changed: RwSignal::new(ById::new()),
        progress: RwSignal::new((0, 0)),
        hunt: StoredValue::new(None),
        full: StoredValue::new(false),
    };
    INDEX.set(Some(index));
    let (account, link) = (shell.account(), shell.link());
    let ready = Memo::new(move |_| account.get().filter(|_| link.get() == Link::Online));
    Effect::new(move |_| {
        index.visited.update_value(ById::clear);
        if ready.get().is_some() {
            set_timeout(move || index.run(), START);
        }
    });
}

impl Index {
    /// The search that is open now.
    fn hunt(&self) -> Option<Hunt> {
        let is_open = |hunt: &Hunt| hunt.open.try_get_untracked() == Some(true);
        self.hunt.get_value().filter(is_open)
    }

    /// The channel that someone searches in, if it is only one.
    fn only(&self) -> Option<Id> {
        self.hunt()?.channel.try_get_value().flatten()
    }

    /// The channel on screen.
    fn shown(&self) -> Option<Id> {
        let route = self.workspace.shell().route().get_untracked()?;
        match route.view() {
            Route::Channel(id) => Some(id),
            _ => None,
        }
    }

    /// Every channel that can be read now: the one on screen, and then the busiest first.
    fn channels(&self) -> Vec<Id> {
        let last = |id: &Id| {
            counts()
                .unread()
                .with_untracked(|unread| unread.get(id).and_then(|one| one.last_at))
        };
        let mut channels: Vec<Id> = self.workspace.channels().with_untracked(|channels| {
            channels
                .values()
                .filter(|c| c.permissions.has(Permission::ReadHistory))
                .map(|c| c.id.clone())
                .collect()
        });
        let shown = self.shown();
        channels.sort_by_key(|id| (shown.as_ref() != Some(id), std::cmp::Reverse(last(id))));
        channels
    }

    /// A stream tells of this message, and the index has it by now. It can be among the results,
    /// or belong there from now on: a page of the past can still have its old words.
    pub(crate) fn heard(&self, message: &Message) {
        if !self.asked.with_value(|asked| asked.contains(&message.id)) {
            self.tell_of(std::slice::from_ref(message));
            return;
        }
        self.changed.update(|changed| {
            let known = changed.get(&message.id);
            if known.is_none_or(|known| is_newer(message, known)) {
                changed.insert(message.id.clone(), message.clone());
            }
        });
    }

    /// The results as they are now, without what is in a channel that can't be read any more.
    fn refresh(&self, found: &mut Found) {
        self.changed.with(|changed| {
            for message in &mut found.messages {
                let new = changed.get(&message.id);
                if let Some(new) = new.filter(|new| is_newer(new, message)) {
                    message.clone_from(new);
                }
            }
        });
        let letters = BrowserUnicode::default();
        let words = &found.words;
        found.messages.retain(|message| {
            let channel = self.workspace.channel(&message.channel);
            channel.is_some_and(|own| own.permissions.has(Permission::ReadHistory))
                && shows(&letters, message, words)
        });
    }

    /// Brings the index up to date.
    pub fn run(&self) {
        let index = *self;
        spawn_local(async move {
            index.begin().await;
        });
    }

    /// Returns once that goes on, or false if it can't. What does it is in a part of the
    /// client, because opening a channel needs none of it.
    async fn begin(&self) -> bool {
        let shell = self.workspace.shell();
        let Some(fill) = (parts().fill)().await else {
            return false;
        };
        // It draws nothing.
        drop(fill(shell, None));
        true
    }

    /// Says how far it is.
    fn look(&self) {
        let Some(local) = self.workspace.shell().local() else {
            return;
        };
        let channels = self.only().map_or_else(|| self.channels(), |id| vec![id]);
        let streams: Vec<String> = channels.iter().map(chat_stream).collect();
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        if let Ok(progress) = local.with(|store| store.search_progress(&names)) {
            self.progress.set((progress.complete, progress.streams));
        }
    }

    /// One step after the other. It ends when there is nothing left, or without a
    /// connection.
    pub(crate) fn fill(&self) {
        self.look();
        if self.running.get_value() {
            // Someone looks for something now, so what is new comes before the past.
            self.again.set_value(true);
            return;
        }
        self.running.set_value(true);
        let index = *self;
        spawn_local(async move {
            let user = index.workspace.shell().user().get_untracked();
            index.visit_all(&user).await;
            while index.goes_on(&user) {
                if index.again.try_update_value(std::mem::take) == Some(true) {
                    index.visit_all(&user).await;
                } else if !matches!(index.archive(index.channels()).await, Step::Done) {
                    pause(PAGE).await;
                } else {
                    break;
                }
            }
            index.running.set_value(false);
            // It hasn't heard of the pages since then.
            if index.full.get_value() {
                index.tell();
            }
        });
    }

    /// Whether this browser has read the channel, and something has changed there since.
    fn is_behind(&self, channel: &Id) -> bool {
        let local = self.workspace.shell().local();
        let cursor = local.and_then(|local| shelf::cursor(&local, &chat_stream(channel)));
        let head = self.heads.with_value(|heads| heads.get(channel).copied());
        cursor.is_some() && head > cursor
    }

    /// Reads the past of the channel that someone searches in before anything else, or of the one
    /// on screen while nobody searches. Whoever searches everywhere waits for what is new.
    async fn hurry(&self, user: &Option<Id>) {
        while self.goes_on(user) {
            let first = match self.hunt() {
                Some(_) => self.only(),
                None => self.shown(),
            };
            let Some(first) = first else { return };
            if !matches!(self.archive(vec![first]).await, Step::Read) {
                return;
            }
            pause(PAGE).await;
        }
    }

    /// Takes in what is new in every channel. That takes a while if there are many, so it ends
    /// early if someone asks for what is new again. What was read already isn't read twice.
    async fn visit_all(&self, user: &Option<Id>) {
        // It begins some time after the connection, and that or the session can be over by
        // then. Nothing is asked for somebody who has signed out.
        if !self.goes_on(user) {
            return;
        }
        let shell = self.workspace.shell();
        if let Ok(heads) = shell.http().ask(&Heads {}).await {
            let heads = heads.into_iter().map(|one| (one.channel, one.head));
            self.heads.set_value(heads.collect());
        }
        let mut channels = self.channels();
        // Someone may look for what was changed or answered just now.
        let only = self.only();
        channels.sort_by_cached_key(|id| (only.as_ref() != Some(id), !self.is_behind(id)));
        let (mut new, mut told) = (0, 0);
        for channel in channels {
            self.hurry(user).await;
            if !self.goes_on(user) || self.again.get_value() {
                break;
            }
            // Other channels are nothing to a search in one.
            let is_sought = self.only().is_none_or(|only| only == channel);
            new += usize::from(self.visit(channel).await && is_sought);
            // At once for the first one, and then ever less often, because each search asks the
            // server too.
            if new > 2 * told {
                self.tell();
                told = new;
            }
        }
        if new > told {
            self.tell();
        }
    }

    fn tell(&self) {
        self.news.update(|news| *news = news.wrapping_add(1));
    }

    fn goes_on(&self, user: &Option<Id>) -> bool {
        let now = self.workspace.shell().user().get_untracked();
        user.is_some() && now == *user && self.workspace.online()
    }

    /// Takes in what a channel had since the last time, through its stream.
    /// Returns whether there was anything to take in.
    async fn visit(&self, channel: Id) -> bool {
        let shell = self.workspace.shell();
        let (Some(local), live) = (shell.local(), shell.live()) else {
            return false;
        };
        let last = counts()
            .unread()
            .with_untracked(|unread| unread.get(&channel).and_then(|one| one.last_at));
        let mark = (
            self.heads.with_value(|heads| heads.get(&channel).copied()),
            last,
        );
        let stream = chat_stream(&channel);
        let known = self.visited.with_value(|v| v.get(&channel) == Some(&mark));
        // An open channel keeps itself current.
        if known || live.follows(&stream) {
            return false;
        }
        let mut new = false;
        let done = Rc::new(Cell::new(false));
        let ready = done.clone();
        let name = stream.clone();
        let index = *self;
        let cursor = shelf::cursor(&local, &stream);
        let subscription = live.subscribe_from(&stream, cursor, move |update| match update {
            StreamUpdate::Snapshot { head, data } => {
                if let Some(found) = read::<ChannelSnapshot>(data) {
                    shelf::snapshot(&local, &name, *head, &found);
                    for message in &found.window.messages {
                        index.heard(message);
                    }
                }
            }
            StreamUpdate::Event {
                seq, kind, data, ..
            } => {
                let message = data
                    .as_ref()
                    .filter(|_| kind == "message")
                    .and_then(read::<Message>);
                shelf::event(&local, &name, *seq, message.as_ref());
                if let Some(message) = message {
                    index.heard(&message);
                }
            }
            StreamUpdate::Ready | StreamUpdate::Closed(_) => ready.set(true),
            StreamUpdate::Signal { .. } | StreamUpdate::Delayed => {}
        });
        for _ in 0..PATIENCE {
            if done.get() {
                self.visited.update_value(|v| {
                    v.insert(channel, mark);
                });
                new = true;
                break;
            }
            pause(Duration::from_millis(50)).await;
        }
        drop(subscription);
        pause(BETWEEN).await;
        new
    }

    /// Fetches one page of the past of these channels, of the first one that isn't complete.
    async fn archive(&self, channels: Vec<Id>) -> Step {
        let shell = self.workspace.shell();
        let Some(local) = shell.local() else {
            return Step::Done;
        };
        let streams: Vec<String> = channels.iter().map(chat_stream).collect();
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        let (progress, task) = local.with(|store| {
            let progress = store.search_progress(&names).unwrap_or_default();
            (progress, store.next_archive(&names))
        });
        let Ok(task) = task else { return Step::Done };
        let Some(task) = task else {
            // Some channel may have no snapshot to begin with.
            let begun = |name: &&str| local.with(|s| s.cursor(name)).ok().flatten().is_some();
            let begun = names.iter().copied().filter(|n| begun(n)).count();
            return if progress.complete < begun {
                Step::Rests
            } else {
                Step::Done
            };
        };
        let channel = task.stream.strip_prefix("chat:").and_then(Id::new);
        let (Some(channel), Some(as_of)) = (channel, shelf::cursor(&local, &task.stream)) else {
            local.with(|store| store.archive_failed(&task));
            return Step::Rests;
        };
        let before = task
            .cursor
            .as_ref()
            .and_then(|c| <[u8; 8]>::try_from(&c[..]).ok())
            .map(i64::from_be_bytes);
        match shell.http().ask(&Archive { channel, before }).await {
            Ok(found) => {
                let page = ArchivePage {
                    as_of,
                    documents: found
                        .messages
                        .iter()
                        .map(|message| shelf::document(message, as_of))
                        .collect(),
                    next: found.before.map(|seq| seq.to_be_bytes().to_vec()),
                    total: None,
                };
                // If something newer replaced the channel, it starts over.
                if local.with(|store| store.save_archive(&task, page)).is_err() {
                    return Step::Rests;
                }
                self.look();
                self.tell_of(&found.messages);
                Step::Read
            }
            Err(_) => {
                local.with(|store| store.archive_failed(&task));
                Step::Rests
            }
        }
    }

    /// The open search looks again if one of these is for it. Without room for more it waits.
    fn tell_of(&self, messages: &[Message]) {
        let words = self.hunt().and_then(|hunt| hunt.text.try_get_untracked());
        let words = words.filter(|words| !words.trim().is_empty() && !self.full.get_value());
        let Some(words) = words else { return };
        let (only, letters) = (self.only(), BrowserUnicode::default());
        let is_sought = |one: &Message| {
            only.as_ref().is_none_or(|only| *only == one.channel) && shows(&letters, one, &words)
        };
        if messages.iter().any(is_sought) {
            self.tell();
        }
    }

    /// The open search shows `messages` now, and nothing else that it has asked about. What was
    /// heard of the others meanwhile can make one of them belong there.
    fn has_found(&self, messages: &[Message]) {
        let shown: Vec<Id> = messages.iter().map(|message| message.id.clone()).collect();
        let mut others = vec![];
        self.changed.update_untracked(|changed| {
            let is_other = |(id, _): &(&Id, &Message)| !shown.contains(id);
            let all = changed.iter().filter(is_other);
            others.extend(all.map(|(_, message)| message.clone()));
            for message in &others {
                changed.remove(&message.id);
            }
        });
        self.asked.set_value(shown);
        self.tell_of(&others);
    }

    /// Finds messages, newest first, in one channel or in all. Each is read
    /// from the server, which leaves out what this account can't see any more.
    async fn find(&self, text: &str, channel: Option<Id>) -> Result<Found, String> {
        let shell = self.workspace.shell();
        let Some(local) = shell.local() else {
            return Err("This tab has no index. Search in the tab that opened first.".into());
        };
        let channels = channel.map_or_else(|| self.channels(), |channel| vec![channel]);
        let streams: Vec<String> = channels.iter().map(chat_stream).collect();
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        let mut last: Option<Hit> = None;
        loop {
            let results = local
                .with(|store| store.search(text, &names, last.as_ref(), HITS))
                .map_err(|_| "The search doesn't work right now. Try again.".to_owned())?;
            let mut found = Found {
                words: text.to_owned(),
                messages: vec![],
                more: results.hits.len() >= HITS,
                cut_short: results.cut_short,
            };
            let ids = results.hits.iter().map(|hit| Id::new(hit.id.clone()));
            let messages: Vec<Id> = ids.flatten().take(MAX_MESSAGES).collect();
            if !messages.is_empty() {
                self.asked.update_value(|asked| {
                    let new = messages.iter().filter(|id| !asked.contains(id));
                    let new: Vec<Id> = new.cloned().collect();
                    asked.extend(new);
                });
                let answer = shell.http().ask(&MessagesById { messages }).await;
                found.messages = answer.map_err(|failure| match failure.code {
                    Code::Unavailable => {
                        "Search needs a connection to show what it found.".to_owned()
                    }
                    _ => failure.message,
                })?;
                // Someone can have changed one since the index took it in.
                let letters = BrowserUnicode::default();
                found.messages.retain(|one| shows(&letters, one, text));
            }
            // Older ones can be left where all of these have changed.
            if !found.messages.is_empty() || !found.more {
                return Ok(found);
            }
            last = results.hits.last().cloned();
        }
    }
}

fn shows(letters: &BrowserUnicode, message: &Message, words: &str) -> bool {
    searchable(message).is_some_and(|text| matches(letters, text, words))
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Found {
    /// What was looked for.
    words: String,
    messages: Vec<Message>,
    /// Older ones have the words too, or had them.
    more: bool,
    cut_short: bool,
}

/// What the dialog and its results have in common, and the index knows of them.
#[derive(Clone, Copy)]
pub(crate) struct Hunt {
    open: RwSignal<bool>,
    /// Without one, everywhere.
    channel: StoredValue<Option<Id>>,
    /// What to look for. Setting it looks again.
    text: RwSignal<String>,
}

/// Searches everywhere, or in one channel. The field is here at once, so that nothing
/// that is typed gets lost, and Enter counts before the results can be drawn.
#[component]
pub fn Search(
    open: RwSignal<bool>,
    #[prop(optional_no_strip)] channel: Option<Id>,
    /// What to look for at once when it opens.
    #[prop(default = RwSignal::new(String::new()))]
    words: RwSignal<String>,
) -> impl IntoView {
    let shell = workspace().shell();
    let title = if channel.is_some() {
        "Search in this channel"
    } else {
        "Search messages"
    };
    let hunt = Hunt {
        open,
        channel: StoredValue::new(channel),
        text: RwSignal::new(String::new()),
    };
    Effect::new(move |_| {
        if open.get() {
            // Before it goes on, so that it begins with this channel.
            index().hunt.set_value(Some(hunt));
            index().run();
        }
    });
    let hits = move || {
        hunt.text.set(words.get_untracked());
        provide_context(Late::Hits(hunt));
        piece(shell, parts().dialogs, "hits")
    };
    view! {
        <Dialog open title>
            <form
                class="inline"
                role="search"
                on:submit=move |event| {
                    event.prevent_default();
                    hunt.text.set(words.get_untracked());
                }
            >
                <TextField label="Words" value=words />
                <button class="button primary" type="submit">
                    "Search"
                </button>
            </form>
            {hits}
        </Dialog>
    }
}

/// The results. Only for the part: see `dialogs.rs`.
#[component]
pub(crate) fn Hits(hunt: Hunt) -> impl IntoView {
    let shell = workspace().shell();
    let found = RwSignal::new(None::<Result<Found, String>>);
    let round = StoredValue::new(0_u32);
    on_cleanup(|| {
        index().asked.set_value(vec![]);
        index().changed.set(ById::new());
    });
    // Whether the index goes on. A search can come before that is known, and waits for it.
    let goes_on = RwSignal::new(None::<bool>);
    spawn_local(async move {
        goes_on.try_set(Some(index().begin().await));
    });
    let text = move || Some(hunt.text.get()).filter(|text| !text.trim().is_empty());
    let waits = move || goes_on.get().is_none() && text().is_some();
    Effect::new(move |_| {
        let Some(text) = text().filter(|_| goes_on.get().is_some()) else {
            return;
        };
        // What came into the index meanwhile can have the words too.
        index().news.track();
        round.update_value(|r| *r += 1);
        let own = round.get_value();
        index().full.set_value(false);
        spawn_local(async move {
            let Some(channel) = hunt.channel.try_get_value() else {
                return;
            };
            let result = index().find(&text, channel).await;
            if round.try_get_value() != Some(own) {
                return;
            }
            let is_full = result.as_ref().is_ok_and(|found| found.more);
            index().full.set_value(is_full);
            index().has_found(result.as_ref().map_or(&[][..], |found| &found.messages[..]));
            // The same results aren't drawn again, or whoever is on one of them loses their place.
            if found.with_untracked(|known| known.as_ref() != Some(&result)) {
                found.set(Some(result));
            }
        });
    });
    let show = Callback::new(move |id: Id| {
        let place = found.with_untracked(|found| {
            let Some(Ok(found)) = found else { return None };
            let message = found.messages.iter().find(|m| m.id == id)?;
            Some(Route::Message {
                channel: message.channel.clone(),
                message: id.clone(),
            })
        });
        hunt.open.set(false);
        if let Some(route) = place {
            shell.go(&route);
        }
    });
    let is_one = hunt.channel.with_value(Option::is_some);
    let is_partly = move || {
        let (done, all) = index().progress.get();
        done < all
    };
    let results = move || {
        let mut found = found.get()?;
        if let Ok(found) = &mut found {
            index().refresh(found);
        }
        Some(match found {
            Err(problem) => view! { <p class="problem">{problem}</p> }.into_any(),
            // All that were shown are deleted by now.
            Ok(found) if found.messages.is_empty() && found.more => {
                view! { <p>"Search again to find older messages."</p> }.into_any()
            }
            Ok(found) if found.messages.is_empty() => {
                // A search everywhere says above how many channels it knows.
                let is_open = is_one && is_partly();
                let words = if is_open {
                    "Nothing found so far."
                } else {
                    "Nothing found."
                };
                view! { <p>{words}</p> }.into_any()
            }
            Ok(found) => {
                let count = found.messages.len();
                let count = if found.more {
                    format!("The newest {count} messages")
                } else if count == 1 {
                    "1 message".to_owned()
                } else {
                    format!("{count} messages")
                };
                view! {
                    <p>{count} {(found.cut_short || found.more).then_some(". Add a word to find more")}</p>
                    <ul role="list" class="rows">
                        {found
                            .messages
                            .iter()
                            .map(|message| {
                                let place = workspace()
                                    .channel(&message.channel)
                                    .map(|c| workspace().title(&c));
                                view! { <li>{card(message, place, show)}</li> }
                            })
                            .collect_view()}
                    </ul>
                }
                .into_any()
            }
        })
    };
    view! {
        <p class="hint">
            {move || {
                is_partly()
                    .then(|| {
                        if is_one {
                            return "This browser hasn't read all of this channel yet. Older messages may be missing."
                                .to_owned();
                        }
                        let (done, all) = index().progress.get();
                        format!(
                            "This browser has read {done} of {all} channels in full. Older messages of the others may be missing.",
                        )
                    })
            }}
            {move || {
                (goes_on.get() == Some(false))
                    .then_some("New messages can't be added to the search right now. Some may be missing.")
            }}
        </p>
        <div role="status">
            {move || waits().then(|| view! { <p>"Getting the search ready…"</p> })} {results}
        </div>
    }
}
