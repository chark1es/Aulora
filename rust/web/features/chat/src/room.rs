//! One open channel or conversation: its stream, its messages, who is typing
//! and what was read. It lives as long as its view.
use crate::{
    correct::Text, counts::counts, line::Line, linked, parcel::Parcels, search, shelf, when,
};
use aulora_api::{
    Id,
    access::{Channel, Permission},
    chat::{
        Anchor, ChannelSnapshot, Locate, MAX_MESSAGES, MarkRead, Message, MessagesById, SeeThread,
        Typing, Typist, UnreadCounts, Window,
    },
    read,
};
use aulora_client_chat::{Rights, Typists};
use aulora_web_client::{Link, StreamUpdate, Subscription};
use aulora_web_shell::{Route, Shell, again};
use aulora_web_workspace::{chat_stream, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::Cell, collections::BTreeSet, time::Duration};
use web_sys::VisibilityState;

/// Reading for this long counts. Scrolling past doesn't.
const READING: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub struct Room {
    pub shell: Shell,
    id: StoredValue<Id>,
    pub main: Line,
    /// Whether this view is the one on screen.
    visible: Signal<bool>,
    /// The replies that are open beside it. The thread's own view puts them
    /// here, and its first message.
    pub thread: RwSignal<Option<Line>>,
    pub root: RwSignal<Option<Message>>,
    /// An event has brought that message since the thread was asked for.
    pub root_heard: StoredValue<bool>,
    /// Grows when a snapshot has taken the place of missed events. Those of the
    /// thread are missing then too.
    pub renewed: RwSignal<u32>,
    /// A reply that a link leads to, for that view.
    pub target: StoredValue<Option<Message>>,
    /// The message to go to once everything is here.
    wanted: StoredValue<Option<Wanted>>,
    /// Messages that others quote, while they are looked up. One that an event brings meanwhile
    /// is newer than the answer, and isn't among them any more.
    quoted: StoredValue<BTreeSet<Id>>,
    /// Up to where this account has read. `None` until that is known: messages
    /// from this browser can be on screen before the server says it.
    read: RwSignal<Option<i64>>,
    /// The stream has caught up. What came before that was missed, and didn't
    /// arrive while someone was reading.
    caught_up: StoredValue<bool>,
    /// It did so at least once.
    was_ready: StoredValue<bool>,
    typists: RwSignal<Typists>,
    /// Moves on when someone stops typing without saying so.
    clock: RwSignal<i64>,
    /// The server can't serve the channel now, so newer messages may exist.
    pub behind: RwSignal<bool>,
    /// Access ended while this was open.
    pub closed: RwSignal<bool>,
    subscription: StoredValue<Option<Subscription>, LocalStorage>,
    /// Messages that wait for their files.
    pub parcels: Parcels,
    /// Grows with each message that is new or changed.
    heard: RwSignal<u32>,
}

/// A message that somebody wants to go to.
#[derive(Clone)]
struct Wanted {
    message: Id,
    /// Where they were then. Whoever has left that isn't taken back.
    from: Option<Route>,
    /// It is in view already, or on its way there. Only a snapshot changes that.
    is_done: bool,
}

thread_local! {
    static SHOWN: Cell<Option<RwSignal<bool>>> = const { Cell::new(None) };
}

pub(crate) fn begin() {
    let visible = || document().visibility_state() == VisibilityState::Visible;
    let shown = RwSignal::new(visible());
    SHOWN.set(Some(shown));
    // As long as the page.
    let _ = window_event_listener_untyped("visibilitychange", move |_| shown.set(visible()));
}

/// Whether anyone can see the page at all.
pub(crate) fn page_shown() -> RwSignal<bool> {
    SHOWN.get().expect("begin ran first")
}

impl Room {
    pub fn new(shell: Shell, id: Id, visible: Signal<bool>) -> Self {
        let room = Self {
            shell,
            id: StoredValue::new(id.clone()),
            main: Line::new(shell, id, None),
            visible,
            thread: RwSignal::new(None),
            root: RwSignal::new(None),
            root_heard: StoredValue::new(false),
            renewed: RwSignal::new(0),
            target: StoredValue::new(None),
            wanted: StoredValue::new(None),
            quoted: StoredValue::new(BTreeSet::new()),
            read: RwSignal::new(None),
            caught_up: StoredValue::new(false),
            was_ready: StoredValue::new(false),
            typists: RwSignal::new(Typists::default()),
            clock: RwSignal::new(0),
            behind: RwSignal::new(false),
            closed: RwSignal::new(false),
            subscription: StoredValue::new_local(None),
            parcels: Parcels::new(),
            heard: RwSignal::new(0),
        };
        room.start();
        room.watch();
        room.recall();
        room.read_along();
        on_cleanup(move || {
            room.subscription.try_set_value(None);
        });
        room
    }

    pub fn id(&self) -> Id {
        self.id.get_value()
    }

    pub fn channel(&self) -> Option<Channel> {
        self.id.with_value(|id| workspace().channel(id))
    }

    /// Asks the rules of `aulora-client-chat` about this moment. Tracks the
    /// channel and the reader's own standing. `None` without a channel.
    pub fn rights<T>(&self, ask: impl FnOnce(Rights<'_>) -> T) -> Option<T> {
        let channel = self.channel()?;
        let me = workspace().me().get()?;
        Some(ask(Rights {
            channel: &channel,
            user: &me.user,
            timeout_until: me.timeout_until,
            now: when::now(),
        }))
    }

    fn start(&self) {
        let stream = self.id.with_value(chat_stream);
        let local = self.shell.local();
        let kept = local.and_then(|local| {
            let cursor = shelf::cursor(&local, &stream)?;
            Some((cursor, shelf::newest(&local, &stream)?))
        });
        let cursor = kept.map(|(cursor, window)| {
            let missing = shelf::missing_quotes(&window.messages);
            self.main.show(window);
            self.fill_quotes(missing);
            cursor
        });
        self.follow(cursor);
    }

    /// Follows the channel from this event on, or from a snapshot.
    fn follow(&self, cursor: Option<i64>) {
        let room = *self;
        let stream = self.id.with_value(chat_stream);
        let live = self.shell.live();
        let subscription = live.subscribe_from(&stream, cursor, move |update| room.hear(update));
        self.subscription.set_value(Some(subscription));
    }

    fn watch(&self) {
        let room = *self;
        let link = self.shell.link();
        Effect::new(move |_| {
            // What comes after a break was missed.
            if link.get() != Link::Online {
                room.caught_up.set_value(false);
            }
        });
        let readable = Memo::new(move |_| {
            let may = |own: Channel| {
                let has = |permission| own.permissions.has(permission);
                has(Permission::ViewChannel) && has(Permission::ReadHistory)
            };
            room.channel().is_some_and(may)
        });
        again(
            move || room.closed.get(),
            move || readable.get(),
            move || room.open_again(),
        );
    }

    /// Asks for the channel again. It stays closed until the server says otherwise.
    fn open_again(&self) {
        self.subscription.set_value(None);
        self.caught_up.set_value(false);
        self.was_ready.set_value(false);
        self.wanted.set_value(None);
        // Only a snapshot says it. The search can have stored something of the channel already.
        self.follow(None);
    }

    /// Finds out where this account left off, if the stream doesn't say it. It
    /// only does with a snapshot, and not when it goes on from a stored event.
    /// The counts also say how far it has read elsewhere since then.
    fn recall(&self) {
        let room = *self;
        let link = self.shell.link();
        let counted = Memo::new(move |_| counts().of(&room.id()).map(|one| one.read));
        Effect::new(move |_| {
            if let Some(read) = counted.get() {
                room.left_off(read);
                return;
            }
            if room.read.with(Option::is_some) {
                return;
            }
            let id = room.id();
            // Nobody counts what is unread in an archived channel.
            let archived = room.channel().is_some_and(|channel| channel.archived);
            if !archived || link.get() != Link::Online {
                return;
            }
            spawn_local(async move {
                let question = UnreadCounts { channels: vec![id] };
                let found = room.shell.http().ask(&question).await;
                let read = found.ok().and_then(|found| Some(found.first()?.read));
                if let Some(read) = read.filter(|_| room.main.alive()) {
                    room.left_off(read);
                }
            });
        });
    }

    /// This account has read up to here, on any device. The line stays where it
    /// is until someone comes back, as with what they read here.
    fn left_off(&self, read: i64) {
        match self.read.get_untracked() {
            None => {
                self.main.mark.set(Some(read));
                self.read.set(Some(read));
            }
            Some(before) if before < read => self.read.set(Some(read)),
            Some(_) => {}
        }
    }

    fn fill_quotes(&self, missing: Vec<Id>) {
        if missing.is_empty() {
            return;
        }
        let room = *self;
        self.quoted.set_value(missing.iter().cloned().collect());
        spawn_local(async move {
            for some in missing.chunks(MAX_MESSAGES) {
                let question = MessagesById {
                    messages: some.to_vec(),
                };
                let found = room.shell.http().ask(&question).await;
                if !room.main.alive() {
                    return;
                }
                let Ok(found) = found else { break };
                for message in &found {
                    let is_wanted = |quoted: &mut BTreeSet<Id>| quoted.remove(&message.id);
                    if room.quoted.try_update_value(is_wanted) == Some(true) {
                        room.main.receive(message);
                    }
                }
                // Nothing is wanted any more after a snapshot, which is newer.
                if room.quoted.with_value(BTreeSet::is_empty) {
                    break;
                }
            }
            room.quoted.update_value(BTreeSet::clear);
        });
    }

    fn hear(&self, update: &StreamUpdate) {
        // A listener can be called once more after its view is gone.
        if !self.main.alive() {
            return;
        }
        let stream = self.id.with_value(chat_stream);
        match update {
            StreamUpdate::Snapshot { head, data } => {
                let Some(found) = read::<ChannelSnapshot>(data) else {
                    return;
                };
                if self.closed.get_untracked() {
                    self.main.loaded.set(false);
                    self.closed.set(false);
                }
                if let Some(local) = self.shell.local() {
                    shelf::snapshot(&local, &stream, *head, &found);
                }
                for message in &found.window.messages {
                    search::index().heard(message);
                }
                let known = self.read.get_untracked();
                // What was read here can be on its way to the server.
                let read = known.map_or(found.read, |known| known.max(found.read));
                if known.is_none() || !self.main.loaded.get_untracked() {
                    self.main.mark.set(Some(read));
                }
                self.read.set(Some(read));
                self.quoted.update_value(BTreeSet::clear);
                self.main.show(found.window);
                self.heard.update(|n| *n = n.wrapping_add(1));
                self.wanted.update_value(|wanted| {
                    if let Some(wanted) = wanted {
                        wanted.is_done = false;
                    }
                });
                if self.was_ready.get_value() {
                    self.renewed.update(|n| *n = n.wrapping_add(1));
                }
            }
            StreamUpdate::Event {
                seq, kind, data, ..
            } => {
                let message = data
                    .as_ref()
                    .filter(|_| kind == "message")
                    .and_then(read::<Message>);
                if let Some(local) = self.shell.local() {
                    shelf::event(&local, &stream, *seq, message.as_ref());
                }
                if let Some(message) = message {
                    search::index().heard(&message);
                    self.quoted.update_value(|quoted| {
                        quoted.remove(&message.id);
                    });
                    self.receive(&message);
                }
                if let ("github", Some(data)) = (kind.as_str(), data)
                    && let Some(id) = data["message"].as_str().and_then(Id::new)
                {
                    linked::told(id);
                }
            }
            StreamUpdate::Signal { kind, data } if kind == "typing" => {
                if let Some(typist) = read::<Typist>(data) {
                    let now = self.shell.live().server_time();
                    self.typists.update(|t| t.received(typist, now));
                    self.watch_typists();
                }
            }
            StreamUpdate::Delayed => {
                self.behind.set(true);
                // The connection stays, but what comes next was missed too.
                self.caught_up.set_value(false);
            }
            StreamUpdate::Ready => {
                self.caught_up.set_value(true);
                self.was_ready.set_value(true);
                self.behind.set(false);
                if self.visible.get_untracked() {
                    self.go_on();
                }
            }
            StreamUpdate::Closed(_) => {
                self.closed.set(true);
                self.thread.set(None);
                self.main.show(Window {
                    messages: vec![],
                    older: false,
                    newer: false,
                });
            }
            _ => {}
        }
    }

    /// What a message says now, if it is here. Tracks.
    pub fn text(&self, message: &Id) -> Option<Text> {
        self.heard.track();
        let root = self.root.get().filter(|root| root.id == *message);
        let lines = [Some(self.main), self.thread.get()];
        let lines = lines.into_iter().flatten().filter(Line::alive);
        let found = lines.filter_map(|line| line.message(line.row_of(message)?));
        // A list that isn't up to date can have an older one.
        let newest = found
            .chain(root)
            .max_by_key(|found| (found.deleted_at.is_some(), found.revision()));
        newest.as_ref().and_then(Text::of)
    }

    /// Whether someone is reading here now.
    fn looking(&self) -> bool {
        self.visible.get_untracked() && page_shown().get_untracked()
    }

    fn receive(&self, message: &Message) {
        let read = self.read.get_untracked();
        let all_read = read.is_some_and(|read| self.main.last().is_none_or(|m| m.seq <= read));
        let own = self.shell.user().get_untracked().as_ref() == Some(&message.author);
        let here = self.caught_up.get_value() && self.looking();
        // On a narrow page a thread stands in front of its channel.
        let seen = here && self.main.rows.is_drawn();
        let new = self.main.receive(message);
        if new && all_read && seen {
            // The line shows where someone left off, not where they are.
            self.main.mark.set(Some(message.seq));
        }
        let mut is_heard = new && seen;
        if let Some(thread) = self.thread.get_untracked().filter(Line::alive) {
            let new = thread.receive(message);
            is_heard |= new && here && thread.rows.is_drawn();
            // Whoever replies, or is named in a reply, follows it from then on. The server does
            // that by itself, also if they had left it.
            if new && (own || message.mentions_me) {
                thread.follows(true);
            }
            if thread.thread().as_ref() == Some(&message.id) {
                self.root.set(Some(message.clone()));
                self.root_heard.set_value(true);
            }
        }
        self.heard.update(|n| *n = n.wrapping_add(1));
        self.typists.update(|t| t.wrote(&message.author));
        if is_heard && !own && message.system.is_none() {
            let (room, shell, author) = (*self, self.shell, message.author.clone());
            let text = message.body.clone().unwrap_or_default();
            spawn_local(async move {
                let name = workspace().name_soon(&author).await;
                // Someone else can be signed in by then.
                if room.main.alive() {
                    shell.say(format!("{name}: {text}"));
                }
            });
        }
    }

    // Typing.

    pub fn typing(&self, thread: Option<&Id>) -> Vec<Id> {
        self.clock.track();
        let now = self.shell.live().server_time();
        self.typists.with(|typists| typists.now(thread, now))
    }

    fn watch_typists(&self) {
        let now = self.shell.live().server_time();
        let next = self.typists.with_untracked(|t| t.next_change(now));
        let Some(next) = next else { return };
        let room = *self;
        let wait = u64::try_from(next - now).unwrap_or(0) + 50;
        set_timeout(
            move || {
                if room.main.alive() {
                    room.clock.update(|n| *n += 1);
                }
            },
            Duration::from_millis(wait),
        );
    }

    pub fn tell_typing(&self, thread: Option<Id>, typing: bool) {
        let signal = Typing { typing, thread };
        if let Ok(data) = serde_json::to_value(signal) {
            let stream = self.id.with_value(chat_stream);
            self.shell.live().signal(&stream, "typing", data);
        }
    }

    // Reading.

    /// Calls `read` with the place of the last message that has stayed in view
    /// in this list. Nobody reads what another view covers, or what is in a page
    /// in the background. When they come back, it counts from then on.
    pub fn when_read(&self, line: Line, may: Memo<bool>, read: impl Fn(i64) + Copy + 'static) {
        let room = *self;
        let seen = line.rows.seen();
        let (visible, shown) = (self.visible, page_shown());
        Effect::new(move |_| {
            line.loaded.track();
            let looking = visible.get() && shown.get() && may.get();
            let Some(row) = seen.get().filter(|_| looking) else {
                return;
            };
            set_timeout(
                move || {
                    let still = line.alive() && seen.get_untracked() == Some(row) && room.looking();
                    if still && let Some(message) = line.message(row) {
                        read(message.seq);
                    }
                },
                READING,
            );
        });
    }

    /// Moves the mark along with what stays on screen.
    fn read_along(&self) {
        let room = *self;
        let visible = self.visible;
        // Marking anything before this would lose the place for good.
        let known = Memo::new(move |_| room.read.with(Option::is_some));
        self.when_read(self.main, known, move |seq| room.mark_read(seq));
        // Coming back, the line stands over what arrived meanwhile.
        Effect::new(move |before: Option<bool>| {
            let now = visible.get();
            if now && before == Some(false) {
                room.main.mark.set(room.read.get_untracked());
                room.go_on();
            }
            now
        });
    }

    fn mark_read(&self, seq: i64) {
        if self.read.get_untracked().is_none_or(|read| seq <= read) {
            return;
        }
        self.read.set(Some(seq));
        let (channel, live) = (self.id(), self.shell.live());
        spawn_local(async move {
            // The next message that is read repeats it.
            let _ = live.run(&MarkRead { channel, seq }).await;
        });
    }

    pub fn see_thread(&self, thread: Id, seq: i64) {
        let live = self.shell.live();
        spawn_local(async move {
            let _ = live.run(&SeeThread { thread, seq }).await;
        });
    }

    pub fn jump_to_first_unread(&self) {
        let reader = self.shell.user().get_untracked();
        let row = reader.and_then(|reader| self.main.first_unread(&reader));
        match row {
            Some(row) if !self.main.unread_before() => self.main.rows.focus(row),
            _ => self
                .main
                .jump(Anchor::Around(self.main.mark.get_untracked().unwrap_or(0))),
        }
    }

    // Places.

    /// Shows a message with what surrounds it, or the thread that it is in.
    pub fn go_to(&self, message: Id) {
        self.go_from(message, self.shell.route().get_untracked());
    }

    /// The same for somebody who was at `from` when they wanted it. As long as
    /// the stream hasn't caught up, a snapshot can still take the place of what
    /// this finds.
    pub fn go_from(&self, message: Id, from: Option<Route>) {
        let ready = self.caught_up.get_value();
        let here = self.main.row_of(&message).is_some();
        self.wanted.set_value((!ready).then(|| Wanted {
            message: message.clone(),
            from: from.clone(),
            is_done: here,
        }));
        if ready || here {
            self.seek(message, from);
        }
    }

    fn is_at(&self, place: &Option<Route>) -> bool {
        self.shell.route().with_untracked(|now| now == place)
    }

    /// Goes to what somebody wants, now that everything is here or they are back.
    fn go_on(&self) {
        let Some(wanted) = self.wanted.get_value() else {
            return;
        };
        if wanted.is_done || !self.is_at(&wanted.from) {
            self.wanted.set_value(None);
        } else if self.caught_up.get_value() {
            self.wanted.set_value(None);
            self.seek(wanted.message, wanted.from);
        }
    }

    fn seek(&self, message: Id, from: Option<Route>) {
        if let Some(row) = self.main.row_of(&message) {
            self.main.rows.focus(row);
            return;
        }
        let room = *self;
        let ask = self.main.expect();
        self.wanted.set_value(Some(Wanted {
            message: message.clone(),
            from: from.clone(),
            is_done: true,
        }));
        spawn_local(async move {
            let question = Locate {
                message: message.clone(),
            };
            let found = room.shell.http().ask(&question).await;
            // Something newer has taken its place. After a snapshot it is still wanted.
            if !room.main.awaits(ask) {
                room.wanted.try_update_value(|wanted| {
                    let is_over = |own: &Wanted| own.is_done && own.message == message;
                    if wanted.as_ref().is_some_and(is_over) {
                        *wanted = None;
                    }
                });
                return;
            }
            if !room.is_at(&from) {
                // They have left. If they come back to this address, it is looked for again.
                room.main.gave_up();
                room.wanted.update_value(|wanted| {
                    if let Some(wanted) = wanted {
                        wanted.is_done = false;
                    }
                });
                return;
            }
            room.wanted.set_value(None);
            let found = match found {
                Ok(found) => found,
                Err(failure) => {
                    room.main.gave_up();
                    room.shell.tell(failure.message);
                    return;
                }
            };
            let anchor = found.root.as_ref().map_or(message, |root| root.id.clone());
            if room.main.row_of(&anchor).is_none() {
                room.main.show(found.window);
            } else {
                room.main.gave_up();
            }
            if let Some(row) = room.main.row_of(&anchor) {
                room.main.rows.focus(row);
            }
            if let Some(root) = found.root {
                room.target.set_value(Some(found.message));
                room.open_thread(root.id);
            }
        });
    }

    pub fn open_thread(&self, root: Id) {
        let channel = self.id();
        self.shell.go(&Route::Thread { channel, root });
    }
}
