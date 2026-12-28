//! The notices of one account. It hears what its connection says, asks for what is new, and
//! decides about each thing once.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    mem,
};

use aulora_account::{Account, Accounts, Do, Now, Standing, read};
use aulora_api::{
    Code, Failure, Id, board,
    access::{Section, SectionState},
    calls::{Call, CallChange, CallKind, CallStatus, Calls, GetCall, RING_MS},
    chat::{
        Anchor, Followed, GetThread, History, Message, MessagesById, ThreadPage, ThreadView,
        Threads, Window,
    },
    connections::{Connection, Connections, Service, State},
    files, github,
    meetings::{
        GetMeeting, Meeting, MeetingChange, MeetingStatus, Meetings, Waiting, WaitingChange,
        WaitingKind, WaitingState,
    },
    notifications::{GetPreferences, GetWake, NoticeKind, Reason, Woken},
    people::{Choice, GetStatus},
};
use aulora_api_client::{News, Reader};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Choices, Cue, Job, Kind, Notice, Outcome, Place, Settings, Step, View,
    book::{Book, Deed, Item, Shown, Work},
    words::{self, Said},
};

/// What is older isn't announced. It still waits in the list and counts.
const FRESH: i64 = 10 * 60_000;
/// More than this at once are one notice.
const GROUP: usize = 3;
/// Several threads often change together.
const SOON: u64 = 300;
/// Something changed in a channel, perhaps a reply in a thread.
const PERHAPS: u64 = 2_000;
/// How long to wait before a question that the server couldn't answer is asked again.
const AGAIN: u64 = 5_000;
/// How long a notice waits for the name of its person.
const NAMELESS: u64 = 4_000;
/// How many questions are on their way at once.
const AT_ONCE: usize = 6;
/// Two sounds have at least this between them.
const HUSH: u64 = 1_000;
/// How often the last event is written down if nothing else is.
const NOTE: u64 = 60_000;
/// How many conversations and threads the list shows the words of.
const WORDS: usize = 30;

/// What all accounts share.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    pub settings: Settings,
    pub front: Vec<View>,
    /// How many minutes the local time is ahead of UTC.
    pub zone: i32,
    pub last_cue: Option<u64>,
    /// There is more than one account, so a notice says whose it is.
    pub many: bool,
}

/// What one call works with.
pub(crate) struct Cx<'a> {
    pub accounts: &'a mut Accounts,
    pub shared: &'a mut Shared,
    pub step: &'a mut Step,
    pub now: Now,
}

impl Cx<'_> {
    /// The server's time, or this device's until the server said it.
    fn server(&self, number: u64) -> i64 {
        let account = self.accounts.account(number);
        let time = account.and_then(|account| account.server_time(self.now.ticks));
        time.unwrap_or(self.now.unix)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Question {
    /// Answers of an older round don't count any more.
    Preferences(u32, Option<Id>),
    Status,
    /// What is new in a channel, to announce it.
    News(Id),
    /// What waits in a channel, for the list.
    Waiting(Id),
    /// Whether these messages are still there.
    Still(Vec<Id>),
    Threads,
    /// What was replied after this time. The flag says whether someone named this person
    /// and they haven't seen it.
    Thread(Id, i64, bool),
    Card(Id),
    Queue,
    Connections,
    Files,
}

enum Asked {
    Own(Question),
    /// What a push was about.
    Wake(Option<Id>),
    About(Option<Id>, Box<Woken>),
}

/// What is known of a channel's counts.
#[derive(Debug)]
struct Watched {
    /// Everything up to this time was looked at.
    looked: i64,
    /// The question for everything up to this time is on its way.
    asking: Option<i64>,
    read: i64,
    unread: u32,
    threads: u32,
}

/// Something that may be announced.
#[derive(Clone, Debug)]
struct Saying {
    id: String,
    kind: Kind,
    /// Nothing if the server decided already, and sent a push.
    reason: Option<Reason>,
    place: Place,
    who: Option<Id>,
    what: What,
    /// By the server's clock.
    at: i64,
    seq: i64,
    /// By this device's clock.
    until: Option<i64>,
    /// The push that it is for.
    wake: Option<Option<Id>>,
    /// When to go on without the person's name.
    give_up: u64,
}

#[derive(Clone, Debug)]
enum What {
    Message(Box<Message>),
    /// So many at once.
    Many(usize),
    Ring(CallKind),
    Missed,
    Planned(Box<Meeting>),
    Moved(Box<Meeting>),
    Opened(Box<Meeting>),
    Cancelled(Box<Meeting>),
    /// Something about this meeting, and it isn't known what.
    Meeting(Box<Meeting>),
    Knocks(String),
    /// What someone did, and the card's title.
    Card(Deed, Option<String>),
    /// Only the card is known.
    SomeCard(String),
    Review(Box<github::Waiting>),
    Lost(Service),
}

pub(crate) struct One {
    pub number: u64,
    pub me: Id,
    /// Comes before every ID of a notice.
    prefix: String,
    pub(crate) book: Option<Book>,
    dirty: bool,
    /// The cursor moved since the last save, at that time.
    noted: Option<u64>,
    /// When to try to read the book again, and how often that failed.
    reopen: Option<u64>,
    tries: u8,
    /// Events of the person's own stream from before the book was here.
    early: Vec<(i64, String, Option<Value>)>,
    head: Option<i64>,
    /// Events up to this one happened while the app was away.
    away: i64,
    /// Older events were asked for from here, once.
    back: Option<i64>,
    own: Option<Reader>,
    calls_reader: Option<Reader>,
    meetings_reader: Option<Reader>,
    begun: bool,
    asked_queue: bool,
    asked_files: bool,
    pub(crate) choices: Choices,
    round: u32,
    watched: BTreeMap<Id, Watched>,
    pub(crate) threads: Vec<Followed>,
    pub(crate) more_threads: bool,
    threads_due: Option<u64>,
    /// Replies up to this time were looked at.
    threads_looked: Option<i64>,
    /// The last thing that was said to this person in a thread.
    pub(crate) said: BTreeMap<Id, Message>,
    /// For the list: what waits in a channel, and the counts that it belongs to.
    pub(crate) words: BTreeMap<Id, (Seen, Vec<Message>)>,
    pub(crate) calls: BTreeMap<Id, Call>,
    /// Since when a call rings, or rang, for this person.
    rung: BTreeMap<Id, i64>,
    declined: BTreeSet<Id>,
    pub(crate) meetings: BTreeMap<Id, Meeting>,
    pub(crate) knocks: BTreeMap<Id, Vec<Waiting>>,
    pub(crate) queue: Option<Vec<github::Waiting>>,
    pub(crate) connections: Option<Vec<Connection>>,
    pub(crate) files: Vec<files::Notice>,
    /// The titles of the cards in the book. Nothing is shown of a card without one.
    pub(crate) cards: BTreeMap<Id, String>,
    asks: BTreeMap<u64, Asked>,
    todo: VecDeque<Question>,
    /// No question before this.
    pause: u64,
    /// Waiting for a name, for the choices or for the book.
    sayings: Vec<Saying>,
    /// Marks on their way to the server.
    marks: BTreeSet<Id>,
    pub(crate) listed: bool,
    /// When the server was last heard.
    pub(crate) heard: Option<i64>,
}

/// The counts that an answer belongs to: read, unread, mentions and the last message.
pub(crate) type Seen = (i64, u32, u32, Option<i64>);

pub(crate) fn has(account: &Account, section: Section) -> bool {
    let me = account.lists.me();
    me.is_some_and(|me| {
        let mut all = me.sections.iter();
        all.any(|(own, state)| *own == section && *state == SectionState::Available)
    })
}

fn channel_of(stream: &str) -> Option<Id> {
    let id = stream
        .strip_prefix("chat:")
        .or_else(|| stream.strip_prefix("activity:"));
    Id::new(id?)
}

fn parse<T: for<'de> Deserialize<'de>>(data: Option<&Value>) -> Option<T> {
    T::deserialize(data?).ok()
}

pub(crate) fn review(item: &github::Item) -> String {
    format!("review:{}#{}", item.repository, item.number)
}

pub(crate) fn lost(connection: &Connection) -> Option<String> {
    let id = connection.id.as_ref().map_or("", Id::as_str);
    (connection.state == State::Lost).then(|| {
        // Another connection of the same service is another thing.
        format!("connection:{}:{id}", words::service(connection.service))
    })
}

impl One {
    pub fn new(account: &Account, step: &mut Step) -> Self {
        let me = account.kept.user.clone();
        let this = Self {
            number: account.number,
            prefix: format!("{}/{me}/", account.host()),
            me,
            book: None,
            dirty: false,
            noted: None,
            reopen: None,
            tries: 0,
            early: vec![],
            head: None,
            away: 0,
            back: None,
            own: None,
            calls_reader: None,
            meetings_reader: None,
            begun: false,
            asked_queue: false,
            asked_files: false,
            choices: Choices::default(),
            round: 0,
            watched: BTreeMap::new(),
            threads: vec![],
            more_threads: false,
            threads_due: None,
            threads_looked: None,
            said: BTreeMap::new(),
            words: BTreeMap::new(),
            calls: BTreeMap::new(),
            rung: BTreeMap::new(),
            declined: BTreeSet::new(),
            meetings: BTreeMap::new(),
            knocks: BTreeMap::new(),
            queue: None,
            connections: None,
            files: vec![],
            cards: BTreeMap::new(),
            asks: BTreeMap::new(),
            todo: VecDeque::new(),
            pause: 0,
            sayings: vec![],
            marks: BTreeSet::new(),
            listed: false,
            heard: None,
        };
        this.open(step);
        this
    }

    fn job(&self, work: Work) -> Job {
        Job {
            account: self.number,
            me: self.me.clone(),
            work,
        }
    }

    /// Reads the book, also once more if another process of the app may have written in it.
    pub fn open(&self, step: &mut Step) {
        step.jobs.push(self.job(Work::Open));
    }

    fn stream(&self) -> String {
        format!("user:{}", self.me)
    }

    /// The part of a notice's ID that belongs to this account.
    pub fn own_id<'a>(&self, id: &'a str) -> Option<&'a str> {
        id.strip_prefix(&self.prefix)
    }

    /// Still something to decide, or to show in the list.
    pub fn is_loading(&self) -> bool {
        let own = |asked: &Asked| matches!(asked, Asked::Own(_));
        !self.begun || self.asks.values().any(own) || !self.todo.is_empty()
    }

    // What happened.

    pub fn opened(&mut self, book: Option<Box<Book>>, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        if let Some(own) = &mut self.book {
            if let Some(book) = book {
                own.join(*book);
            }
            return;
        }
        let mut book = match book {
            Some(book) => *book,
            None if self.tries < 2 => {
                self.tries += 1;
                self.reopen = Some(cx.now.ticks + AGAIN);
                return;
            }
            // Without a store it lasts until the app ends.
            None => Book::default(),
        };
        self.reopen = None;
        if book.since == 0 {
            book.since = server;
            self.dirty = true;
        }
        for item in &book.items {
            if let Place::Card { card, .. } = &item.place {
                self.todo.push_back(Question::Card(card.clone()));
            }
        }
        self.book = Some(book);
        if let Some(head) = self.head.take() {
            self.starts_at(head, cx);
        }
        for (seq, kind, data) in mem::take(&mut self.early) {
            self.own_event(seq, &kind, data.as_ref(), cx);
        }
        cx.step.changed = true;
    }

    /// The person's own stream begins anew after this event.
    fn starts_at(&mut self, head: i64, cx: &mut Cx<'_>) {
        let Some(book) = &mut self.book else {
            self.head = Some(head);
            return;
        };
        match book.cursor {
            Some(cursor) if cursor < head && self.back != Some(cursor) => {
                // What was said about cards while the app was away.
                self.back = Some(cursor);
                self.away = head;
                let stream = self.stream();
                let follows = cx
                    .accounts
                    .follow(self.number, &stream, Some(cursor), cx.now);
                if let Some((reader, dos)) = follows {
                    cx.step.dos.extend(dos);
                    let old = self.own.replace(reader);
                    self.unfollow(old, cx);
                }
            }
            Some(cursor) if cursor >= head => {}
            // The first time, or the server doesn't have the older ones any more.
            _ => {
                book.cursor = Some(head);
                self.dirty = true;
            }
        }
    }

    fn unfollow(&self, reader: Option<Reader>, cx: &mut Cx<'_>) {
        if let Some(reader) = reader {
            let dos = cx.accounts.unfollow(self.number, reader, cx.now);
            cx.step.dos.extend(dos);
        }
    }

    pub fn hear(&mut self, news: &News, cx: &mut Cx<'_>) {
        if matches!(news, News::Event { .. } | News::Ready { .. }) {
            self.heard = Some(cx.server(self.number));
        }
        match news {
            News::Welcome { .. } => self.pause = 0,
            News::Snapshot { stream, head, data } => {
                if *stream == self.stream() {
                    // Whatever was said in between is unknown.
                    if self.begun {
                        self.refresh(cx);
                    }
                    self.starts_at(*head, cx);
                } else if stream == "calls" {
                    self.all_calls(parse(Some(data)), cx);
                } else if stream == "meetings" {
                    self.all_meetings(parse(Some(data)), cx);
                }
            }
            News::Event {
                stream,
                seq,
                kind,
                data,
            } => {
                let data = data.as_ref();
                if *stream == self.stream() {
                    if self.book.is_some() {
                        self.own_event(*seq, kind, data, cx);
                    } else {
                        self.early.push((*seq, kind.clone(), data.cloned()));
                    }
                } else if stream == "calls" {
                    match kind.as_str() {
                        "call" => {
                            if let Some(change) = parse::<CallChange>(data) {
                                self.call(&change.id, change.call, cx);
                            }
                        }
                        "calls" => self.all_calls(parse(data), cx),
                        _ => {}
                    }
                } else if stream == "meetings" {
                    match kind.as_str() {
                        "meeting" => {
                            if let Some(change) = parse::<MeetingChange>(data) {
                                self.meeting(&change.id, change.meeting, true, cx);
                            }
                        }
                        "waiting" => {
                            if let Some(change) = parse::<WaitingChange>(data) {
                                self.knocks(&change.meeting, change.waiting, cx);
                            }
                        }
                        "meetings" => self.all_meetings(parse(data), cx),
                        _ => {}
                    }
                } else if stream.starts_with("activity:") {
                    self.perhaps_replied(stream, cx);
                }
            }
            News::Closed { stream, .. } => {
                if stream == "workspace" || *stream == self.stream() {
                    self.lose(cx);
                } else if stream == "calls" {
                    self.calls.clear();
                    self.rung.clear();
                    self.hide(cx, |one| one.id.starts_with("ring:"));
                } else if stream == "meetings" {
                    self.meetings.clear();
                    self.knocks.clear();
                    self.hide(cx, |one| matches!(one.place, Place::Meeting { .. }));
                } else if let Some(channel) = channel_of(stream) {
                    self.lose_channel(&channel, cx);
                }
            }
            News::Done { op, .. } => self.settled(op, None, cx),
            News::Failed { op, error } => self.settled(op, Some(error), cx),
            _ => {}
        }
    }

    fn own_event(&mut self, seq: i64, kind: &str, data: Option<&Value>, cx: &mut Cx<'_>) {
        let Some(book) = &mut self.book else { return };
        // Others who follow this stream can have asked for older ones.
        if book.cursor.is_some_and(|cursor| seq <= cursor) {
            return;
        }
        book.cursor = Some(seq);
        self.noted.get_or_insert(cx.now.ticks);
        let late = seq <= self.away;
        match kind {
            "board.assigned" => self.card(Deed::Assigned, parse(data), late, cx),
            "board.mentioned" => self.card(Deed::Mentioned, parse(data), late, cx),
            "board.commented" => self.card(Deed::Commented, parse(data), late, cx),
            "notifications" => self.load_choices(),
            "status" => self.want(Question::Status),
            "threads" => self.look_at_threads(SOON, cx),
            "connection" => self.want(Question::Connections),
            "github.queue" => self.want(Question::Queue),
            "file_notice" => self.want(Question::Files),
            _ => {}
        }
    }

    fn want(&mut self, question: Question) {
        if !self.todo.contains(&question) {
            self.todo.push_back(question);
        }
    }

    fn load_choices(&mut self) {
        self.round += 1;
        self.todo
            .retain(|one| !matches!(one, Question::Preferences(..)));
        self.want(Question::Preferences(self.round, None));
    }

    fn refresh(&mut self, cx: &mut Cx<'_>) {
        self.load_choices();
        self.want(Question::Status);
        self.want(Question::Connections);
        // These are asked for again if the person has the section.
        self.asked_queue = false;
        self.asked_files = false;
        self.look_at_threads(SOON, cx);
    }

    fn look_at_threads(&mut self, after: u64, cx: &Cx<'_>) {
        let due = cx.now.ticks + after;
        self.threads_due = Some(self.threads_due.map_or(due, |own| own.min(due)));
    }

    /// The counts of a channel were sent again. If there is no newer message in the channel
    /// itself, it can be a reply in a thread.
    fn perhaps_replied(&mut self, stream: &str, cx: &mut Cx<'_>) {
        let account = cx.accounts.account(self.number);
        let (Some(channel), Some(account)) = (channel_of(stream), account) else {
            return;
        };
        let last = account.unread(&channel).and_then(|unread| unread.last_at);
        let watched = self.watched.get(&channel);
        if watched.is_some_and(|own| last.unwrap_or(0) <= own.looked) {
            self.look_at_threads(PERHAPS, cx);
        }
    }

    fn settled(&mut self, op: &Id, failed: Option<&Failure>, cx: &mut Cx<'_>) {
        if self.choices.settled(op, failed.is_none()).is_some() {
            cx.step.changed = true;
            // An answer that is on its way may be from before this.
            let asks = self.asks.values();
            let on_the_way = asks.filter_map(|asked| match asked {
                Asked::Own(question) => Some(question.clone()),
                _ => None,
            });
            for question in on_the_way.collect::<Vec<_>>() {
                match question {
                    Question::Preferences(..) => self.load_choices(),
                    Question::Status => self.want(Question::Status),
                    _ => {}
                }
            }
        } else if !self.marks.remove(op) {
            return;
        }
        if let Some(failure) = failed {
            let text = format!("This couldn’t be saved. {}", failure.message);
            if !cx.step.says.contains(&text) {
                cx.step.says.push(text);
            }
        }
    }

    // What to know.

    /// Looks at everything that the account knows by now, and does what is due. The last part
    /// of every call.
    pub fn look(&mut self, cx: &mut Cx<'_>) {
        if self.reopen.is_some_and(|at| at <= cx.now.ticks) {
            self.reopen = None;
            self.open(cx.step);
        }
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        match account.lists.standing() {
            Standing::Outside if self.begun => self.lose(cx),
            Standing::Member if account.is_online() => {
                let sections = [Section::Meetings, Section::Github, Section::Drive];
                let sections = sections.map(|section| has(account, section));
                self.begin(sections, cx);
            }
            _ => {}
        }
        self.look_at_channels(cx);
        self.look_at_list(cx);
        for saying in mem::take(&mut self.sayings) {
            self.offer(saying, cx);
        }
        self.look_at_shown(cx);
        let ready = self.book.is_some() && self.choices.is_known();
        if ready && self.threads_due.is_some_and(|at| at <= cx.now.ticks) {
            self.threads_due = None;
            self.want(Question::Threads);
        }
        self.pump(cx);
        self.save(cx);
    }

    /// Follows and asks for what this person has.
    fn begin(&mut self, [meetings, queue, files]: [bool; 3], cx: &mut Cx<'_>) {
        if !self.begun {
            self.begun = true;
            self.refresh(cx);
            self.calls_reader = self.follow("calls", cx);
        }
        if meetings && self.meetings_reader.is_none() {
            self.meetings_reader = self.follow("meetings", cx);
        } else if !meetings && self.meetings_reader.is_some() {
            let reader = self.meetings_reader.take();
            self.unfollow(reader, cx);
            self.meetings.clear();
            self.knocks.clear();
        }
        if queue && !self.asked_queue {
            self.asked_queue = true;
            self.want(Question::Queue);
        }
        if files && !self.asked_files {
            self.asked_files = true;
            self.want(Question::Files);
        }
    }

    fn follow(&self, stream: &str, cx: &mut Cx<'_>) -> Option<Reader> {
        let (reader, dos) = cx.accounts.follow(self.number, stream, None, cx.now)?;
        cx.step.dos.extend(dos);
        Some(reader)
    }

    fn is_front(&self, place: &Place, cx: &Cx<'_>) -> bool {
        let front = cx.shared.front.iter();
        let mut own = front.filter(|view| view.account == self.number);
        own.any(|view| view.place.shows(place))
    }

    /// Finds the channels with something new, and those that nobody may read any more.
    fn look_at_channels(&mut self, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let lists = &account.lists;
        let gone = |channel: &&Id| lists.channel(channel).is_none();
        let gone: Vec<Id> = self.watched.keys().filter(gone).cloned().collect();
        let mut asks = vec![];
        let mut check = vec![];
        let mut threads = false;
        let since = self.book.as_ref().map(|book| book.since);
        if let Some(since) = since.filter(|_| self.choices.is_known()) {
            for channel in lists.channels() {
                let Some(counts) = account.unread(&channel.id) else {
                    continue;
                };
                let watched = self
                    .watched
                    .entry(channel.id.clone())
                    .or_insert_with(|| Watched {
                        looked: since.max(server - FRESH),
                        asking: None,
                        read: counts.read,
                        unread: counts.unread,
                        threads: counts.threads,
                    });
                threads |= watched.threads != counts.threads;
                // Fewer without reading: something was deleted.
                if counts.unread < watched.unread && counts.read == watched.read {
                    check.push(channel.id.clone());
                }
                watched.threads = counts.threads;
                watched.unread = counts.unread;
                watched.read = counts.read;
                let last = counts.last_at.unwrap_or(0);
                if last <= watched.looked || watched.asking.is_some() {
                    continue;
                }
                let place = Place::Channel {
                    channel: channel.id.clone(),
                    message: None,
                };
                let joined = channel.joined || channel.kind.is_direct();
                let wants = self.choices.effective(Some(&channel.id), server);
                let wanted = joined && wants.wants(Reason::Message)
                    || counts.mentions > 0
                        && (wants.wants(Reason::Mention) || wants.wants(Reason::Broadcast));
                let front = cx.shared.front.iter();
                let mut front = front.filter(|view| view.account == self.number);
                let visible = front.any(|view| view.place.shows(&place));
                let own = counts.last_author.as_ref() == Some(&self.me);
                if counts.unread == 0 || own || visible || !wanted {
                    watched.looked = last;
                } else {
                    watched.asking = Some(last);
                    asks.push(Question::News(channel.id.clone()));
                }
            }
        }
        for channel in gone {
            self.lose_channel(&channel, cx);
        }
        for question in asks {
            self.want(question);
        }
        if threads {
            self.look_at_threads(SOON, cx);
        }
        for channel in check {
            self.look_for_deleted(&channel);
        }
    }

    fn look_for_deleted(&mut self, channel: &Id) {
        let shown = self.book.iter().flat_map(|book| &book.shown);
        let messages = shown.filter_map(|one| match &one.place {
            Place::Channel {
                channel: own,
                message: Some(message),
            } if own == channel => Some(message.clone()),
            _ => None,
        });
        let messages: Vec<Id> = messages.collect();
        if !messages.is_empty() {
            self.want(Question::Still(messages));
        }
    }

    /// Asks for the words that the list shows, while someone has it open.
    fn look_at_list(&mut self, cx: &mut Cx<'_>) {
        if !self.listed {
            self.words.clear();
            return;
        }
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let mut waits: Vec<(Id, Seen)> = account
            .lists
            .channels()
            .filter_map(|channel| {
                let counts = account.unread(&channel.id)?;
                let direct = channel.kind.is_direct() && counts.unread > 0;
                let seen = (counts.read, counts.unread, counts.mentions, counts.last_at);
                (counts.mentions > 0 || direct).then(|| (channel.id.clone(), seen))
            })
            .collect();
        waits.sort_by_key(|(_, (.., last))| std::cmp::Reverse(*last));
        waits.truncate(WORDS);
        self.words
            .retain(|channel, _| waits.iter().any(|(own, _)| own == channel));
        for (channel, seen) in waits {
            let known = self.words.get(&channel).map(|(own, _)| *own);
            if known != Some(seen) {
                // Marked at once, so that nobody asks twice for the same.
                let old = self.words.remove(&channel);
                let messages = old.map(|(_, messages)| messages).unwrap_or_default();
                self.words.insert(channel.clone(), (seen, messages));
                self.want(Question::Waiting(channel));
            }
        }
        let who = self.people();
        let dos = cx.accounts.ask_names(self.number, who);
        cx.step.dos.extend(dos);
    }

    /// Takes away what someone has seen, or what is over.
    fn look_at_shown(&mut self, cx: &mut Cx<'_>) {
        let unix = cx.now.unix;
        let mut gone = vec![];
        if let (Some(book), Some(account)) =
            (&self.book, cx.accounts.account(self.number))
        {
            for one in &book.shown {
                let read = match &one.place {
                    Place::Channel { channel, .. } if one.seq > 0 => {
                        let counts = account.unread(channel);
                        counts.is_some_and(|counts| counts.read >= one.seq)
                    }
                    _ => false,
                };
                let over = one.until.is_some_and(|until| until <= unix);
                if read || over || self.is_front(&one.place, cx) {
                    gone.push(one.id.clone());
                }
            }
        }
        if !gone.is_empty() {
            self.hide(cx, |one| gone.contains(&one.id));
        }
    }

    fn hide(&mut self, cx: &mut Cx<'_>, gone: impl Fn(&Shown) -> bool) {
        let Some(book) = &mut self.book else { return };
        let gone = book.hide(gone);
        if !gone.is_empty() {
            self.dirty = true;
            let gone = gone.into_iter();
            let gone = gone.map(|id| format!("{}{id}", self.prefix));
            cx.step.hides.extend(gone);
        }
    }

    fn pump(&mut self, cx: &mut Cx<'_>) {
        let online = cx
            .accounts
            .account(self.number)
            .is_some_and(Account::is_online);
        if !online || cx.now.ticks < self.pause {
            return;
        }
        while self.asks.len() < AT_ONCE {
            let Some(question) = self.todo.pop_front() else {
                break;
            };
            if let Some((ticket, dos)) = self.put(&question, cx.accounts) {
                cx.step.dos.extend(dos);
                self.asks.insert(ticket, Asked::Own(question));
            }
        }
    }

    fn put(&self, question: &Question, accounts: &mut Accounts) -> Option<(u64, Vec<Do>)> {
        let number = self.number;
        match question {
            Question::Preferences(_, after) => {
                let after = after.clone();
                accounts.ask(number, &GetPreferences { after })
            }
            Question::Status => accounts.ask(number, &GetStatus {}),
            Question::News(channel) => {
                let history = History {
                    channel: channel.clone(),
                    from: Anchor::Newest,
                    limit: Some(20),
                };
                accounts.ask(number, &history)
            }
            Question::Waiting(channel) => {
                let read = accounts.account(number)?.unread(channel)?.read;
                let history = History {
                    channel: channel.clone(),
                    from: Anchor::After(read),
                    limit: None,
                };
                accounts.ask(number, &history)
            }
            Question::Still(messages) => {
                let messages = messages.clone();
                accounts.ask(number, &MessagesById { messages })
            }
            Question::Threads => accounts.ask(number, &Threads { before: None }),
            Question::Thread(thread, ..) => {
                let thread = GetThread {
                    thread: thread.clone(),
                    from: Anchor::Newest,
                    limit: Some(20),
                };
                accounts.ask(number, &thread)
            }
            Question::Card(card) => {
                let card = card.clone();
                accounts.ask(number, &board::GetCard { card })
            }
            Question::Queue => accounts.ask(number, &github::GetQueue {}),
            Question::Connections => accounts.ask(number, &Connections {}),
            Question::Files => accounts.ask(number, &files::GetNotices {}),
        }
    }

    pub fn answered(&mut self, ticket: u64, answer: &Result<String, Failure>, cx: &mut Cx<'_>) {
        match self.asks.remove(&ticket) {
            Some(Asked::Own(question)) => match answer {
                Ok(text) => {
                    if self.learn(&question, text, cx).is_none() {
                        self.unanswered(&question, cx);
                    }
                    cx.step.changed = true;
                }
                Err(failure) if matches!(failure.code, Code::Unavailable | Code::RateLimited) => {
                    let after = failure.retry_after_ms.unwrap_or(0).max(AGAIN);
                    self.pause = cx.now.ticks + after;
                    self.want(question);
                }
                Err(_) => self.unanswered(&question, cx),
            },
            Some(Asked::Wake(wake)) => self.woken_by(wake, answer, cx),
            Some(Asked::About(wake, woken)) => self.woken_about(wake, &woken, answer, cx),
            None => {}
        }
    }

    /// Nobody will answer this, such as after access was lost, or from a server that is so
    /// new that this app can't read it.
    fn unanswered(&mut self, question: &Question, cx: &mut Cx<'_>) {
        match question {
            Question::Status => self.choices.set_status(Choice::Automatic),
            Question::News(channel) => {
                if let Some(watched) = self.watched.get_mut(channel)
                    && let Some(asked) = watched.asking.take()
                {
                    watched.looked = asked;
                }
            }
            // The card is gone, or not for this person any more.
            Question::Card(card) => self.forget_card(card, cx),
            Question::Queue => self.queue = Some(vec![]),
            _ => {}
        }
    }

    /// Nothing if the answer can't be read.
    fn learn(&mut self, question: &Question, text: &str, cx: &mut Cx<'_>) -> Option<()> {
        match question {
            Question::Preferences(round, after) => {
                let page = read::<GetPreferences>(text)?;
                if *round == self.round
                    && let Some(next) = self.choices.page(after.is_none(), page)
                {
                    self.want(Question::Preferences(*round, Some(next)));
                }
            }
            Question::Status => {
                let status = read::<GetStatus>(text)?;
                self.choices.set_status(status.choice);
            }
            Question::News(channel) => self.news(channel, read::<History>(text)?, cx),
            Question::Waiting(channel) => {
                let window = read::<History>(text)?;
                let me = &self.me;
                if let Some((_, messages)) = self.words.get_mut(channel) {
                    let all = window.messages.into_iter();
                    *messages = all.filter(|message| is_news(message, me)).collect();
                }
            }
            Question::Still(messages) => {
                let there = read::<MessagesById>(text)?;
                let gone = |id: &Id| {
                    let mut there = there.iter();
                    !there.any(|own| own.id == *id && own.deleted_at.is_none())
                };
                let gone: Vec<&Id> = messages.iter().filter(|id| gone(id)).collect();
                self.hide(cx, |one| match &one.place {
                    Place::Channel {
                        message: Some(message),
                        ..
                    } => gone.contains(&message),
                    _ => false,
                });
            }
            Question::Threads => self.all_threads(read::<Threads>(text)?, cx),
            Question::Thread(_, from, mentioned) => {
                self.thread(read::<GetThread>(text)?, *from, *mentioned, cx);
            }
            Question::Card(card) => {
                let found = read::<board::GetCard>(text)?;
                self.cards.insert(card.clone(), found.summary.title);
            }
            Question::Queue => self.all_reviews(read::<github::GetQueue>(text)?.items, cx),
            Question::Connections => self.all_connections(read::<Connections>(text)?, cx),
            Question::Files => self.files = read::<files::GetNotices>(text)?,
        }
        Some(())
    }

    // What is new.

    fn say(&self, id: String, kind: Kind, reason: Reason, place: Place, what: What) -> Saying {
        Saying {
            id,
            kind,
            reason: Some(reason),
            place,
            who: None,
            what,
            at: i64::MAX,
            seq: 0,
            until: None,
            wake: None,
            give_up: 0,
        }
    }

    fn news(&mut self, channel: &Id, window: Window, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(watched) = self.watched.get_mut(channel) else {
            return;
        };
        let from = watched.looked;
        let asked = watched.asking.take().unwrap_or(from);
        let newest = window.messages.iter().map(|message| message.at).max();
        watched.looked = from.max(asked).max(newest.unwrap_or(from));
        // Access can have ended while this was on its way.
        let account = cx.accounts.account(self.number);
        let Some((place, counts)) =
            account.and_then(|own| Some((own.lists.channel(channel)?, own.unread(channel)?)))
        else {
            return;
        };
        let joined = place.joined || place.kind.is_direct();
        let read = counts.read;
        let mut fresh = vec![];
        for message in window.messages {
            if message.seq <= read || message.at <= from || !is_news(&message, &self.me) {
                continue;
            }
            let reason = if message.mentions_me {
                Reason::Mention
            } else if message.mentions.everyone || message.mentions.here {
                Reason::Broadcast
            } else if joined {
                Reason::Message
            } else {
                continue;
            };
            if self.is_wanted(reason, Some(channel), server) {
                fresh.push((message, reason));
            } else if let Some(book) = &mut self.book {
                book.decide(&format!("message:{}", message.id), server);
                self.dirty = true;
            }
        }
        if fresh.len() > GROUP {
            self.many(channel, &fresh, cx);
            return;
        }
        for (message, reason) in fresh {
            let kind = if reason == Reason::Message {
                Kind::Message
            } else {
                Kind::Mention
            };
            let place = Place::Channel {
                channel: channel.clone(),
                message: Some(message.id.clone()),
            };
            let id = format!("message:{}", message.id);
            let saying = Saying {
                who: Some(message.author.clone()),
                at: message.at,
                seq: message.seq,
                what: What::Message(Box::new(message)),
                ..self.say(id, kind, reason, place, What::Missed)
            };
            self.offer(saying, cx);
        }
    }

    /// One notice for all of these. It goes to the first of them.
    fn many(&mut self, channel: &Id, fresh: &[(Message, Reason)], cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let new: Vec<&(Message, Reason)> = fresh
            .iter()
            .filter(|(message, _)| {
                let id = format!("message:{}", message.id);
                let book = self.book.as_ref();
                book.is_some_and(|book| !book.is_decided(&id, server))
            })
            .collect();
        let (Some((first, _)), Some((last, _))) = (new.first(), new.last()) else {
            return;
        };
        let named = new.iter().any(|(_, reason)| *reason != Reason::Message);
        let (kind, reason) = if named {
            (Kind::Mention, Reason::Mention)
        } else {
            (Kind::Message, Reason::Message)
        };
        let place = Place::Channel {
            channel: channel.clone(),
            message: Some(first.id.clone()),
        };
        let id = format!("message:{}", last.id);
        let direct = |account: &Account| {
            let channel = account.lists.channel(channel);
            channel.is_some_and(|own| own.kind.is_direct() && own.people.len() <= 2)
        };
        let direct = cx.accounts.account(self.number).is_some_and(direct);
        let saying = Saying {
            who: direct.then(|| last.author.clone()),
            at: last.at,
            seq: last.seq,
            ..self.say(id, kind, reason, place, What::Many(new.len()))
        };
        if let Some(book) = &mut self.book {
            for (message, _) in &new[..new.len() - 1] {
                book.decide(&format!("message:{}", message.id), server);
            }
        }
        self.offer(saying, cx);
    }

    fn all_threads(&mut self, page: ThreadPage, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        self.more_threads = page.next.is_some();
        self.threads = page.items;
        let since = self.book.as_ref().map_or(server, |book| book.since);
        let from = self.threads_looked.unwrap_or(since.max(server - FRESH));
        let mut newest = from;
        let mut asks = vec![];
        let mut seen = vec![];
        for one in &self.threads {
            let last = one.root.replies.as_ref().map_or(0, |own| own.last_at);
            newest = newest.max(last);
            if !one.mentioned {
                seen.push(one.root.id.clone());
            }
            let channel = Some(&one.root.channel);
            let wanted = self.is_wanted(Reason::Message, channel, server)
                || one.mentioned && self.is_wanted(Reason::Mention, channel, server);
            let known = self.said.contains_key(&one.root.id);
            let for_list = self.listed && one.mentioned && !known && asks.len() < WORDS;
            if last > from && wanted || for_list {
                asks.push(Question::Thread(one.root.id.clone(), from, one.mentioned));
            }
        }
        self.threads_looked = Some(newest);
        let there: BTreeSet<&Id> = self.threads.iter().map(|one| &one.root.id).collect();
        self.said.retain(|thread, _| there.contains(thread));
        for question in asks {
            self.want(question);
        }
        // Seen on another device.
        self.hide(cx, |one| match &one.place {
            Place::Thread { thread, .. } => {
                one.id.starts_with("message:") && one.seq < 0 && seen.contains(thread)
            }
            _ => false,
        });
    }

    fn thread(&mut self, view: ThreadView, from: i64, mentioned: bool, cx: &mut Cx<'_>) {
        let root = view.root;
        let account = cx.accounts.account(self.number);
        let channel = account.and_then(|own| own.lists.channel(&root.channel));
        let Some(channel) = channel else { return };
        let joined = channel.joined || channel.kind.is_direct();
        let news = view.replies.messages.into_iter();
        let news: Vec<Message> = news.filter(|one| is_news(one, &self.me)).collect();
        // What names this person comes before what only came last.
        let named = news.iter().rfind(|message| message.mentions_me);
        if let Some(message) = named.or(news.last()) {
            self.said.insert(root.id.clone(), message.clone());
        }
        for message in news.into_iter().filter(|message| message.at > from) {
            let reason = match message.mentions_me {
                // They have seen it elsewhere.
                true if !mentioned => continue,
                true => Reason::Mention,
                false if joined && view.following => Reason::Message,
                false => continue,
            };
            let place = Place::Thread {
                channel: root.channel.clone(),
                thread: root.id.clone(),
                message: Some(message.id.clone()),
            };
            let id = format!("message:{}", message.id);
            let saying = Saying {
                who: Some(message.author.clone()),
                at: message.at,
                // Negative if it is over once this person has seen the thread.
                seq: if message.mentions_me { -1 } else { 0 },
                what: What::Message(Box::new(message)),
                ..self.say(id, Kind::Thread, reason, place, What::Missed)
            };
            self.offer(saying, cx);
        }
    }

    fn all_calls(&mut self, calls: Option<Calls>, cx: &mut Cx<'_>) {
        let Some(calls) = calls else { return };
        // Whoever can't see a call any more didn't miss it.
        let there: BTreeSet<Id> = calls.calls.iter().map(|call| call.id.clone()).collect();
        self.calls.retain(|id, _| there.contains(id));
        self.rung.retain(|id, _| there.contains(id));
        self.hide(cx, |one| match &one.place {
            Place::Call { call, .. } => one.id.starts_with("ring:") && !there.contains(call),
            _ => false,
        });
        for call in calls.calls {
            let id = call.id.clone();
            self.call(&id, Some(call), cx);
        }
    }

    fn call(&mut self, id: &Id, call: Option<Call>, cx: &mut Cx<'_>) {
        cx.step.changed = true;
        let server = cx.server(self.number);
        let old = self.calls.remove(id);
        // A late answer of an older time.
        let call = match (call, &old) {
            (Some(new), Some(old)) if new.version < old.version => Some(old.clone()),
            (call, _) => call,
        };
        let over = call
            .as_ref()
            .is_none_or(|call| call.status == CallStatus::Ended);
        let rings = !over && call.as_ref().is_some_and(|own| own.ringing.contains(&self.me));
        let inside = call.as_ref().is_some_and(|call| {
            let mut all = call.participants.iter();
            all.any(|one| one.user == self.me)
        });
        if !rings {
            let id = format!("ring:{id}");
            self.hide(cx, |one| one.id == id);
        }
        if inside {
            self.rung.remove(id);
        } else if over {
            let rung = self.rung.remove(id).is_some();
            let declined = self.declined.remove(id);
            if let Some(call) = call.as_ref().or(old.as_ref()).filter(|_| rung && !declined) {
                self.missed(call, cx);
            }
        } else if let Some(call) = call.as_ref().filter(|_| rings) {
            self.rung.entry(id.clone()).or_insert(server);
            self.ring(call, None, cx);
        } else if self
            .rung
            .get(id)
            .is_some_and(|since| server - since < RING_MS - 2_000)
        {
            // It stopped before its time and goes on without them: they declined it on
            // another device.
            self.rung.remove(id);
        }
        if let Some(call) = call.filter(|_| !over) {
            self.calls.insert(id.clone(), call);
        }
    }

    fn ring(&mut self, call: &Call, wake: Option<Option<Id>>, cx: &mut Cx<'_>) {
        let place = Place::Call {
            call: call.id.clone(),
            channel: call.channel.clone(),
        };
        let id = format!("ring:{}", call.id);
        let mut saying = self.say(id, Kind::Ring, Reason::Call, place, What::Ring(call.kind));
        if wake.is_some() {
            saying.reason = None;
        }
        self.offer(
            Saying {
                who: Some(call.initiator.clone()),
                until: Some(cx.now.unix + RING_MS),
                wake,
                ..saying
            },
            cx,
        );
    }

    fn missed(&mut self, call: &Call, cx: &mut Cx<'_>) {
        let place = match &call.channel {
            Some(channel) => Place::Channel {
                channel: channel.clone(),
                message: None,
            },
            None => Place::Call {
                call: call.id.clone(),
                channel: None,
            },
        };
        let id = format!("missed:{}", call.id);
        self.remember(Item {
            id: id.clone(),
            kind: Kind::MissedCall,
            place: place.clone(),
            who: Some(call.initiator.clone()),
            deed: Deed::Called,
            at: cx.server(self.number),
            late: false,
        });
        let saying = Saying {
            who: Some(call.initiator.clone()),
            ..self.say(id, Kind::MissedCall, Reason::Mention, place, What::Missed)
        };
        self.offer(saying, cx);
    }

    fn remember(&mut self, item: Item) {
        if let Some(book) = &mut self.book {
            book.add(item);
            self.dirty = true;
        }
    }

    pub fn decline(&mut self, call: &Id, cx: &mut Cx<'_>) {
        self.declined.insert(call.clone());
        let id = format!("ring:{call}");
        self.hide(cx, |one| one.id == id);
    }

    fn all_meetings(&mut self, all: Option<Meetings>, cx: &mut Cx<'_>) {
        let Some(all) = all else { return };
        let there: BTreeSet<Id> = all.meetings.iter().map(|one| one.id.clone()).collect();
        let known: Vec<Id> = self.meetings.keys().cloned().collect();
        for id in known.iter().filter(|id| !there.contains(id)) {
            self.meeting(id, None, false, cx);
        }
        for meeting in all.meetings {
            let id = meeting.id.clone();
            self.meeting(&id, Some(meeting), false, cx);
        }
        let mut doors: BTreeMap<Id, Vec<Waiting>> = BTreeMap::new();
        for one in all.waiting {
            doors.entry(one.meeting.clone()).or_default().push(one);
        }
        for id in self.knocks.keys().cloned().collect::<Vec<_>>() {
            doors.entry(id).or_default();
        }
        for (id, waiting) in doors {
            self.knocks(&id, waiting, cx);
        }
    }

    /// `live` is false for everything that was there before.
    fn meeting(&mut self, id: &Id, new: Option<Meeting>, live: bool, cx: &mut Cx<'_>) {
        cx.step.changed = true;
        let server = cx.server(self.number);
        let old = self.meetings.remove(id);
        let open = new.as_ref().is_some_and(|m| m.status == MeetingStatus::Open);
        if !open {
            let id = format!("meeting:{id}:open");
            self.hide(cx, |one| one.id == id);
        }
        let Some(new) = new else { return };
        let by_others = new.invited && new.created_by != self.me;
        let (key, what, at) = match new.status {
            MeetingStatus::Open if new.invited => {
                let at = if live { server } else { new.opens_at };
                ("open".to_owned(), What::Opened(Box::new(new.clone())), at)
            }
            MeetingStatus::Scheduled if live && by_others => {
                let what = match &old {
                    Some(old) if !old.invited => What::Planned(Box::new(new.clone())),
                    Some(old) if old.starts_at != new.starts_at => {
                        What::Moved(Box::new(new.clone()))
                    }
                    Some(_) => {
                        self.meetings.insert(id.clone(), new);
                        return;
                    }
                    None => What::Planned(Box::new(new.clone())),
                };
                (new.starts_at.to_string(), what, server)
            }
            MeetingStatus::Cancelled if live && by_others => {
                let what = What::Cancelled(Box::new(new.clone()));
                ("cancelled".to_owned(), what, server)
            }
            MeetingStatus::Scheduled | MeetingStatus::Open => {
                self.meetings.insert(id.clone(), new);
                return;
            }
            MeetingStatus::Cancelled | MeetingStatus::Ended => return,
        };
        let goes_on = matches!(new.status, MeetingStatus::Scheduled | MeetingStatus::Open);
        let inside = new.call.as_ref().and_then(|call| self.calls.get(call));
        let inside = inside.is_some_and(|call| {
            let mut all = call.participants.iter();
            all.any(|one| one.user == self.me)
        });
        if goes_on {
            self.meetings.insert(id.clone(), new);
        }
        let place = Place::Meeting {
            meeting: id.clone(),
        };
        let id = format!("meeting:{id}:{key}");
        if inside {
            self.decide(&id, server);
            return;
        }
        let saying = Saying {
            at,
            ..self.say(id, Kind::Meeting, Reason::Mention, place, what)
        };
        self.offer(saying, cx);
    }

    fn knocks(&mut self, meeting: &Id, waiting: Vec<Waiting>, cx: &mut Cx<'_>) {
        cx.step.changed = true;
        let waiting: Vec<Waiting> = waiting
            .into_iter()
            .filter(|one| one.kind == WaitingKind::Knock && one.state == WaitingState::Waiting)
            .collect();
        let there: Vec<String> = waiting.iter().map(knock).collect();
        let start = format!("knock:{meeting}:");
        self.hide(cx, |one| {
            one.id.starts_with(&start) && !there.contains(&one.id)
        });
        let title = self.meetings.get(meeting).map(|own| own.title.clone());
        for one in &waiting {
            let place = Place::Meeting {
                meeting: meeting.clone(),
            };
            let what = What::Knocks(title.clone().unwrap_or_default());
            let saying = Saying {
                who: Some(one.user.clone()),
                at: one.requested_at,
                ..self.say(knock(one), Kind::Knock, Reason::Mention, place, what)
            };
            self.offer(saying, cx);
        }
        if waiting.is_empty() {
            self.knocks.remove(meeting);
        } else {
            self.knocks.insert(meeting.clone(), waiting);
        }
    }

    fn card(&mut self, deed: Deed, notice: Option<board::Notice>, late: bool, cx: &mut Cx<'_>) {
        let Some(notice) = notice else { return };
        cx.step.changed = true;
        let id = format!("card:{}", notice.card);
        let place = Place::Card {
            board: Some(notice.board),
            card: notice.card.clone(),
        };
        self.remember(Item {
            id: id.clone(),
            kind: Kind::Card,
            place: place.clone(),
            who: Some(notice.actor.clone()),
            deed,
            at: cx.server(self.number),
            late,
        });
        self.want(Question::Card(notice.card));
        if late {
            return;
        }
        let reason = match deed {
            Deed::Commented => Reason::Follow,
            _ => Reason::Mention,
        };
        let saying = Saying {
            who: Some(notice.actor),
            ..self.say(id, Kind::Card, reason, place, What::Card(deed, None))
        };
        self.offer(saying, cx);
    }

    fn forget_card(&mut self, card: &Id, cx: &mut Cx<'_>) {
        self.cards.remove(card);
        let id = format!("card:{card}");
        self.sayings.retain(|one| one.id != id);
        if let Some(book) = &mut self.book {
            book.items.retain(|item| item.id != id);
            self.dirty = true;
        }
        self.hide(cx, |one| one.id == id);
    }

    fn all_reviews(&mut self, items: Vec<github::Waiting>, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let first = self.queue.is_none();
        let there: Vec<String> = items.iter().map(|one| review(&one.item)).collect();
        self.hide(cx, |one| {
            one.id.starts_with("review:") && !there.contains(&one.id)
        });
        // Whoever is asked again later hears of it again.
        if let Some(book) = &mut self.book {
            let gone = |id: &str| id.starts_with("review:") && !there.iter().any(|own| own == id);
            book.seen.retain(|(id, _)| !gone(id));
            book.decided.retain(|(id, _)| !gone(id));
        }
        self.queue = Some(items.clone());
        for one in items {
            let id = review(&one.item);
            // Only the first answer tells what was there before.
            if first {
                self.decide(&id, server);
            } else if one.reason == github::Reason::ReviewRequested {
                if self.choices.no_reviews() {
                    self.decide(&id, server);
                    continue;
                }
                let place = Place::Review {
                    repository: one.item.repository.clone(),
                    number: one.item.number,
                };
                let what = What::Review(Box::new(one));
                let saying = self.say(id, Kind::Review, Reason::Mention, place, what);
                self.offer(saying, cx);
            }
        }
    }

    fn all_connections(&mut self, all: Vec<Connection>, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let first = self.connections.is_none();
        let there: Vec<String> = all.iter().filter_map(lost).collect();
        self.hide(cx, |one| {
            one.id.starts_with("connection:") && !there.contains(&one.id)
        });
        for one in &all {
            let Some(id) = lost(one) else { continue };
            if first || self.choices.no_connections() {
                self.decide(&id, server);
                continue;
            }
            let what = What::Lost(one.service);
            let place = Place::Connections;
            let saying = self.say(id, Kind::Connection, Reason::Mention, place, what);
            self.offer(saying, cx);
        }
        self.connections = Some(all);
    }

    // What is announced.

    fn decide(&mut self, id: &str, server: i64) {
        if let Some(book) = &mut self.book {
            book.decide(id, server);
            self.dirty = true;
        }
    }

    /// Whether the choices for this place, and Do Not Disturb, let it through.
    fn is_wanted(&self, reason: Reason, channel: Option<&Id>, server: i64) -> bool {
        self.choices.effective(channel, server).wants(reason) && !self.choices.disturbs(reason)
    }

    /// Shows it, unless there is a reason not to. This is the only way to a notice.
    fn offer(&mut self, mut saying: Saying, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        if saying.give_up == 0 {
            saying.give_up = cx.now.ticks + NAMELESS;
            // Something that happens now has no time of its own.
            saying.at = saying.at.min(server);
        }
        let over = saying.until.is_some_and(|until| until <= cx.now.unix);
        if over || !self.is_open(&saying, cx) {
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        // A push has to be answered soon, and the server decided about it already.
        let waits = saying.reason.is_some() && !self.choices.is_known();
        let Some(book) = self.book.as_ref().filter(|_| !waits) else {
            self.sayings.push(saying);
            return;
        };
        if book.is_decided(&saying.id, server) {
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        let channel = saying.place.channel();
        let wanted = saying
            .reason
            .is_none_or(|reason| self.is_wanted(reason, channel, server));
        let at_all = saying.reason.unwrap_or(match saying.kind {
            Kind::Ring => Reason::Call,
            _ => Reason::Mention,
        });
        let shared = &cx.shared;
        let quiet = shared
            .settings
            .silences(at_all, cx.now.unix, shared.zone);
        let old = saying.reason.is_some() && saying.at < book.since.max(server - FRESH);
        if !wanted || quiet || old || self.is_front(&saying.place, cx) {
            self.decide(&saying.id, server);
            done(&saying, Outcome::Nothing, cx.step);
            return;
        }
        if cx.now.ticks < saying.give_up && self.waits_for_words(&saying, cx) {
            self.sayings.push(saying);
            return;
        }
        self.show(&saying, cx);
    }

    /// Whether someone may still see it. A channel that isn't in the lists is gone, unless
    /// the lists aren't here yet and the server has just answered.
    fn is_open(&self, saying: &Saying, cx: &Cx<'_>) -> bool {
        let Some(account) = cx.accounts.account(self.number) else {
            return false;
        };
        let known = account.lists.me().is_some();
        match saying.place.channel() {
            Some(channel) if known || saying.wake.is_none() => {
                account.lists.channel(channel).is_some()
            }
            _ => true,
        }
    }

    /// Asks for the person's name and for a card's title, if they aren't here.
    fn waits_for_words(&self, saying: &Saying, cx: &mut Cx<'_>) -> bool {
        let title = match (&saying.what, &saying.place) {
            (What::Card(_, None), Place::Card { card, .. }) => !self.cards.contains_key(card),
            _ => false,
        };
        let account = cx.accounts.account(self.number);
        let nameless = account.is_some_and(|account| {
            let who = saying.who.as_ref();
            who.is_some_and(|who| is_nameless(account, who))
        });
        if nameless && let Some(who) = saying.who.clone() {
            let dos = cx.accounts.ask_names(self.number, vec![who]);
            cx.step.dos.extend(dos);
        }
        title || nameless
    }

    fn show(&mut self, saying: &Saying, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let (said, when) = self.words_of(saying, account);
        let settings = &cx.shared.settings;
        let name = cx.shared.many.then(|| account.name());
        let (title, body) = said.within(settings.content, saying.kind, name);
        let cue = match (saying.kind, saying.reason) {
            (Kind::Ring, _) => Cue::Ring,
            (_, Some(Reason::Message | Reason::Follow)) | (Kind::Message, None) => Cue::Message,
            _ => Cue::Mention,
        };
        let ticks = cx.now.ticks;
        let rests = |last: u64| ticks < last + HUSH;
        let hushed = cue != Cue::Ring && cx.shared.last_cue.is_some_and(rests);
        let cue = Some(cue).filter(|cue| settings.sounds.has(*cue) && !hushed);
        if cue.is_some() {
            cx.shared.last_cue = Some(ticks);
        }
        let group = match (&saying.place, saying.place.channel()) {
            (Place::Thread { thread, .. }, _) => format!("thread:{thread}"),
            (_, Some(channel)) => format!("channel:{channel}"),
            _ => saying.id.split(':').next().unwrap_or_default().to_owned(),
        };
        let notice = Notice {
            id: format!("{}{}", self.prefix, saying.id),
            account: self.number,
            kind: saying.kind,
            place: saying.place.clone(),
            title,
            body,
            when: when.filter(|_| settings.content == crate::Content::Full),
            group: format!("{}{group}", self.prefix),
            cue,
            until: saying.until,
        };
        self.decide(&saying.id, server);
        if let Some(book) = &mut self.book {
            book.show(Shown {
                id: saying.id.clone(),
                place: saying.place.clone(),
                at: saying.at,
                seq: saying.seq,
                until: saying.until,
            });
        }
        done(saying, Outcome::Shown(Box::new(notice.clone())), cx.step);
        cx.step.shows.push(notice);
    }

    fn words_of(&self, saying: &Saying, account: &Account) -> (Said, Option<i64>) {
        let who = saying.who.as_ref();
        let who = who.map_or("Someone", |who| name(account, who));
        let thread = matches!(saying.place, Place::Thread { .. });
        let place = saying.place.channel();
        let place = place.and_then(|channel| words::place(account, channel, thread));
        let from = words::from(who, place.as_deref());
        let hidden = |title: String, body: String, plain: String| Said {
            plain: (title.clone(), plain),
            title,
            body,
        };
        // A title of a meeting or a card is content too.
        let named = |title: &str, rest: &str, thing: &str| Said {
            title: format!("{title} {rest}"),
            body: String::new(),
            plain: (format!("{thing} {rest}"), String::new()),
        };
        let mut when = None;
        let said = match &saying.what {
            What::Message(message) => {
                let plain = match saying.kind {
                    _ if message.mentions_me => "Mentioned you",
                    Kind::Thread => "New reply",
                    _ => "New message",
                };
                hidden(from, words::text(message), plain.into())
            }
            What::Many(count) => {
                let title = match (&saying.who, place) {
                    (None, Some(place)) => place,
                    _ => from,
                };
                Said::open(title, format!("{count} new messages"))
            }
            What::Ring(kind) => {
                let kind = match kind {
                    CallKind::Voice => "Voice call",
                    CallKind::Video => "Video call",
                };
                let place = place.map(|place| format!("{kind} in {place}"));
                let body = place.unwrap_or_else(|| kind.to_owned());
                Said::open(format!("{who} is calling"), body)
            }
            What::Missed => {
                let place = place.map(|place| format!("In {place}"));
                Said::open(words::deed(who, Deed::Called), place.unwrap_or_default())
            }
            What::Planned(meeting) => {
                when = Some(meeting.starts_at);
                let mut said = named(&meeting.title, "is planned", "A meeting");
                said.body = "You are invited.".into();
                said.plain.1.clone_from(&said.body);
                said
            }
            What::Moved(meeting) => {
                when = Some(meeting.starts_at);
                named(&meeting.title, "has another time", "A meeting")
            }
            What::Opened(meeting) => {
                let mut said = named(&meeting.title, "is open", "A meeting");
                said.body = "You can join now.".into();
                said.plain.1.clone_from(&said.body);
                said
            }
            What::Cancelled(meeting) => named(&meeting.title, "is cancelled", "A meeting"),
            What::Meeting(meeting) => named(&meeting.title, "has news", "A meeting"),
            What::Knocks(title) => {
                let body = format!("They wait at the door of {title}.");
                let plain = "They wait at the door of a meeting.".to_owned();
                let body = if title.is_empty() { plain.clone() } else { body };
                hidden(format!("{who} wants to join"), body, plain)
            }
            What::Card(deed, title) => {
                let known = match &saying.place {
                    Place::Card { card, .. } => self.cards.get(card),
                    _ => None,
                };
                let title = title.as_ref().or(known).map(|title| words::cut(title));
                let title = title.unwrap_or_default();
                hidden(words::deed(who, *deed), title, String::new())
            }
            What::SomeCard(title) => {
                let title = words::cut(title);
                hidden("There is news on a card".into(), title, String::new())
            }
            What::Review(one) => {
                let item = &one.item;
                let body = format!("{}#{}: {}", item.repository, item.number, item.title);
                let title = words::waits(one.reason).to_owned();
                hidden(title, words::cut(&body), String::new())
            }
            What::Lost(service) => {
                let service = words::service(*service);
                let title = format!("{service} has to be connected again");
                Said::open(title, "Open the settings to connect it.".into())
            }
        };
        (said, when)
    }

    // Pushes on a phone.

    /// Asks what a push was about. It needs no live connection.
    pub fn woken(&mut self, wake: Option<Id>, cx: &mut Cx<'_>) {
        let question = GetWake { wake: wake.clone() };
        match cx.accounts.ask(self.number, &question) {
            Some((ticket, dos)) => {
                cx.step.dos.extend(dos);
                self.asks.insert(ticket, Asked::Wake(wake));
            }
            None => cx.step.woken.push((wake, Outcome::Unreachable)),
        }
    }

    fn woken_by(&mut self, wake: Option<Id>, answer: &Result<String, Failure>, cx: &mut Cx<'_>) {
        let found = match answer {
            Ok(text) => read::<GetWake>(text).flatten(),
            Err(failure) => {
                cx.step.woken.push((wake, unreached(failure)));
                return;
            }
        };
        let Some(woken) = found else {
            cx.step.woken.push((wake, Outcome::Nothing));
            return;
        };
        let number = self.number;
        let subject = woken.subject.clone();
        let accounts = &mut *cx.accounts;
        let asked = match woken.kind {
            NoticeKind::Message => {
                let messages = vec![subject];
                accounts.ask(number, &MessagesById { messages })
            }
            NoticeKind::Ring | NoticeKind::MissedCall => {
                accounts.ask(number, &GetCall { call: subject })
            }
            NoticeKind::Meeting => accounts.ask(number, &GetMeeting { meeting: subject }),
            NoticeKind::Card => accounts.ask(number, &board::GetCard { card: subject }),
            NoticeKind::Review => accounts.ask(number, &github::GetWaiting { entry: subject }),
            NoticeKind::Connection => accounts.ask(number, &Connections {}),
        };
        match asked {
            Some((ticket, dos)) => {
                cx.step.dos.extend(dos);
                self.asks
                    .insert(ticket, Asked::About(wake, Box::new(woken)));
            }
            None => cx.step.woken.push((wake, Outcome::Unreachable)),
        }
    }

    fn woken_about(
        &mut self,
        wake: Option<Id>,
        woken: &Woken,
        answer: &Result<String, Failure>,
        cx: &mut Cx<'_>,
    ) {
        let saying = match answer {
            Ok(text) => self.about(woken, text, &wake, cx),
            Err(failure) => {
                cx.step.woken.push((wake, unreached(failure)));
                return;
            }
        };
        match saying {
            Some(saying) => {
                let saying = Saying {
                    reason: None,
                    at: woken.at,
                    wake: Some(wake),
                    ..saying
                };
                self.offer(saying, cx);
            }
            None => cx.step.woken.push((wake, Outcome::Nothing)),
        }
    }

    /// Nothing if it is over, or nobody may see it any more.
    fn about(
        &self,
        woken: &Woken,
        text: &str,
        wake: &Option<Id>,
        cx: &Cx<'_>,
    ) -> Option<Saying> {
        let subject = &woken.subject;
        let reason = Reason::Mention;
        match woken.kind {
            NoticeKind::Message => {
                let message = read::<MessagesById>(text)?.into_iter().next()?;
                if !is_news(&message, &self.me) {
                    return None;
                }
                let (channel, own) = (message.channel.clone(), Some(message.id.clone()));
                let (kind, place) = match message.thread.clone() {
                    Some(thread) => {
                        let place = Place::Thread {
                            channel,
                            thread,
                            message: own,
                        };
                        (Kind::Thread, place)
                    }
                    None => {
                        let kind = if message.mentions_me {
                            Kind::Mention
                        } else {
                            Kind::Message
                        };
                        let place = Place::Channel {
                            channel,
                            message: own,
                        };
                        (kind, place)
                    }
                };
                let id = format!("message:{}", message.id);
                let seq = match kind {
                    Kind::Thread if message.mentions_me => -1,
                    Kind::Thread => 0,
                    _ => message.seq,
                };
                Some(Saying {
                    who: Some(message.author.clone()),
                    seq,
                    what: What::Message(Box::new(message)),
                    ..self.say(id, kind, reason, place, What::Missed)
                })
            }
            NoticeKind::Ring => {
                let call = read::<GetCall>(text)?;
                let rings = call.status != CallStatus::Ended && call.ringing.contains(&self.me);
                let place = Place::Call {
                    call: call.id.clone(),
                    channel: call.channel.clone(),
                };
                let id = format!("ring:{}", call.id);
                let what = What::Ring(call.kind);
                // It rings only for what is left of its time.
                let left = (woken.at + RING_MS - cx.server(self.number)).min(RING_MS);
                let _ = wake;
                rings.then(|| Saying {
                    who: Some(call.initiator),
                    until: Some(cx.now.unix + left),
                    ..self.say(id, Kind::Ring, Reason::Call, place, what)
                })
            }
            NoticeKind::MissedCall => {
                let call = read::<GetCall>(text)?;
                let place = Place::Call {
                    call: call.id.clone(),
                    channel: call.channel.clone(),
                };
                let id = format!("missed:{subject}");
                Some(Saying {
                    who: Some(call.initiator),
                    ..self.say(id, Kind::MissedCall, reason, place, What::Missed)
                })
            }
            NoticeKind::Meeting => {
                let meeting = Box::new(read::<GetMeeting>(text)?);
                let decided = |key: &str| {
                    let id = format!("meeting:{subject}:{key}");
                    let book = self.book.as_ref();
                    book.is_some_and(|book| book.is_decided(&id, woken.at))
                };
                let starts = meeting.starts_at.to_string();
                let (key, what) = match meeting.status {
                    MeetingStatus::Open if !decided("open") => {
                        ("open".to_owned(), What::Opened(meeting))
                    }
                    MeetingStatus::Scheduled if !decided(&starts) => {
                        (starts, What::Planned(meeting))
                    }
                    MeetingStatus::Cancelled => ("cancelled".to_owned(), What::Cancelled(meeting)),
                    MeetingStatus::Ended => return None,
                    // Such as someone at the door. The push doesn't say it.
                    _ => (woken.at.to_string(), What::Meeting(meeting)),
                };
                let place = Place::Meeting {
                    meeting: subject.clone(),
                };
                let id = format!("meeting:{subject}:{key}");
                Some(self.say(id, Kind::Meeting, reason, place, what))
            }
            NoticeKind::Card => {
                let card = read::<board::GetCard>(text)?;
                let place = Place::Card {
                    board: Some(card.board),
                    card: subject.clone(),
                };
                let what = What::SomeCard(card.summary.title);
                Some(self.say(format!("card:{subject}"), Kind::Card, reason, place, what))
            }
            NoticeKind::Review => {
                let one = read::<github::GetWaiting>(text)??;
                let place = Place::Review {
                    repository: one.item.repository.clone(),
                    number: one.item.number,
                };
                let id = review(&one.item);
                let what = What::Review(Box::new(one));
                Some(self.say(id, Kind::Review, reason, place, what))
            }
            NoticeKind::Connection => {
                let all = read::<Connections>(text)?;
                let one = all.iter().find(|one| one.id.as_ref() == Some(subject))?;
                let what = What::Lost(one.service);
                let place = Place::Connections;
                Some(self.say(lost(one)?, Kind::Connection, reason, place, what))
            }
        }
    }

    // What someone does.

    pub fn sent(&mut self, op: Id) {
        self.marks.insert(op);
    }

    /// Something of this account is in front of someone.
    pub fn saw(&mut self, place: &Place, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(book) = &mut self.book else { return };
        let mut seen = vec![];
        for item in &book.items {
            if place.shows(&item.place) && !book.is_seen(&item.id, item.at) {
                seen.push(item.id.clone());
            }
        }
        for id in &seen {
            book.see(id, server);
            self.dirty = true;
            cx.step.changed = true;
        }
    }

    /// Marks entries that aren't in the chat, by their own ID.
    pub fn see(&mut self, ids: &[String], cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(book) = &mut self.book else { return };
        for id in ids {
            book.see(id, server);
        }
        self.dirty = true;
        cx.step.changed = true;
        self.hide(cx, |one| ids.contains(&one.id));
    }

    /// Someone clicked on a notice, or put it away. Returns where it leads.
    pub fn touched(&mut self, id: &str, cx: &mut Cx<'_>) -> Option<Place> {
        let shown = &self.book.as_ref()?.shown;
        let place = shown.iter().find(|one| one.id == id)?.place.clone();
        self.hide(cx, |one| one.id == id);
        Some(place)
    }

    // What ends.

    fn lose_channel(&mut self, channel: &Id, cx: &mut Cx<'_>) {
        self.watched.remove(channel);
        self.words.remove(channel);
        self.threads.retain(|one| one.root.channel != *channel);
        self.said.retain(|_, message| message.channel != *channel);
        let own = |place: &Place| place.channel() == Some(channel);
        for saying in self.sayings.extract_if(.., |one| own(&one.place)) {
            done(&saying, Outcome::Nothing, cx.step);
        }
        self.calls.retain(|id, call| {
            let gone = call.channel.as_ref() == Some(channel);
            if gone {
                self.rung.remove(id);
            }
            !gone
        });
        if let Some(book) = &mut self.book {
            book.items.retain(|item| !own(&item.place));
        }
        self.hide(cx, |one| own(&one.place));
        self.dirty = true;
        cx.step.changed = true;
    }

    /// The workspace is gone. Nothing of it stays, and answers that are on their way are for
    /// nobody.
    fn lose(&mut self, cx: &mut Cx<'_>) {
        for reader in [self.calls_reader.take(), self.meetings_reader.take()] {
            self.unfollow(reader, cx);
        }
        for saying in mem::take(&mut self.sayings) {
            done(&saying, Outcome::Nothing, cx.step);
        }
        self.begun = false;
        self.asked_queue = false;
        self.asked_files = false;
        self.watched.clear();
        self.threads.clear();
        self.more_threads = false;
        self.threads_due = None;
        self.said.clear();
        self.words.clear();
        self.calls.clear();
        self.rung.clear();
        self.declined.clear();
        self.meetings.clear();
        self.knocks.clear();
        self.queue = None;
        self.connections = None;
        self.files.clear();
        self.cards.clear();
        self.asks
            .retain(|_, asked| !matches!(asked, Asked::Own(_)));
        self.todo.clear();
        self.choices = Choices::default();
        self.round += 1;
        if let Some(book) = &mut self.book {
            book.items.clear();
        }
        self.dirty = true;
        self.hide(cx, |_| true);
        cx.step.changed = true;
    }

    /// The account is gone from this device, and its store with it.
    pub fn leave(mut self, step: &mut Step) {
        for saying in mem::take(&mut self.sayings) {
            done(&saying, Outcome::Nothing, step);
        }
        for asked in self.asks.into_values() {
            if let Asked::Wake(wake) | Asked::About(wake, _) = asked {
                step.woken.push((wake, Outcome::Nothing));
            }
        }
        let shown = self.book.into_iter().flat_map(|book| book.shown);
        let hides = shown.map(|one| format!("{}{}", self.prefix, one.id));
        step.hides.extend(hides);
        step.changed = true;
    }

    fn save(&mut self, cx: &mut Cx<'_>) {
        let ticks = cx.now.ticks;
        let note = self.noted.is_some_and(|at| ticks >= at + NOTE);
        if let Some(book) = self.book.as_ref().filter(|_| self.dirty || note) {
            let work = Work::Keep(Box::new(book.clone()));
            cx.step.jobs.push(self.job(work));
            self.dirty = false;
            self.noted = None;
        }
    }

    /// When something is due, by the clock that nobody can set.
    pub fn due(&self, now: Now, server: i64) -> Option<u64> {
        let after = |at: i64, clock: i64| {
            let after = u64::try_from(at.saturating_sub(clock)).unwrap_or(0);
            now.ticks.saturating_add(after)
        };
        let shown = self.book.iter().flat_map(|book| &book.shown);
        let over = shown.filter_map(|one| one.until).min();
        let known = self.book.is_some() && self.choices.is_known();
        let sayings = self.sayings.iter().filter(|_| self.book.is_some());
        let name = sayings.map(|one| one.give_up).min();
        [
            self.reopen,
            self.threads_due.filter(|_| known),
            (!self.todo.is_empty() && self.pause > now.ticks).then_some(self.pause),
            name.filter(|at| *at > now.ticks),
            over.map(|at| after(at, now.unix)),
            self.choices.next_change(server).map(|at| after(at, server)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

pub(crate) fn is_nameless(account: &Account, who: &Id) -> bool {
    // `called` has a word for everyone else, also for whoever has left.
    account.lists.called(who) == "…"
}

pub(crate) fn name<'a>(account: &'a Account, who: &Id) -> &'a str {
    if is_nameless(account, who) {
        "Someone"
    } else {
        account.lists.called(who)
    }
}

fn knock(one: &Waiting) -> String {
    format!("knock:{}:{}:{}", one.meeting, one.user, one.requested_at)
}

/// Whether a message is news for this person. A line such as "pinned a message" is quiet.
pub(crate) fn is_news(message: &Message, me: &Id) -> bool {
    message.author != *me && message.deleted_at.is_none() && message.system.is_none()
}

fn unreached(failure: &Failure) -> Outcome {
    match failure.code {
        Code::Denied | Code::NotFound | Code::SignInRequired => Outcome::Nothing,
        _ => Outcome::Unreachable,
    }
}

/// The push that this was for has its answer.
fn done(saying: &Saying, outcome: Outcome, step: &mut Step) {
    if let Some(wake) = &saying.wake {
        step.woken.push((wake.clone(), outcome));
    }
}
