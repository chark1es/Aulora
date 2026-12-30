//! One list of messages with a field to write in: a channel, or one of its threads. What to do
//! with a message is on its row, for whoever points at it or has it in focus. All tabs share the
//! conversation, and each has its own place in the list.
pub(super) mod files;
mod plays;

use super::emoji::{self, Done, Palette};
use crate::{
    body::{self, Shown},
    people::{Heard, People},
    workspace::route_to,
};
use aulora_account::Status;
use aulora_api::{
    Id,
    access::ChannelKind,
    chat::{Message, Reaction, Reactors},
};
use aulora_client_chat::{Names, Unsent, authors, lines, rights::Rights, text::Unsendable, typing};
use aulora_client_emoji::spoken;
use aulora_conversation::{
    Change, Conversation, Key, Line, Place, Pressed, Row, Say, Slot, codes, nameable, named,
    offering::Naming,
};
use aulora_desktop_people::Model as Known;
use aulora_feature::HostAccount as _;
use aulora_ui_connections::Linked;
use aulora_ui_gpui::{
    Field,
    features::{Host, Place as OpenIn},
    kit::{self, Kind},
    rows::{ListState, RowKey, list},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, KeyDownEvent, ListOffset, Modifiers, MouseButton, PromptButton, PromptLevel, Role,
    SharedString, Stateful, Subscription, Task, Window, div, prelude::*, px,
};
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Ask for more once this few rows are left above or below.
const NEAR: usize = 15;

/// How long to wait before asking for the same page again, if the last time brought none.
const AGAIN: Duration = Duration::from_secs(3);

/// Tells the views of one conversation apart.
static VIEWS: AtomicU32 = AtomicU32::new(0);

/// How many emojis are on a message itself. The palette has all others.
const QUICK: usize = 6;

/// Someone wants to see the replies to this message.
pub struct OpenThread(pub Id);
impl EventEmitter<OpenThread> for Lane {}

/// Someone wants to see a picture of this message, out of all that it has.
pub struct OpenPicture {
    pub message: Id,
    pub files: Vec<Id>,
    pub at: usize,
}
impl EventEmitter<OpenPicture> for Lane {}

/// Someone wants to read a PDF of this message.
pub struct OpenPdf {
    pub message: Id,
    pub file: Id,
    pub name: String,
}
impl EventEmitter<OpenPdf> for Lane {}

/// What someone can do with a message.
#[derive(Clone, PartialEq)]
enum Action {
    /// Shows a few emojis.
    Choose,
    /// Shows all of them.
    Palette,
    /// Shows the links in the message.
    Links,
    /// Opens this one.
    Open(String),
    React {
        emoji: String,
        name: String,
    },
    /// Shows who has reacted, or hides that again.
    Reacted,
    Quote,
    Thread,
    /// Copies what it says.
    Copy,
    /// Copies the link to it.
    Link,
    /// Opens the page about whoever wrote it.
    Author,
    Edit,
    Pin(bool),
    Delete,
}

/// What the buttons of a message are about, once somebody has pressed one that has more.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Emoji,
    Link,
}

/// A message that is being changed, in a field above the composer.
struct Editing {
    message: Id,
    field: Field,
    known: SharedString,
    _follows: Subscription,
}

/// All emojis, over the messages.
struct Choosing {
    palette: Entity<Palette>,
    /// The message that somebody reacts to. Otherwise it is for the composer.
    message: Option<Id>,
    _done: Subscription,
}

/// Who has reacted to a message.
struct Reacted {
    message: Id,
    /// For each emoji, what the message said of it when the server was asked, and who has chosen
    /// it. A message itself only has the first few.
    found: BTreeMap<String, (Reaction, Vec<Id>)>,
    _asks: Vec<Task<()>>,
}

pub struct Lane {
    people: Entity<People>,
    host: Host,
    number: u64,
    channel: Id,
    place: Place,
    view: u32,
    list: ListState,
    /// One for each row, in the order of the list.
    rows: Vec<FocusHandle>,
    composer: Field,
    /// What the composer and the shared draft both had last.
    known: SharedString,
    /// What someone is naming in the composer.
    naming: Option<Naming>,
    /// Why something didn't work.
    problem: Option<SharedString>,
    /// A new message, for screen readers.
    spoken: SharedString,
    /// The message to give the keyboard to.
    target: Option<Id>,
    /// This tab asked to go somewhere. Others on the conversation stay where they are.
    pub(super) moves: bool,
    /// The message that Tab leads to, if it is in view.
    current: Option<Id>,
    /// The row that Tab leads to in this frame.
    stop: Cell<Option<usize>>,
    pointed: Option<Id>,
    /// The message to choose an emoji for.
    choosing: Option<(Id, Choice)>,
    /// The file whose question has the keyboard, after someone has pressed Send.
    asked: Option<u64>,
    question: FocusHandle,
    /// Sound and video that someone has opened here, by their files.
    plays: BTreeMap<Id, plays::Opened>,
    /// The button that began each of them, or what has taken its place.
    play_keys: BTreeMap<Id, FocusHandle>,
    palette: Option<Choosing>,
    reacted: Option<Reacted>,
    /// The people of the workspace, for their pictures.
    faces: Option<(Entity<Known>, Subscription)>,
    /// What is under messages with links to GitHub.
    linked: Linked,
    /// The next reply goes to the channel, too.
    also: bool,
    editing: Option<Editing>,
    /// The next frame gives the keyboard to the field for editing.
    begins: bool,
    /// The field of an edit that is over, whose keyboard goes back to the composer.
    ended: Option<FocusHandle>,
    /// Everyone here whose names have been asked for.
    named: Vec<Id>,
    /// The end that was last reported as read, and whether anyone looked.
    looked: Cell<Option<Option<i64>>>,
    /// How many rows there were when more was asked for last, and when that was.
    paged: Cell<Option<(usize, Instant)>>,
    zone: TimeZone,
    _follows: [Subscription; 4],
    _tabs: Option<Subscription>,
}

fn row_key(key: &Key) -> RowKey {
    RowKey {
        // Its place in the channel is no other message's.
        id: key.seq.unsigned_abs(),
        revision: key.revision as u32,
    }
}

/// The day and the time of day in this place.
pub(super) fn local(at: i64, zone: &TimeZone) -> (Date, SharedString) {
    let time = Timestamp::from_millisecond(at).unwrap_or_default();
    let time = time.to_zoned(zone.clone());
    (time.date(), time.strftime("%H:%M").to_string().into())
}

/// How a day is called over its first message.
pub(super) fn day_name(day: Date, today: Date) -> String {
    if day == today {
        "Today".into()
    } else if today.yesterday().is_ok_and(|before| before == day) {
        "Yesterday".into()
    } else if day.year() == today.year() {
        day.strftime("%A, %-d %B").to_string()
    } else {
        day.strftime("%-d %B %Y").to_string()
    }
}

pub(super) fn why(unsendable: Unsendable) -> Option<SharedString> {
    match unsendable {
        Unsendable::Empty => None,
        Unsendable::TooLong(1) => Some("This message is one character too long.".into()),
        Unsendable::TooLong(by) => {
            Some(format!("This message is {by} characters too long.").into())
        }
    }
}

impl Lane {
    pub fn new(
        people: Entity<People>,
        host: Host,
        number: u64,
        channel: Id,
        place: Place,
        cx: &mut Context<Self>,
    ) -> Self {
        let (prefix, label, hint) = match &place {
            Place::Channel => ("chat", "Message", "Write a message"),
            Place::Thread(_) => ("thread", "Reply in the thread", "Write a reply"),
        };
        let id = host.control_id(&format!("{prefix}.composer"));
        let composer = Field::text(id, label, 8, cx)
            .placeholder(hint, cx)
            .leave_files(cx);
        if let Place::Thread(root) = &place {
            people.update(cx, |people, cx| {
                people.open_thread(number, &channel, root, cx)
            });
        }
        let (closing, own) = (people.clone(), cx.entity_id());
        let follows = [
            cx.subscribe(&people, |this, _, heard: &Heard, cx| this.hear(heard, cx)),
            cx.observe(&people, |this, _, cx| {
                this.follow_draft(cx);
                this.follow_edits(cx);
                this.know_everyone(cx);
                this.follow_plays(cx);
                // Names arrive one after the other.
                if this.naming.is_some() {
                    this.suggest(cx);
                }
                cx.notify();
            }),
            composer.observe(cx, |this, cx| this.typed(cx)),
            cx.on_release(move |this, cx| {
                this.close_plays(cx);
                if let Some((known, _)) = this.faces.take() {
                    known.update(cx, |known, cx| known.look_away(own, cx));
                }
                let (number, channel, view) = (this.number, this.channel.clone(), this.view);
                closing.update(cx, |people, cx| {
                    people.with(number, &channel, cx, |talk, now| talk.hide(view, now));
                    if let Place::Thread(root) = &this.place {
                        people.close_thread(number, &channel, root, cx);
                    }
                });
            }),
        ];
        let tabs = host.observe(cx, |this: &mut Self, cx| {
            if !this.host.is_shown(cx) {
                this.look_away(cx);
            }
        });
        let mut this = Self {
            people,
            _tabs: tabs,
            host,
            number,
            channel,
            place,
            view: VIEWS.fetch_add(1, Relaxed),
            list: ListState::new(0, px(400.)),
            rows: vec![],
            composer,
            known: SharedString::default(),
            naming: None,
            problem: None,
            spoken: SharedString::default(),
            target: None,
            moves: false,
            current: None,
            stop: Cell::new(None),
            pointed: None,
            choosing: None,
            asked: None,
            question: cx.focus_handle(),
            plays: BTreeMap::new(),
            play_keys: BTreeMap::new(),
            palette: None,
            reacted: None,
            faces: None,
            linked: Linked::new(number, cx, Self::links_known),
            also: false,
            editing: None,
            begins: false,
            ended: None,
            named: vec![],
            looked: Cell::new(None),
            paged: Cell::new(None),
            zone: TimeZone::system(),
            _follows: follows,
        };
        // Another tab can have it open already.
        let line = this.line(cx);
        let there: Vec<Key> = line.map_or(vec![], |line| line.keys().cloned().collect());
        this.insert(0, &there, cx);
        this.follow_draft(cx);
        this.follow_edits(cx);
        this
    }

    fn talk<'a>(&self, cx: &'a App) -> Option<&'a Conversation> {
        self.people
            .read(cx)
            .conversation(self.number, &self.channel)
    }

    fn line<'a>(&self, cx: &'a App) -> Option<&'a Line> {
        let talk = self.talk(cx)?;
        match &self.place {
            Place::Channel => Some(talk.messages()),
            Place::Thread(root) => talk.thread(root).map(|thread| &thread.line),
        }
    }

    /// The computer has looked, and has nothing of this conversation. A thread says by itself why
    /// it can't be shown.
    fn is_missing(&self, cx: &App) -> bool {
        let account = self.people.read(cx).accounts().account(self.number);
        let status = account.and_then(aulora_account::Account::status);
        let is_away = matches!(status, Some(Status::Connecting | Status::Offline));
        let talk = self.talk(cx).filter(|_| self.place == Place::Channel);
        is_away && talk.is_some_and(Conversation::is_missing)
    }

    fn message<'a>(&self, id: &Id, cx: &'a App) -> Option<&'a Message> {
        let line = self.line(cx)?;
        Some(line.row(line.position(id)?)?.message)
    }

    fn slot(&self) -> Slot {
        match &self.place {
            Place::Channel => Slot::Channel,
            Place::Thread(root) => Slot::Thread(root.clone()),
        }
    }

    /// The name of a control. A channel and its thread can stand side by side.
    fn id(&self, name: &str) -> SharedString {
        let prefix = match self.place {
            Place::Channel => "chat",
            Place::Thread(_) => "thread",
        };
        self.host.control_id(&format!("{prefix}.{name}"))
    }

    /// Lets this tab use the conversation.
    fn with(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Conversation, aulora_conversation::Now) -> aulora_conversation::Out,
    ) {
        let (number, channel) = (self.number, self.channel.clone());
        self.people
            .update(cx, |people, cx| people.with(number, &channel, cx, call));
    }

    fn name(&self, user: &Id, cx: &App) -> SharedString {
        let account = self.people.read(cx).accounts().account(self.number);
        let name = account.map_or("…", |account| account.lists.called(user));
        name.to_owned().into()
    }

    // What changed in the conversation.

    fn hear(&mut self, heard: &Heard, cx: &mut Context<Self>) {
        if heard.number != self.number {
            return;
        }
        match &heard.say {
            Say::Rows {
                channel,
                place,
                change,
            } if *channel == self.channel && *place == self.place => self.change(change, cx),
            Say::Show {
                channel,
                place,
                message,
            } if *channel == self.channel && *place == self.place && self.moves => {
                self.moves = false;
                self.show(message, cx);
            }
            Say::End { channel, place }
                if *channel == self.channel && *place == self.place && self.moves =>
            {
                self.moves = false;
                self.list.scroll_to_end();
            }
            Say::Speak(message)
                if message.channel == self.channel && self.place == Place::of(message) =>
            {
                let name = self.name(&message.author, cx);
                let names = self.named_in(message, cx);
                let text = body::plain(message.body.as_deref().unwrap_or_default(), &names);
                self.spoken = format!("{name}: {text}").into();
            }
            Say::Files(files) => self.files_known(files, cx),
            // Another tab with the same conversation can be faster. Then nothing is left here.
            Say::Send { channel, slot } if *channel == self.channel && *slot == self.slot() => {
                self.send(cx);
            }
            // It says which conversation only by who is in front.
            Say::Tell(problem) if self.looked.get().is_some() => {
                self.problem = Some(problem.clone().into());
            }
            _ => return,
        }
        cx.notify();
    }

    fn change(&mut self, change: &Change, cx: &mut Context<Self>) {
        match change {
            Change::Inserted { at, rows } => self.insert(*at, rows, cx),
            Change::Changed { at, row } => {
                self.list.change(*at, row_key(row));
                self.meet(std::slice::from_ref(&row.id), cx);
            }
            Change::Removed { at, rows } => {
                let range = *at..at + rows.len();
                self.list.splice_rows(range.clone(), []);
                self.rows.drain(range);
            }
        }
    }

    fn insert(&mut self, at: usize, keys: &[Key], cx: &mut Context<Self>) {
        let new: Vec<_> = keys.iter().map(|_| cx.focus_handle()).collect();
        let rows = keys.iter().map(row_key).zip(new.iter().cloned().map(Some));
        self.list.splice_rows(at..at, rows);
        self.rows.splice(at..at, new);
        let ids: Vec<Id> = keys.iter().map(|key| key.id.clone()).collect();
        self.meet(&ids, cx);
    }

    /// The other one in a conversation of two.
    fn other(&self, cx: &App) -> Option<Id> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        let channel = account.lists.channel(&self.channel)?;
        let mut others = channel.people.iter();
        let other = others.find(|person| **person != account.kept.user);
        other.filter(|_| channel.kind == ChannelKind::Dm).cloned()
    }

    /// Whether that one is there, and what they say about themselves. Nothing without a
    /// connection, because then nobody knows.
    pub(super) fn presence(&self, cx: &App) -> Option<String> {
        let (known, _) = self.faces.as_ref()?;
        let presence = known.read(cx).people()?.presence(&self.other(cx)?)?;
        let account = self.people.read(cx).accounts().account(self.number)?;
        let now = aulora_account::now();
        let now = account.server_time(now.ticks).unwrap_or(now.unix);
        Some(aulora_people::words::presence(presence, now))
    }

    /// Everyone in view needs a picture, and nobody else does.
    fn show_faces(&mut self, cx: &mut Context<Self>) {
        let Some(line) = self.line(cx) else { return };
        let rows = self.list.in_view().filter_map(|at| line.row(at));
        let mut users: Vec<Id> = rows.map(|row| row.message.author.clone()).collect();
        users.extend(self.other(cx));
        users.sort();
        users.dedup();
        if self.faces.is_none()
            && let Some(access) = self.host.account(cx)
        {
            let known = Known::of(&access, cx);
            let follows = cx.observe(&known, |_, _, cx| cx.notify());
            self.faces = Some((known, follows));
        }
        if let Some((known, _)) = &self.faces {
            let view = cx.entity_id();
            known.update(cx, |known, cx| known.look(view, users, cx));
        }
    }

    /// Everyone in these messages needs a name.
    fn meet(&self, messages: &[Id], cx: &mut Context<Self>) {
        let Some(line) = self.line(cx) else { return };
        let (mut people, mut files) = (vec![], vec![]);
        for id in messages {
            let Some(row) = line.position(id).and_then(|at| line.row(at)) else {
                continue;
            };
            people.push(row.message.author.clone());
            people.extend(
                row.message
                    .reply_to
                    .iter()
                    .map(|quote| quote.author.clone()),
            );
            people.extend(row.message.mentions.users.iter().cloned());
            files.extend(row.message.attachments.iter().cloned());
        }
        // Also those without a link, because it can have been edited out.
        let texts = messages.iter().filter_map(|id| {
            let row = line.row(line.position(id)?)?;
            Some((id.clone(), row.message.body.clone().unwrap_or_default()))
        });
        let texts = texts.collect();
        self.linked.see(texts, cx);
        self.ask_for(people, cx);
        self.describe(files, cx);
    }

    /// Something else is under these messages now, and their rows can be higher.
    fn links_known(&mut self, messages: &[Id], cx: &mut Context<Self>) {
        if let Some(line) = self.line(cx) {
            let own = messages.iter().filter_map(|id| line.position(id));
            for (at, key) in own.filter_map(|at| Some((at, line.keys().nth(at)?))) {
                self.list.change(at, row_key(key));
            }
        }
        cx.notify();
    }

    fn ask_for(&self, people: Vec<Id>, cx: &mut Context<Self>) {
        if !people.is_empty() {
            let (model, number) = (self.people.clone(), self.number);
            // The accounts can be what is speaking right now.
            cx.defer(move |cx| model.update(cx, |model, cx| model.meet(number, people, cx)));
        }
    }

    // Writing.

    /// The draft is shared with other tabs, and comes from the store at first.
    fn follow_draft(&mut self, cx: &mut Context<Self>) {
        let slot = self.slot();
        let draft = self.talk(cx).map(|talk| talk.draft(&slot));
        let Some(draft) = draft.filter(|draft| **draft != *self.known) else {
            return;
        };
        let draft = SharedString::from(draft.to_owned());
        self.known = draft.clone();
        self.composer.set_value(draft, cx);
        // Nobody is writing that name in this tab.
        self.naming = self.unfinished(cx);
        if let Some(naming) = &mut self.naming {
            naming.close();
        }
    }

    /// The composer has changed, or its caret has moved.
    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        // Only whoever names someone needs to know who can be named.
        let names = text.contains('@');
        if text != self.known {
            self.known = text.clone();
            self.problem = None;
            let slot = self.slot();
            self.with(cx, |talk, now| talk.typed(slot, text.to_string(), now));
        }
        // Somebody can have been let in since, so whoever begins another name asks again.
        let begins = self.unfinished(cx).is_some_and(|naming| !naming.is_code());
        if names && (begins || self.named.is_empty()) {
            self.with(cx, Conversation::ask_readers);
            self.know_everyone(cx);
        }
        self.suggest(cx);
        cx.notify();
    }

    fn unfinished(&mut self, cx: &App) -> Option<Naming> {
        let before = self.naming.take();
        let caret = self.composer.caret(cx);
        Naming::at(&self.composer.value(cx), caret, before)
    }

    fn tone(&self, cx: &App) -> Option<aulora_client_emoji::Tone> {
        self.people.read(cx).recent(self.number)?.tone
    }

    /// Someone types the colon that ends a code, such as `:smile:`. The emoji takes the place
    /// of all of it.
    fn end_code(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.keystroke.key_char.as_deref() != Some(":") {
            return false;
        }
        let Some(caret) = self.composer.caret(cx) else {
            return false;
        };
        let text = self.composer.value(cx);
        let (before, behind) = text.split_at(caret);
        let whole = format!("{before}:{behind}");
        let Some((done, end)) = codes::closed(&whole, caret + 1, self.tone(cx)) else {
            return false;
        };
        let start = before.rfind(':').unwrap_or(caret);
        let sign = done[start..end].to_owned();
        self.composer.replace(start..caret, &sign, w, cx);
        self.used(&sign, cx);
        true
    }

    /// Someone has chosen this emoji.
    fn used(&self, emoji: &str, cx: &mut Context<Self>) {
        let (number, name) = (self.number, spoken(emoji));
        self.people
            .update(cx, |people, cx| people.used(number, emoji, &name, cx));
    }

    /// Shows all emojis, for a reaction to this message or for the composer.
    fn open_palette(&mut self, message: Option<Id>, w: &mut Window, cx: &mut Context<Self>) {
        let (people, host, number) = (self.people.clone(), self.host.clone(), self.number);
        let prefix = match self.place {
            Place::Channel => "chat",
            Place::Thread(_) => "thread",
        };
        let palette = cx.new(|cx| Palette::new(people, host, number, prefix.into(), w, cx));
        w.focus(&palette.focus_handle(cx), cx);
        let done = cx.subscribe_in(&palette, w, |this, _, done: &Done, w, cx| {
            this.close_palette(done, w, cx);
        });
        self.palette = Some(Choosing {
            palette,
            message,
            _done: done,
        });
        cx.notify();
    }

    fn close_palette(&mut self, done: &Done, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Choosing { message, .. }) = self.palette.take() else {
            return;
        };
        let chosen = match done {
            Done::Chosen(cell) => Some(cell.text.clone()),
            Done::Closed => None,
        };
        match (message, chosen) {
            (Some(message), chosen) => {
                if let Some(emoji) = chosen {
                    self.react(message.clone(), emoji, cx);
                }
                self.come_back(message, cx);
            }
            (None, chosen) => {
                let composer = self.composer.clone();
                if let Some(emoji) = chosen {
                    let end = composer.value(cx).len();
                    let at = composer.caret(cx).unwrap_or(end);
                    composer.replace(at..at, &emoji, w, cx);
                    self.used(&emoji, cx);
                }
                w.focus(&composer.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    /// Shows what fits what stands in front of the caret.
    fn suggest(&mut self, cx: &mut Context<Self>) {
        let mut naming = self.unfinished(cx);
        if let Some(naming) = naming.as_mut().filter(|naming| naming.is_code()) {
            naming.look_for_codes(&emoji::known_support(), self.tone(cx));
        } else if let Some(naming) = &mut naming {
            // Until it is known who can read this, a name could be somebody's who can't.
            let readers = self.talk(cx).and_then(Conversation::readers);
            naming.look(&self.names(Some(readers.unwrap_or_default()), cx));
        }
        let open = naming.as_ref().is_some_and(Naming::is_open);
        self.composer.lend_arrows(open, cx);
        self.naming = naming;
    }

    /// Puts one of the names in the text.
    fn take_name(&mut self, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.value(cx);
        let fill = self.naming.as_ref().and_then(|it| it.fill(&text, at));
        let Some((range, name)) = fill else { return };
        self.composer.replace(range, &name, w, cx);
        if let Some((emoji, _)) = self.naming.as_ref().and_then(|it| it.emoji(at)) {
            self.used(&emoji, cx);
        }
        // It can be the start of a longer name, and Enter should send now.
        self.naming = self.unfinished(cx);
        if let Some(naming) = &mut self.naming {
            naming.close();
        }
        self.typed(cx);
    }

    /// A key for the list of names. Any other is for the composer.
    fn naming_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        let Some(naming) = self.naming.as_mut().filter(|naming| naming.is_open()) else {
            return false;
        };
        if modifiers != Modifiers::default() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "down" => naming.step(true),
            "up" => naming.step(false),
            "enter" | "tab" if !event.is_held => {
                let chosen = naming.chosen;
                self.take_name(chosen, w, cx);
            }
            "escape" => {
                naming.close();
                self.composer.lend_arrows(false, cx);
            }
            _ => return false,
        }
        true
    }

    /// Once it is known who can read this, and someone is writing a name.
    fn know_everyone(&mut self, cx: &mut Context<Self>) {
        if !self.known.contains('@') {
            return;
        }
        let readers = self.talk(cx).and_then(Conversation::readers);
        let others = readers.filter(|readers| *readers != self.named.as_slice());
        if let Some(readers) = others.map(<[Id]>::to_vec) {
            self.named.clone_from(&readers);
            self.ask_for(readers, cx);
        }
    }

    // Changing a message.

    /// Every tab shows the same edits, the first one of this list at a time. After a restart
    /// they are there again.
    fn follow_edits(&mut self, cx: &mut Context<Self>) {
        let wanted = self.talk(cx).and_then(|talk| {
            let mut edits = talk.edits();
            let id = edits.find(|id| self.message(id, cx).is_some())?;
            let draft = talk.draft(&Slot::Edit(id.clone())).to_owned();
            Some((id.clone(), SharedString::from(draft)))
        });
        let Some((message, draft)) = wanted else {
            // This can run again before the next frame, which gives the keyboard back.
            if let Some(over) = self.editing.take() {
                self.ended = Some(over.field.focus_handle(cx));
            }
            return;
        };
        if let Some(editing) = &mut self.editing
            && editing.message == message
        {
            if editing.known != draft {
                editing.known = draft.clone();
                let field = editing.field.clone();
                field.set_value(draft, cx);
            }
            return;
        }
        let field = Field::text(self.id("edit"), "Edit message", 8, cx);
        field.set_value(draft.clone(), cx);
        let follows = field.observe(cx, |this: &mut Self, cx| this.edited(cx));
        self.editing = Some(Editing {
            message,
            field,
            known: draft,
            _follows: follows,
        });
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let text = editing.field.value(cx);
        if text == editing.known {
            return;
        }
        editing.known = text.clone();
        let slot = Slot::Edit(editing.message.clone());
        self.problem = None;
        self.with(cx, |talk, now| talk.typed(slot, text.to_string(), now));
        cx.notify();
    }

    fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.editing.as_ref().map(|editing| editing.message.clone()) else {
            return;
        };
        if let Some(editing) = &self.editing {
            editing.field.end_word(cx);
        }
        self.edited(cx);
        let mut problem = None;
        self.with(cx, |talk, now| match talk.save_edit(&message, now) {
            Ok(out) => out,
            Err(error) => {
                problem = Some(error);
                talk.tick(now)
            }
        });
        self.problem = problem.and_then(|error| match error {
            Unsendable::Empty => Some("Delete the message if nothing should be left of it.".into()),
            error => why(error),
        });
        cx.notify();
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(message) = self.editing.as_ref().map(|editing| editing.message.clone()) {
            self.with(cx, |talk, now| talk.cancel_edit(&message, now));
            self.follow_edits(cx);
            cx.notify();
        }
    }

    fn edit_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let writes = self.editing.as_ref().is_some_and(|editing| {
            editing.field.focus_handle(cx).is_focused(w) && !editing.field.is_composing(cx)
        });
        if !writes || stroke.modifiers != Modifiers::default() || event.is_held {
            return;
        }
        match stroke.key.as_str() {
            "enter" => self.save_edit(cx),
            "escape" => self.cancel_edit(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    // What to do with a message.

    fn actions(&self, message: &Message, cx: &App) -> Vec<(Action, SharedString)> {
        let Some(rights) = self.rights(cx) else {
            return vec![];
        };
        let is_choosing = |choice| {
            let now = self.choosing.as_ref();
            now.is_some_and(|(id, own)| *id == message.id && *own == choice)
        };
        let links = message.body.as_deref().map(body::links).unwrap_or_default();
        if is_choosing(Choice::Link) && !links.is_empty() {
            let open = |link: String| {
                let words = link.split_once("://").map_or(&*link, |(_, words)| words);
                let words: SharedString = words.chars().take(40).collect::<String>().into();
                (Action::Open(link), words)
            };
            return links.into_iter().map(open).collect();
        }
        if is_choosing(Choice::Emoji) && rights.react(message).is_ok() {
            let recent = self.people.read(cx).recent(self.number);
            let recent = recent.cloned().unwrap_or_default();
            let few = recent.quick(QUICK).into_iter().map(|(emoji, name)| {
                let (emoji, name) = (emoji.to_owned(), name.to_owned());
                let words = emoji.clone().into();
                (Action::React { emoji, name }, words)
            });
            return few.chain([(Action::Palette, "More".into())]).collect();
        }
        let mut all = vec![];
        let mut add = |allowed: bool, action, words: &'static str| {
            if allowed {
                all.push((action, words.into()));
            }
        };
        let in_channel = self.place == Place::Channel;
        let plain = message.system.is_none() && message.deleted_at.is_none();
        let writes = rights.send().is_ok();
        add(rights.react(message).is_ok(), Action::Choose, "React");
        let reacted = message.deleted_at.is_none() && !message.reactions.is_empty();
        add(reacted, Action::Reacted, "Who reacted");
        add(plain && writes, Action::Quote, "Quote");
        // Whoever can't reply can still read the replies.
        let thread = message.replies.is_some() || plain && rights.reply(message).is_ok();
        add(in_channel && thread, Action::Thread, "Thread");
        let says = message
            .body
            .as_ref()
            .is_some_and(|it| !it.trim().is_empty());
        match links.as_slice() {
            [] => {}
            [link] => add(plain, Action::Open(link.clone()), "Open link"),
            _ => add(plain, Action::Links, "Links"),
        }
        add(plain && says, Action::Copy, "Copy text");
        add(plain, Action::Link, "Copy link");
        let is_person = authors::kind(&message.author).is_none();
        add(is_person, Action::Author, "Profile");
        add(rights.edit(message).is_ok(), Action::Edit, "Edit");
        let pinned = message.pinned_at.is_some();
        let words = if pinned { "Unpin" } else { "Pin" };
        add(rights.pin(message).is_ok(), Action::Pin(!pinned), words);
        add(rights.delete(message).is_ok(), Action::Delete, "Delete");
        all
    }

    fn act(&mut self, message: Id, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        self.choosing = match action {
            Action::Choose => Some((message.clone(), Choice::Emoji)),
            Action::Links => Some((message.clone(), Choice::Link)),
            _ => None,
        };
        self.current = Some(message.clone());
        self.problem = None;
        match action {
            // The row keeps the keyboard, and Tab leads to the emoji or to the links.
            Action::Choose | Action::Links => self.target = Some(message),
            Action::Open(link) => {
                self.host.open_external(&link, cx);
                self.target = Some(message);
            }
            Action::Palette => self.open_palette(Some(message), w, cx),
            Action::React { emoji, .. } => {
                self.react(message.clone(), emoji, cx);
                self.target = Some(message);
            }
            Action::Reacted => {
                self.show_reacted(&message, cx);
                self.target = Some(message);
            }
            Action::Copy => {
                let body = self.message(&message, cx).and_then(|it| it.body.clone());
                if let Some(body) = body {
                    cx.write_to_clipboard(ClipboardItem::new_string(body));
                    let host = self.host.clone();
                    host.announce("Text copied", cx);
                }
                self.target = Some(message);
            }
            Action::Quote => {
                let slot = self.slot();
                self.with(cx, |talk, now| talk.quote(slot, Some(&message), now));
                w.focus(&self.composer.focus_handle(cx), cx);
            }
            Action::Thread => cx.emit(OpenThread(message)),
            Action::Link => {
                let route = route_to(&self.channel);
                let link = route.and_then(|to| self.host.link(&to, Some(message.as_str()), cx));
                if let Some(link) = link {
                    cx.write_to_clipboard(ClipboardItem::new_string(link.to_string()));
                    let host = self.host.clone();
                    host.announce("Link copied", cx);
                }
                self.target = Some(message);
            }
            Action::Author => {
                if let Some(author) = self.message(&message, cx).map(|it| it.author.clone()) {
                    self.open_person(&author, w, cx);
                }
            }
            Action::Edit => {
                self.with(cx, |talk, now| talk.start_edit(&message, now));
                self.follow_edits(cx);
                self.begins = true;
            }
            Action::Pin(pinned) => {
                self.with(cx, |talk, now| talk.pin(message.clone(), pinned, now));
                self.target = Some(message);
            }
            Action::Delete => self.ask_to_delete(message, w, cx),
        }
        cx.notify();
    }

    /// Adds one's own reaction, or takes it back.
    fn react(&mut self, message: Id, emoji: String, cx: &mut Context<Self>) {
        let mine = self.message(&message, cx).is_some_and(|message| {
            let mut reactions = message.reactions.iter();
            reactions.any(|one| one.emoji == emoji && one.mine)
        });
        if !mine {
            self.used(&emoji, cx);
        }
        self.with(cx, |talk, now| talk.react(message, emoji, !mine, now));
    }

    /// Shows who has reacted to a message, or hides that if it is there.
    fn show_reacted(&mut self, message: &Id, cx: &mut Context<Self>) {
        let shown = self.reacted.take();
        if shown.is_some_and(|shown| shown.message == *message) {
            return;
        }
        let Some(reactions) = self.message(message, cx).map(|it| it.reactions.clone()) else {
            return;
        };
        let first = reactions.iter().flat_map(|one| one.users.clone());
        self.ask_for(first.collect(), cx);
        let mut asks = vec![];
        for one in reactions {
            if one.users.len() >= one.count as usize {
                continue;
            }
            let Some(access) = self.host.account(cx) else {
                break;
            };
            let question = Reactors {
                message: message.clone(),
                emoji: one.emoji.clone(),
                after: None,
            };
            let answer = access.ask(&question, cx);
            asks.push(cx.spawn(async move |this, cx| {
                // Without an answer, the first few are still there.
                let Ok(page) = answer.await else { return };
                let _ = this.update(cx, |this, cx| {
                    this.ask_for(page.items.clone(), cx);
                    if let Some(shown) = &mut this.reacted {
                        shown.found.insert(one.emoji.clone(), (one, page.items));
                    }
                    cx.notify();
                });
            }));
        }
        self.reacted = Some(Reacted {
            message: message.clone(),
            found: BTreeMap::new(),
            _asks: asks,
        });
    }

    /// Who has chosen this emoji, as far as that is known.
    fn who(&self, shown: &Reacted, one: &Reaction, cx: &App) -> String {
        let found = shown.found.get(&one.emoji);
        // Others can have reacted since, or taken theirs back.
        let found = found.filter(|(before, _)| before == one);
        let users = found.map_or(&one.users, |(_, users)| users);
        let mut names: Vec<String> = users
            .iter()
            .enumerate()
            .map(|(at, user)| match &*self.name(user, cx) {
                "You" if at > 0 => "you".to_owned(),
                name => name.to_owned(),
            })
            .collect();
        let known = u32::try_from(users.len()).unwrap_or(u32::MAX);
        match one.count.saturating_sub(known) {
            0 => {}
            more => names.push(count(more, "other", "others")),
        }
        let last = names.pop().unwrap_or_default();
        if names.is_empty() {
            last
        } else {
            format!("{} and {last}", names.join(", "))
        }
    }

    fn ask_to_delete(&self, message: Id, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Delete")];
        let answer = w.prompt(
            PromptLevel::Warning,
            "Delete this message?",
            Some("It goes for everyone, and nobody can bring it back."),
            &answers,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| {
                    this.with(cx, |talk, now| talk.delete(message, now));
                });
            }
        })
        .detach();
    }

    /// Brings a message of this list into view, once it is there.
    pub(super) fn show(&mut self, message: &Id, cx: &mut Context<Self>) {
        let Some(at) = self.line(cx).and_then(|line| line.position(message)) else {
            return;
        };
        self.list.scroll_to(ListOffset {
            item_ix: at,
            offset_in_item: px(0.),
        });
        self.current = Some(message.clone());
        self.target = Some(message.clone());
        cx.notify();
    }

    /// Gives the keyboard back to a message that someone was at.
    pub(super) fn come_back(&mut self, message: Id, cx: &mut Context<Self>) {
        self.current = Some(message.clone());
        self.target = Some(message);
        cx.notify();
    }

    /// Goes to a message, wherever it is in the conversation.
    pub(super) fn go_to(&mut self, message: Id, cx: &mut Context<Self>) {
        self.moves = true;
        self.with(cx, |talk, now| talk.go_to(message, now));
    }

    /// Whom and what someone can name here. See [`nameable`].
    fn names(&self, readers: Option<&[Id]>, cx: &App) -> Names {
        let account = self.people.read(cx).accounts().account(self.number);
        let in_thread = self.place != Place::Channel;
        let rights = self.rights(cx);
        let everyone = rights.is_some_and(|rights| rights.mention_everyone(in_thread));
        account
            .map(|account| nameable(&account.lists, readers, everyone))
            .unwrap_or_default()
    }

    fn rights<'a>(&self, cx: &'a App) -> Option<Rights<'a>> {
        let account = self.people.read(cx).accounts().account(self.number)?;
        let now = aulora_account::now();
        Some(Rights {
            channel: account.lists.channel(&self.channel)?,
            user: &account.kept.user,
            timeout_until: account.lists.me().and_then(|me| me.timeout_until),
            now: account.server_time(now.ticks).unwrap_or(now.unix),
        })
    }

    /// Someone presses Send. A question about a file comes first.
    fn press_send(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (number, channel, slot) = (self.number, self.channel.clone(), self.slot());
        let pressed = self.people.update(cx, |people, cx| {
            people.press_send(number, &channel, &slot, cx)
        });
        match pressed {
            Pressed::Send => self.send(cx),
            Pressed::Asks(file) => self.ask(file, w, cx),
            Pressed::TakenBack => cx.notify(),
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        // Another tab can send it too.
        self.composer.end_word(cx);
        self.typed(cx);
        let (names, channel, number) = (self.names(None, cx), self.channel.clone(), self.number);
        let (slot, also) = (self.slot(), self.also);
        self.moves = true;
        let sent = self.people.update(cx, |people, cx| {
            people.send(number, &channel, &slot, also, &names, cx)
        });
        if sent.is_ok() {
            // It counts for one reply.
            self.also = false;
        }
        self.problem = sent.err().and_then(why);
        self.follow_draft(cx);
        cx.notify();
    }

    fn composer_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if !self.composer.focus_handle(cx).is_focused(w) || self.composer.is_composing(cx) {
            return;
        }
        if self.naming_key(event, w, cx)
            || self.end_code(event, w, cx)
            || self.paste_files(event, cx)
        {
            cx.stop_propagation();
            cx.notify();
        } else if stroke.key == "enter"
            && stroke.modifiers == Modifiers::default()
            && !event.is_held
        {
            self.press_send(w, cx);
            cx.stop_propagation();
        }
    }

    // Reading.

    /// Up and Down go from message to message, Home and End to the first and last one.
    fn list_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        if event.keystroke.key == "escape"
            && let Some(row) = self.rows.iter().find(|row| row.contains_focused(w, cx))
            && (self.choosing.is_some() || !row.is_focused(w))
        {
            // From what can be done with a message back to the message.
            w.focus(&row.clone(), cx);
            self.choosing = None;
            cx.stop_propagation();
            return cx.notify();
        }
        let at = self.rows.iter().position(|row| row.is_focused(w));
        let (Some(at), true) = (at, modifiers == Modifiers::default()) else {
            return;
        };
        let last = self.rows.len() - 1;
        let next = match event.keystroke.key.as_str() {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        if next == last {
            self.list.scroll_to_end();
        } else {
            self.list.scroll_to_reveal_item(next);
        }
        let row = self.line(cx).and_then(|line| line.row(next));
        self.current = row.map(|row| row.message.id.clone());
        self.choosing = None;
        w.focus(&self.rows[next], cx);
        cx.stop_propagation();
        cx.notify();
    }

    /// After a layout: what someone can read now, and whether more is needed.
    fn look(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(line) = self.line(cx) else { return };
        let (older, newer) = (line.has_older(), line.has_newer());
        let count = self.rows.len();
        let top = self.list.logical_scroll_top().item_ix;
        let bottom = self.list.viewport_bounds().bottom() + px(1.);
        let mut end = None;
        for at in top..count {
            match self.list.bounds_for_item(at) {
                Some(row) if row.bottom() <= bottom => end = Some(at),
                _ => break,
            }
        }
        // Following the end, the top isn't an index of a row.
        let end = end.or_else(|| (top >= count).then(|| count.checked_sub(1)).flatten());
        let seq = end.and_then(|at| Some(line.row(at)?.message.seq));
        self.look_at_pictures(cx);
        self.show_faces(cx);
        let looks = w.is_window_active() && self.host.is_shown(cx);
        let sight = looks.then_some(seq);
        let (above, below) = (
            older && top.min(count) < NEAR,
            newer && end.is_none_or(|end| end + NEAR >= count),
        );
        let tried = self.paged.get();
        let tried = tried.is_some_and(|(rows, at)| rows == count && at.elapsed() < AGAIN);
        let (above, below) = (above && !tried, below && !tried);
        if above || below {
            self.paged.set(Some((count, Instant::now())));
        }
        if self.looked.replace(sight) == sight && !above && !below {
            return;
        }
        let (view, place) = (self.view, self.place.clone());
        self.with(cx, |talk, now| match sight {
            Some(last) => talk.look(view, place, last, now),
            None => talk.hide(view, now),
        });
        let place = self.place.clone();
        if above {
            self.with(cx, |talk, now| talk.near_start(&place, now));
        }
        if below {
            self.with(cx, |talk, now| talk.near_end(&place, now));
        }
    }

    /// The tab is behind another one now, and isn't drawn. What arrives meanwhile is new to
    /// whoever comes back.
    pub(super) fn look_away(&mut self, cx: &mut Context<Self>) {
        if self.looked.take().is_none() {
            return;
        }
        let (people, number) = (self.people.clone(), self.number);
        let (channel, view) = (self.channel.clone(), self.view);
        cx.defer(move |cx| {
            people.update(cx, |people, cx| {
                people.with(number, &channel, cx, |talk, now| talk.hide(view, now));
            });
        });
    }

    fn newest(&mut self, cx: &mut Context<Self>) {
        self.moves = true;
        let place = self.place.clone();
        self.with(cx, |talk, now| talk.newest(&place, now));
    }

    fn first_unread(&mut self, cx: &mut Context<Self>) {
        self.moves = true;
        self.with(cx, Conversation::first_unread);
    }

    /// The one message that Tab leads to: where someone was last, or else the newest in view.
    fn find_stop(&self, cx: &App) -> Option<usize> {
        let seen = self.list.in_view();
        let line = self.line(cx)?;
        let current = self.current.as_ref().and_then(|id| line.position(id));
        let current = current.filter(|at| seen.contains(at));
        current.or_else(|| {
            let last = self.rows.len().checked_sub(1)?;
            Some(seen.end.checked_sub(1).unwrap_or(last).min(last))
        })
    }

    // Drawing.

    fn named_in(&self, message: &Message, cx: &App) -> Names {
        let account = self.people.read(cx).accounts().account(self.number);
        account
            .map(|account| named(&account.lists, &message.mentions))
            .unwrap_or_default()
    }

    fn local(&self, at: i64) -> (Date, SharedString) {
        local(at, &self.zone)
    }

    fn row(&self, at: usize, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let Some(line) = self.line(cx) else {
            return div().into_any_element();
        };
        let (Some(row), Some(focus)) = (line.row(at), self.rows.get(at)) else {
            return div().into_any_element();
        };
        let Row {
            message,
            joined,
            fresh,
            ..
        } = row;
        let (day, time) = self.local(message.at);
        let before = at.checked_sub(1).and_then(|before| line.row(before));
        let new_day = before.is_none_or(|before| self.local(before.message.at).0 != day);
        let today = self.local(aulora_account::now().unix).0;
        let name = self.name(&message.author, cx);
        let (text, plain) = self.body_of(message, &name, cx);
        let joined = joined && !new_day && !fresh && message.system.is_none();
        let quote = message.reply_to.as_ref().map(|quote| {
            let author = self.name(&quote.author, cx);
            let words = quote
                .excerpt
                .as_deref()
                .unwrap_or("This message was deleted.");
            SharedString::from(format!("{author}: {words}"))
        });
        let machine = authors::kind(&message.author).map(authors::Kind::label);
        let known = self.faces.as_ref().map(|(known, _)| known.read(cx));
        let color = known.and_then(|known| known.color(&message.author, colors, cx));
        let mut spoken = match machine {
            Some(machine) => format!("{name}, {machine}, {time}. {plain}"),
            None => format!("{name}, {time}. {plain}"),
        };
        if let Some(quote) = &quote {
            spoken += &format!(". In reply to {quote}");
        }
        if let Some(extras) = extras(message) {
            spoken += &format!(". {extras}");
        }
        spoken += &self.spoken_files(message, cx);
        if let Some(linked) = self.linked.spoken(message, cx) {
            spoken += &format!(". {linked}");
        }
        let id = self.id(&format!("row.{}", message.id));
        // Its buttons are only there for whoever is at it, so that Tab doesn't have to pass
        // all of a long conversation.
        let here = focus.contains_focused(w, cx);
        let pointed = self.pointed.as_ref() == Some(&message.id);
        let bar = (here || pointed).then(|| self.bar(message, cx));
        let below = self.below(message, here, cx);
        let focus = focus.clone().tab_stop(here || self.stop.get() == Some(at));
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .when(!joined, |x| {
                x.child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .when_some(color, |x, color| x.text_color(color))
                                .child(name.clone()),
                        )
                        .children(machine.map(|machine| {
                            div()
                                .px_1()
                                .rounded(kit::space(1))
                                .bg(kit::color(colors.surface_3))
                                .text_size(kit::small())
                                .child(machine)
                        }))
                        .child(
                            div()
                                .text_size(kit::small())
                                .text_color(kit::color(colors.text_muted))
                                .child(time),
                        ),
                )
            })
            .children(quote.map(|quote| {
                div()
                    .border_l_2()
                    .border_color(kit::color(colors.control))
                    .pl_2()
                    .truncate()
                    .text_size(kit::small())
                    .text_color(kit::color(colors.text_muted))
                    .child(quote)
            }))
            .child(text)
            .children(self.files(message, here, cx))
            .children(self.linked.draw(&self.host, message, here, cx))
            .children(below)
            .children(self.reacted_lines(message, cx));
        let side = if joined {
            div().flex_none().w(kit::space(9))
        } else {
            self.face(message, &name, cx)
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .when(new_day, |x| {
                let id = self.id(&format!("day.{}", message.id));
                x.child(rule(colors, id, day_name(day, today), false))
            })
            .when(fresh, |x| {
                let id = self.id(&format!("new.{}", message.id));
                x.child(rule(colors, id, "New messages".into(), true))
            })
            .child(
                kit::item(colors, id, spoken, &focus)
                    .relative()
                    .on_hover(cx.listener({
                        let own = message.id.clone();
                        move |this, over: &bool, _, cx| {
                            if *over {
                                this.pointed = Some(own.clone());
                            } else if this.pointed.as_ref() == Some(&own) {
                                this.pointed = None;
                            }
                            cx.notify();
                        }
                    }))
                    .flex()
                    .items_start()
                    .gap_3()
                    .w_full()
                    .px_6()
                    .py_1()
                    .when(!joined, |x| x.mt_2())
                    .when(message.mentions_me, |x| {
                        x.bg(kit::color(colors.accent_soft))
                    })
                    .when(focus.is_focused(w), |x| x.bg(kit::color(colors.surface_1)))
                    .child(side)
                    .child(content)
                    .children(bar),
            )
            .into_any_element()
    }

    /// The picture of whoever wrote it. A click opens the page about them, which is also among
    /// the buttons of the message.
    fn face(&self, message: &Message, name: &str, cx: &Context<Self>) -> Div {
        let face = match &self.faces {
            Some((known, _)) => known.read(cx).face(&message.author, 9),
            None => kit::face(self.host.colors(cx), name, 9).into_any_element(),
        };
        let author = message.author.clone();
        div()
            .flex_none()
            .child(face)
            .when(authors::kind(&author).is_none(), |x| {
                // Mouse only: "Profile" is among the buttons of the message.
                x.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, w, cx| this.open_person(&author, w, cx)),
                )
            })
    }

    fn open_person(&self, user: &Id, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(route) = aulora_desktop_people::person(user) {
            self.host.open(&route, OpenIn::OtherPane, w, cx);
        }
    }

    /// What can be done with a message, over its upper right corner.
    fn bar(&self, message: &Message, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let buttons = self.actions(message, cx).into_iter().enumerate();
        let buttons = buttons.map(|(at, (action, words))| {
            let id = self.id(&format!("act.{}.{at}", message.id));
            let own = message.id.clone();
            let spoken: SharedString = match &action {
                Action::React { name, .. } => name.clone().into(),
                Action::Palette => "More emojis".into(),
                Action::Choose => "React with an emoji".into(),
                Action::Reacted => "Show who reacted".into(),
                Action::Links => "Show the links in this message".into(),
                Action::Open(link) => format!("Open {link}").into(),
                Action::Quote => "Quote in a reply".into(),
                Action::Thread => "Open the thread".into(),
                Action::Copy => "Copy the text of this message".into(),
                Action::Link => "Copy the link to this message".into(),
                Action::Author => "Open the profile of the author".into(),
                _ => format!("{words} message").into(),
            };
            kit::button(colors, id, words, Kind::Other, true)
                .aria_label(spoken)
                .on_click(
                    cx.listener(move |this, _, w, cx| this.act(own.clone(), action.clone(), w, cx)),
                )
        });
        div()
            .absolute()
            .top_0()
            .right_6()
            .flex()
            .gap_1()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_2))
            .children(buttons.collect::<Vec<_>>())
    }

    /// Reactions and replies, each a button.
    fn below(&self, message: &Message, here: bool, cx: &Context<Self>) -> Option<Div> {
        if message.deleted_at.is_some() {
            return None;
        }
        let colors = self.host.colors(cx);
        let reacts = self.rights(cx).is_some_and(|it| it.react(message).is_ok());
        let reactions = message.reactions.iter().enumerate().map(|(at, one)| {
            let id = self.id(&format!("reaction.{}.{at}", message.id));
            let words = format!("{} {}", one.emoji, one.count);
            let said = format!("{} {}", spoken(&one.emoji), one.count);
            let own = if one.mine { ", with yours" } else { "" };
            let (message, emoji) = (message.id.clone(), one.emoji.clone());
            kit::button(colors, id, words, Kind::Other, reacts)
                .aria_label(format!("{said}{own}"))
                .tab_stop(here)
                .when(one.mine, |x| x.border_color(kit::color(colors.accent)))
                .when(reacts, |x| {
                    x.on_click(cx.listener(move |this, _, _, cx| {
                        this.react(message.clone(), emoji.clone(), cx);
                    }))
                })
        });
        let reactions: Vec<Stateful<Div>> = reactions.collect();
        let replies = message.replies.as_ref().map(|replies| {
            let id = self.id(&format!("replies.{}", message.id));
            let root = message.id.clone();
            kit::button(
                colors,
                id,
                count(replies.count, "reply", "replies"),
                Kind::Quiet,
                true,
            )
            .tab_stop(here)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenThread(root.clone()))))
        });
        let nothing = reactions.is_empty() && replies.is_none();
        (!nothing).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pt_1()
                .children(reactions)
                .children(replies)
        })
    }

    /// A line for each emoji with who has chosen it.
    fn reacted_lines(&self, message: &Message, cx: &App) -> Vec<Div> {
        let shown = self.reacted.as_ref();
        let Some(shown) = shown.filter(|shown| shown.message == message.id) else {
            return vec![];
        };
        if message.deleted_at.is_some() {
            return vec![];
        }
        let colors = self.host.colors(cx);
        let lines = message.reactions.iter().enumerate().map(|(at, one)| {
            let id = self.id(&format!("reacted.{}.{at}", message.id));
            let words = format!("{} {}", one.emoji, self.who(shown, one, cx));
            kit::note(colors, id, words).pt_1()
        });
        lines.collect()
    }

    /// What a message says, drawn and in plain words.
    fn body_of(&self, message: &Message, name: &str, cx: &App) -> (AnyElement, String) {
        let colors = self.host.colors(cx);
        let muted = |words: &str| {
            let drawn = div().text_color(kit::color(colors.text_muted));
            (
                drawn.child(words.to_owned()).into_any_element(),
                words.to_owned(),
            )
        };
        if message.deleted_at.is_some() {
            return muted("This message was deleted.");
        }
        if let Some(system) = &message.system {
            return match lines::happened(system) {
                Some(what) => muted(&format!("{name} {what}.")),
                // Another feature's, which this version doesn't know.
                None => muted("Something happened here that this version can’t show."),
            };
        }
        let Some(body) = &message.body else {
            return muted("The server can’t open this message any more.");
        };
        if body.trim().is_empty() && !message.attachments.is_empty() {
            // Files need no words.
            return (div().into_any_element(), String::new());
        }
        let Shown { drawn, plain } = body::show(
            self.id(&format!("body.{}", message.id)),
            body,
            &self.named_in(message, cx),
            colors,
            &self.host,
        );
        let edited = message.edited_at.is_some();
        let drawn = div()
            .child(drawn)
            .when(edited, |x| x.child(kit::muted(colors, "edited")));
        let plain = if edited {
            format!("{plain}, edited")
        } else {
            plain
        };
        (drawn.into_any_element(), plain)
    }

    /// What the server hasn't confirmed, below the messages.
    fn waiting(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let Some(talk) = self.talk(cx) else {
            return vec![];
        };
        let one = |unsent: &Unsent| {
            let id = |name: &str| self.id(&format!("{name}.{}", unsent.id));
            let status = match &unsent.failed {
                Some(why) => why.clone(),
                None => "Sending…".to_owned(),
            };
            let (again, away) = (unsent.id.clone(), unsent.id.clone());
            // Text alone says nothing to screen readers.
            div()
                .id(id("waits"))
                .role(Role::Group)
                .aria_label(format!("Not sent yet: {}", unsent.message.body))
                .flex()
                .flex_col()
                .w_full()
                .px_6()
                .py_1()
                .child(kit::text(unsent.message.body.clone()))
                .children(self.waits_for(&unsent.id, cx))
                .child(kit::status(
                    colors,
                    id("unsent"),
                    status,
                    unsent.failed.is_some(),
                ))
                .when(unsent.failed.is_some(), |x| {
                    x.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                kit::button(
                                    colors,
                                    self.id("retry"),
                                    "Try again",
                                    Kind::Other,
                                    true,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let (number, id) = (this.number, again.clone());
                                        this.people.update(cx, |people, cx| {
                                            people.retry(number, id, cx);
                                        });
                                    },
                                )),
                            )
                            .child(
                                kit::button(
                                    colors,
                                    self.id("discard"),
                                    "Discard",
                                    Kind::Other,
                                    true,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let (number, id) = (this.number, away.clone());
                                        this.people.update(cx, |people, cx| {
                                            people.discard(number, id, cx);
                                        });
                                    },
                                )),
                            ),
                    )
                })
        };
        talk.unsent(&self.place).map(one).collect()
    }

    fn typists(&self, cx: &App) -> Option<String> {
        let talk = self.talk(cx)?;
        let now = aulora_account::now();
        let account = self.people.read(cx).accounts().account(self.number)?;
        let clock = aulora_conversation::Now {
            ticks: now.ticks,
            server: account.server_time(now.ticks).unwrap_or(now.unix),
        };
        let names = talk.typing(&self.place, clock);
        let names: Vec<_> = names
            .iter()
            .map(|user| self.name(user, cx).into())
            .collect();
        typing::line(&names)
    }
}

fn count(count: u32, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Reactions and replies, in words for screen readers.
fn extras(message: &Message) -> Option<String> {
    if message.deleted_at.is_some() {
        return None;
    }
    let reactions = message.reactions.iter();
    let mut parts: Vec<_> = reactions
        .map(|one| format!("{} {}", spoken(&one.emoji), one.count))
        .collect();
    let replies = message.replies.iter();
    parts.extend(replies.map(|replies| count(replies.count, "reply", "replies")));
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// A line across the list with words in it.
fn rule(
    colors: &'static aulora_tokens::Palette,
    id: SharedString,
    words: String,
    new: bool,
) -> Div {
    let color = kit::color(if new { colors.accent } else { colors.border });
    let line = || div().flex_1().h(px(1.)).bg(color);
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_6()
        .py_2()
        .child(line())
        .child(
            div()
                .text_size(kit::small())
                .text_color(kit::color(if new {
                    colors.accent_text
                } else {
                    colors.text_muted
                }))
                .child(gpui::Text::new(id.into(), words.into())),
        )
        .child(line())
}

impl Focusable for Lane {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.composer.focus_handle(cx)
    }
}

impl Render for Lane {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        // Codes leave out what this computer can't draw.
        emoji::support(w);
        cx.on_next_frame(w, |this, w, cx| this.look(w, cx));
        self.stop.set(self.find_stop(cx));
        if let Some(target) = self.target.take() {
            let at = self.line(cx).and_then(|line| line.position(&target));
            if let Some(row) = at.and_then(|at| self.rows.get(at)) {
                w.focus(&row.clone(), cx);
            }
        }
        if std::mem::take(&mut self.begins)
            && let Some(editing) = &self.editing
        {
            w.focus(&editing.field.focus_handle(cx), cx);
        }
        if self.ended.take().is_some_and(|field| field.is_focused(w)) {
            w.focus(&self.composer.focus_handle(cx), cx);
        }
        // This one stays for as long as it is so, whatever someone types.
        let trouble = self.people.read(cx).trouble(self.number);
        let trouble = trouble.map(|why| ("trouble", SharedString::from(why)));
        let problem = self.problem.clone().map(|problem| ("problem", problem));
        let mut problems: Vec<_> = trouble.into_iter().chain(problem).collect();
        problems.dedup_by(|one, other| one.1 == other.1);
        let missing = self.is_missing(cx);
        let line = self.line(cx);
        let loaded = line.is_some_and(Line::is_loaded);
        let empty = loaded && self.rows.is_empty();
        let more = line.is_some_and(Line::has_newer);
        let unread_above = line.is_some_and(Line::unread_before);
        let away = more || self.list.is_scrolled_to_end() == Some(false);
        let refused = self.refusal(cx);
        let view = cx.entity().downgrade();
        let rows = list(self.list.clone(), move |at, w, cx| {
            let row = view.update(cx, |this, cx| this.row(at, w, cx));
            row.unwrap_or_else(|_| div().into_any_element())
        });
        let messages = div()
            .id(self.id("messages"))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_key_down(cx.listener(Self::list_key))
            .child(rows.size_full())
            .when(!loaded, |x| {
                let words = if missing {
                    "This conversation isn’t on this computer. It opens once you’re connected."
                } else {
                    "Loading…"
                };
                let words = kit::status(colors, self.id("loading"), words, false);
                x.child(words.absolute().top_0().p_6())
            })
            .when(empty, |x| {
                x.child(
                    kit::paragraph(
                        self.id("empty"),
                        match self.place {
                            Place::Channel => "Nobody has written here yet.",
                            Place::Thread(_) => "Nobody has replied yet.",
                        },
                    )
                    .absolute()
                    .top_0()
                    .p_6(),
                )
            })
            .when(unread_above, |x| {
                let words = "First unread message";
                let button = kit::button(colors, self.id("unread"), words, Kind::Other, true)
                    .on_click(cx.listener(|this, _, _, cx| this.first_unread(cx)));
                x.child(div().absolute().top_2().right_6().child(button))
            })
            .when(away && loaded && !empty, |x| {
                x.child(
                    div().absolute().bottom_2().right_6().child(
                        kit::button(
                            colors,
                            self.id("newest"),
                            "Newest messages",
                            Kind::Other,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.newest(cx))),
                    ),
                )
            });
        let writes = self.composer.focus_handle(cx).is_focused(w);
        let naming = self.naming.as_ref().filter(|_| writes);
        let choice = naming.map(Naming::spoken).unwrap_or_default();
        let writing = match refused {
            // It takes the place of the field, also for the keyboard. Otherwise nothing would
            // have it in a conversation that somebody may only read.
            Some(refusal) => div()
                .id(self.id("refusal"))
                .role(Role::Group)
                .aria_label(refusal)
                .track_focus(&self.composer.focus_handle(cx))
                .w_full()
                .px_6()
                .py_3()
                .focus_visible(|x| x.bg(kit::color(colors.surface_2)))
                .child(kit::text(refusal))
                .into_any_element(),
            None => div()
                .id(self.id("writing"))
                .w_full()
                .px_6()
                .pb_4()
                .on_key_down(cx.listener(Self::composer_key))
                .children(self.quoting(cx))
                .children(self.adding(cx))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .relative()
                                .child(self.composer.show_bare(colors, w, cx))
                                .children(self.name_list(w, cx)),
                        )
                        .child(self.emoji_button(cx))
                        .children(self.attach_button(cx)),
                )
                .children(self.also_button(cx))
                .into_any_element(),
        };
        div()
            .id(self.id("lane"))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(kit::color(colors.chat))
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.bg(kit::color(colors.accent_soft))
            })
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.drop_files(files, cx)))
            .child(messages)
            .children(self.waiting(cx))
            .children(problems.into_iter().map(|(name, problem)| {
                div()
                    .px_6()
                    .py_1()
                    .child(kit::status(colors, self.id(name), problem, true))
            }))
            .children(self.edit_panel(w, cx))
            .child(
                div().h(kit::space(5)).flex_none().px_6().children(
                    self.typists(cx)
                        .map(|line| kit::note(colors, self.id("typists"), line)),
                ),
            )
            .child(writing)
            .child(kit::spoken(self.id("spoken"), self.spoken.clone()))
            .child(kit::spoken(self.id("naming"), choice))
            .children(self.palette.as_ref().map(|choosing| {
                let place = div().absolute().right_6().bottom(kit::space(18));
                place.child(choosing.palette.clone())
            }))
    }
}

impl Lane {
    /// Why someone can't write here.
    fn refusal(&self, cx: &App) -> Option<&'static str> {
        let rights = self.rights(cx)?;
        let allowed = match &self.place {
            Place::Channel => rights.send(),
            Place::Thread(root) => {
                let root = self.talk(cx)?.thread(root)?.root.as_ref()?;
                rights.reply(root)
            }
        };
        allowed.err().map(aulora_client_chat::Refusal::message)
    }

    /// Whom or what the composer can name, above it.
    fn name_list(&self, w: &Window, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let naming = self.naming.as_ref().filter(|naming| naming.is_open())?;
        if !self.composer.focus_handle(cx).is_focused(w) {
            return None;
        }
        let each = naming.found.iter().enumerate();
        let each = each.map(|(at, offer)| {
            let id = self.id(&format!("name.{at}"));
            // Mouse only: whoever writes stays in the composer, and its arrow keys choose.
            kit::choice(
                colors,
                id,
                offer.name.clone(),
                offer.kind.clone(),
                at == naming.chosen,
            )
            .on_click(cx.listener(move |this, _, w, cx| this.take_name(at, w, cx)))
        });
        let each: Vec<_> = each.collect();
        let title = if naming.is_code() { "Emojis" } else { "Names" };
        Some(kit::choices(colors, self.id("names"), title).children(each))
    }

    /// Whether a reply goes to the channel, too. Only in a thread.
    fn also_button(&self, cx: &Context<Self>) -> Option<Div> {
        if self.place == Place::Channel {
            return None;
        }
        let account = self.people.read(cx).accounts().account(self.number)?;
        let direct = account.lists.channel(&self.channel)?.kind.is_direct();
        let words = if direct {
            "Also send to the conversation"
        } else {
            "Also send to the channel"
        };
        let (drawn, kind) = if self.also {
            (format!("✓ {words}"), Kind::Main)
        } else {
            (words.to_owned(), Kind::Other)
        };
        let colors = self.host.colors(cx);
        let button = kit::button(colors, self.id("also"), drawn, kind, true)
            .role(Role::CheckBox)
            .aria_label(words)
            .aria_toggled(self.also.into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.also = !this.also;
                cx.notify();
            }));
        Some(div().flex().pt_2().child(button))
    }

    fn emoji_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        kit::button(colors, self.id("emoji"), "Emoji", Kind::Other, true)
            .aria_label("Add an emoji")
            .on_click(cx.listener(|this, _, w, cx| this.open_palette(None, w, cx)))
    }

    /// The message that the next one replies to, above the composer.
    fn quoting(&self, cx: &Context<Self>) -> Option<Div> {
        let colors = self.host.colors(cx);
        let (talk, slot) = (self.talk(cx)?, self.slot());
        let words: SharedString = match talk.quoted(&slot) {
            Some(message) => format!("Replying to {}", self.name(&message.author, cx)).into(),
            // From before a restart. The message itself is on its way.
            None if talk.awaits_quote(&slot) => "Replying to a message".into(),
            None => return None,
        };
        let cancel = kit::button(colors, self.id("unquote"), "Cancel", Kind::Quiet, true)
            .aria_label("Cancel the reply")
            .on_click(cx.listener(|this, _, w, cx| {
                let slot = this.slot();
                this.with(cx, |talk, now| talk.quote(slot, None, now));
                w.focus(&this.composer.focus_handle(cx), cx);
            }));
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .pb_1()
                .child(kit::note(colors, self.id("quoting"), words).truncate())
                .child(cancel),
        )
    }

    fn edit_panel(&self, w: &Window, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let colors = self.host.colors(cx);
        let editing = self.editing.as_ref()?;
        let button = |name: &str, words: &'static str, kind| {
            kit::button(colors, self.id(name), words, kind, true)
        };
        Some(
            div()
                .id(self.id("editing"))
                .flex()
                .flex_col()
                .gap_2()
                .w_full()
                .px_6()
                .py_2()
                .border_t_1()
                .border_color(kit::color(colors.border))
                .on_key_down(cx.listener(Self::edit_key))
                .child(editing.field.show(colors, w, cx))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("save", "Save", Kind::Main)
                                .on_click(cx.listener(|this, _, _, cx| this.save_edit(cx))),
                        )
                        .child(
                            button("cancel-edit", "Cancel", Kind::Other)
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_edit(cx))),
                        ),
                ),
        )
    }
}
