//! The notices of one account. It hears what its connection says, asks for what is new, and
//! decides about each thing once.

mod news;
mod offer;
mod woken;

use std::{
    collections::VecDeque,
    hash::{DefaultHasher, Hash, Hasher},
    mem,
};

use aulora_account::{Do, Now, Standing};
use aulora_api::{
    Code, Failure, Id,
    access::{Section, SectionState},
    board::{self, CardTitle, CardTitles},
    calls::{CallKind, CallStatus, GetCall, RING_MS},
    chat::{
        Anchor, Followed, GetLooseReplies, GetThread, History, LooseReplies, MAX_MESSAGES, Message,
        MessagesById, SeeThread, ThreadCursor, ThreadPage, ThreadView, Threads, Window,
    },
    connections::{Connections, Service, State},
    files, github,
    meetings::{GetMeeting, MeetingStatus, WaitingKind, WaitingState},
    notifications::{
        Deed, ForYou, GetPreferences, GetWake, GoneNotice, NoticeKind, Preferences, Reason,
        SeenForYou, SeenNotices, Waits, WaitsChange, Woken,
    },
    people::{Choice, GetStatus},
};
use aulora_api_client::{News, Reader};
use aulora_client_chat::unread::Total;
use serde_json::Value;

use crate::{
    Choices, Cue, Host, Job, Kind, Known, Notice, Outcome, Place, Settings, Step, View,
    book::{Book, OWN, Shown, Work},
    notices::mark,
    short::{
        self, Call, CallChange, Calls, Card, Connection, FileNotice, Meeting, MeetingChange,
        Meetings, OnCard, Queue, Queued, Status, Waiting, WaitingChange, parse, read,
    },
    table::{Table, sort},
    waits::{Kept, Seeing},
    words::{self, Said},
};

/// What is older isn't announced. It still waits in the list and counts.
const FRESH: i64 = 10 * 60_000;
/// More than this at once are one notice.
const GROUP: usize = 3;
/// How many messages are looked at for a mention, in a channel or a thread where many came at once.
const BURST: usize = 400;
/// Several threads often change together.
const SOON: u64 = 300;
/// Something changed in a channel, perhaps a reply in a thread.
const PERHAPS: u64 = 2_000;
/// The store can't be read, and notices go on without what it has. How long until the next try.
const LATER: u64 = 30_000;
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
/// How many more pages of threads are looked through for one whose mention still stands in a notice.
const CHASE: u8 = 4;
/// How often everything in an open list is asked for again. An edit is told only to those who have
/// that conversation open.
const RENEW: u64 = 60_000;

/// What all accounts share.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    pub settings: Settings,
    pub front: Vec<View>,
    /// How many minutes the local time is ahead of UTC.
    pub zone: i32,
    pub last_cue: Option<u64>,
}

/// What one call works with.
pub(crate) struct Cx<'a> {
    pub accounts: &'a mut dyn Host,
    pub shared: &'a mut Shared,
    pub step: &'a mut Step,
    pub now: Now,
}

impl Cx<'_> {
    /// The server's time, or this device's until the server said it.
    pub(crate) fn server(&self, number: u64) -> i64 {
        let account = self.accounts.account(number);
        let time = account.and_then(|account| account.server_time(self.now.ticks));
        time.unwrap_or(self.now.unix)
    }
}

/// The newest messages of a channel or a thread, and the way back to a mention before them.
#[derive(Clone, Debug, Default, PartialEq)]
struct Burst {
    /// The newest ones, and of those before them only what names this person or everyone.
    messages: Vec<Message>,
    /// Where the next page ends.
    before: Option<i64>,
    looked: usize,
    /// How much had changed here when the first of these pages was asked for: see [`One::stirs`].
    since: Option<u32>,
}

impl Burst {
    /// What to ask for next, and how many. Most of the time a few are enough.
    fn next(&self) -> (Anchor, Option<u32>) {
        self.before.map_or((Anchor::Newest, Some(20)), |seq| {
            (Anchor::Before(seq), None)
        })
    }

    /// Takes a page in. Returns the oldest message on it, by its place and its time, if there are
    /// older ones to look at.
    fn add(&mut self, window: Window) -> Option<(i64, i64)> {
        let mut page = window.messages;
        self.looked += page.len();
        let goes_on = window.older && self.looked < BURST;
        let oldest = page.first().map(|first| (first.seq, first.at));
        if self.before.is_some() {
            page.retain(names);
        }
        page.append(&mut self.messages);
        self.messages = page;
        oldest.filter(|_| goes_on)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Question {
    /// Answers of an older round don't count any more.
    Preferences(u32, Option<Id>),
    Status,
    /// What is new in a channel, to announce it, and what is here of it.
    News(Id, Burst),
    /// What waits in a channel, for the list. The number is that of the question.
    Waiting(Id, u32),
    /// Whether these messages are still there.
    Still(Vec<Id>),
    Threads,
    /// The threads after this one, for replies after this time. See [`One::look_behind`].
    Behind(ThreadCursor, i64),
    /// The threads after this one, for someone who wants to see older ones. An answer with
    /// another number than [`One::pages`] is for a list that nobody sees any more.
    Older(ThreadCursor, u32),
    /// What was replied after this time. The flag says whether someone named this person
    /// and they haven't seen it. The number is that of the question.
    Thread(Id, i64, bool, u32, Burst),
    /// Up to where a thread is seen, whose last reply came at this time when someone said so. What
    /// came since can be more than one page. Then this looks before that message.
    See(Id, i64, Option<i64>),
    /// Replies of a channel to announce, if they are still there. Something has changed since they
    /// were asked for.
    Replies(Id, Vec<(Reason, Message)>),
    /// Replies in the threads of a channel that this person has nothing to do with.
    Loose(Id),
    /// What these are called.
    Cards(Vec<Id>),
    /// One of the list that isn't among those that still matter.
    Meeting(Id),
    /// What waits at GitHub.
    Queue,
    Connections,
    Files,
    /// What the system may still show and is over.
    Over,
}

impl Question {
    /// A number for each of those whose answer is all that there is of something.
    const fn whole(&self) -> Option<usize> {
        match self {
            Self::Status => Some(0),
            Self::Threads => Some(1),
            Self::Queue => Some(2),
            Self::Connections => Some(3),
            Self::Files => Some(4),
            _ => None,
        }
    }
}

enum Asked {
    /// With how much had changed by then: see [`One::stirs`].
    Own(Question, u32),
    /// The same as [`Question::Over`], for a silent push with this ID.
    Hush(Option<Id>),
    /// What a push was about.
    Wake(Option<Id>),
    About(Option<Id>, Box<Woken>),
}

/// What is over, and the silent pushes that asked, until the book is here.
#[derive(Default)]
struct Over {
    notices: Vec<GoneNotice>,
    wakes: Vec<Option<Id>>,
}

/// What is known of a channel's counts.
#[derive(Debug)]
struct Watched {
    /// What was said until this time is no news.
    since: i64,
    /// Everything up to this message was looked at. Two can have the same time.
    looked: i64,
    /// The question for everything up to this message is on its way.
    asking: Option<i64>,
    read: i64,
    unread: u32,
    threads: u32,
    /// The last message in the channel itself, and the last event about its counts.
    last: i64,
    cursor: i64,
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
    Review(Box<Queued>),
    Lost(Service),
    /// The app's own title and words.
    Own(String, String),
}

pub(crate) struct One {
    pub number: u64,
    pub me: Id,
    /// Comes before every ID of a notice.
    prefix: String,
    pub(crate) book: Option<Book>,
    pub(crate) dirty: bool,
    /// The cursor moved since the last save, at that time.
    noted: Option<u64>,
    /// The store has said what it has. Before that nothing takes the place of it.
    pub(crate) is_read: bool,
    /// When to try to read the book again, and how often that failed.
    reopen: Option<u64>,
    tries: u8,
    /// When this began to listen, by the server's clock.
    begins: Option<i64>,
    /// Events of the person's own stream from before the book was here.
    early: Vec<(i64, String, Option<Value>)>,
    /// The same for what another process of the app left.
    left: Option<Book>,
    /// The next save has something of that in it, and how many of those saves aren't done.
    takes_in: bool,
    taking: u32,
    over: Over,
    head: Option<i64>,
    list_reader: Option<Reader>,
    calls_reader: Option<Reader>,
    meetings_reader: Option<Reader>,
    pub(crate) begun: bool,
    asked_queue: bool,
    asked_files: bool,
    pub(crate) choices: Choices,
    round: u32,
    watched: Table<Id, Watched>,
    pub(crate) threads: Vec<Followed>,
    /// Those that someone asked for, after the first page.
    pub(crate) older: Option<Vec<Followed>>,
    /// Those that take their place, after the first page has changed, and how many they have to be.
    renewing: Option<(Vec<Followed>, usize)>,
    pages: u32,
    /// Where the next page begins, and where the second one does.
    pub(crate) next: Option<ThreadCursor>,
    second: Option<ThreadCursor>,
    threads_due: Option<u64>,
    /// Replies up to this time were looked at.
    threads_looked: Option<i64>,
    /// The same for the threads that aren't on the first page.
    behind_looked: i64,
    /// The channels that someone wants everything of, and up to where their replies were
    /// looked at. Nothing until the server said where that is.
    loose: Table<Id, Option<i64>>,
    /// Those of them that may have new ones.
    loose_due: Table<Id, ()>,
    /// Grows with whatever the server says of a channel's counts, or of all threads. An answer that
    /// was asked for before that can have a reply that is deleted by now.
    stirs: u32,
    /// What it was for each channel then, and for the threads.
    stirred: Table<Id, u32>,
    threads_at: u32,
    /// Threads with a mention in a notice, and its time, that no page of threads had yet since the
    /// first one was read. And how many more pages are looked at for them.
    chase: Vec<(Id, i64)>,
    chasing: u8,
    /// The last thing that was said to this person in a thread.
    pub(crate) said: Table<Id, LastSaid>,
    /// For the list: what waits in a channel, and the counts that it belongs to.
    pub(crate) words: Table<Id, Words>,
    /// The last question about any of these words, and when to ask for all of them again.
    turn: u32,
    renew_due: Option<u64>,
    pub(crate) calls: Table<Id, Call>,
    /// Since when a call rings, or rang, for this person.
    rung: Table<Id, i64>,
    declined: Table<Id, ()>,
    pub(crate) meetings: Table<Id, Meeting>,
    pub(crate) knocks: Table<Id, Vec<Waiting>>,
    pub(crate) queue: Option<Vec<Queued>>,
    /// The reviews that somebody asked for, by the last answer that GitHub had a part in.
    requested: Option<Vec<String>>,
    pub(crate) connections: Option<Vec<Connection>>,
    pub(crate) files: Vec<FileNotice>,
    /// Nothing is announced of a card without its title.
    pub(crate) cards: Table<Id, CardTitle>,
    /// Meetings of the list that are over or cancelled.
    past: Table<Id, Meeting>,
    /// The server's list. Nothing until it has said it.
    pub(crate) waits: Option<Vec<Waits>>,
    pub(crate) seeing: Vec<Seeing>,
    /// The list of an earlier run, or of the last time that it was whole.
    pub(crate) kept: Kept,
    pub(crate) keep_due: Option<u64>,
    /// This run of the app has had the whole list.
    pub(crate) settled: bool,
    asks: Table<u64, Asked>,
    /// Of each [`Question::whole`], the first ticket whose answer still counts: that of the last
    /// question with an answer, or a later one. See [`One::other_queue`].
    newest: [u64; 5],
    todo: VecDeque<Question>,
    /// No question before this.
    pause: u64,
    /// Waiting for a name, for the choices or for the book.
    sayings: Vec<Saying>,
    /// Marks on their way to the server.
    marks: Table<Id, ()>,
    pub(crate) listed: bool,
    /// The numbers that the app has drawn.
    drawn: Total,
    /// See [`outside`].
    outside: (usize, Option<i64>),
    /// What the account knew at the last look.
    known: u64,
    /// When the server was last heard.
    pub(crate) heard: Option<i64>,
}

/// What the words of a channel were asked for. With anything else here, they are from before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Seen {
    read: i64,
    pub unread: u32,
    pub mentions: u32,
    pub last_at: Option<i64>,
    last_seq: Option<i64>,
    /// Moves on with each message, also with one that is deleted. The numbers stop at a hundred.
    cursor: i64,
}

/// What waits in a channel, for the list.
#[derive(Debug)]
pub(crate) struct Words {
    /// The channel's counts now.
    pub seen: Seen,
    /// The question that they were asked for with last. No other answer counts. Nothing if they
    /// have to be asked for.
    turn: Option<u32>,
    /// The first that they haven't read. Until the answer is here, those from before.
    pub messages: Vec<Message>,
}

impl Words {
    fn new(seen: Seen, messages: Vec<Message>) -> Self {
        Self {
            seen,
            turn: None,
            messages,
        }
    }

    /// Up to where the channel is read once all of this is seen, also what comes after the
    /// messages here.
    pub fn until(&self) -> Option<i64> {
        let last = self.messages.last().map(|message| message.seq);
        self.seen.last_seq.or(last)
    }
}

/// How many replies a thread has, and when the last one came.
type Replied = (u32, i64);

/// The last thing that was said to this person in a thread.
#[derive(Debug)]
pub(crate) struct LastSaid {
    /// How the thread was when this was asked for.
    of: Replied,
    /// As for [`Words`].
    turn: Option<u32>,
    pub message: Option<Message>,
}

pub(crate) fn has(account: &dyn Known, section: Section) -> bool {
    let me = account.lists().me();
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

pub(crate) fn review(item: &short::Item) -> String {
    format!("review:{}#{}", item.repository, item.number)
}

pub(crate) fn lost(connection: &Connection) -> Option<String> {
    let id = connection.id.as_ref().map_or("", Id::as_str);
    (connection.state == State::Lost).then(|| {
        // Another connection of the same service is another thing.
        format!("connection:{}:{id}", words::service(connection.service))
    })
}

/// How the ID of each notice of this account begins, on every device and in every run.
pub(crate) fn prefix(account: &dyn Known) -> String {
    format!("{}/{}/", account.host(), account.user())
}

impl One {
    pub fn new(number: u64, account: &dyn Known, step: &mut Step) -> Self {
        let me = account.user().clone();
        let this = Self {
            number,
            prefix: prefix(account),
            me,
            book: None,
            dirty: false,
            noted: None,
            is_read: false,
            reopen: None,
            tries: 0,
            begins: None,
            early: vec![],
            left: None,
            takes_in: false,
            taking: 0,
            over: Over::default(),
            head: None,
            list_reader: None,
            calls_reader: None,
            meetings_reader: None,
            begun: false,
            asked_queue: false,
            asked_files: false,
            choices: Choices::default(),
            round: 0,
            watched: Table::default(),
            threads: vec![],
            older: None,
            renewing: None,
            pages: 0,
            next: None,
            second: None,
            threads_due: None,
            threads_looked: None,
            behind_looked: 0,
            loose: Table::default(),
            loose_due: Table::default(),
            stirs: 0,
            stirred: Table::default(),
            threads_at: 0,
            chase: vec![],
            chasing: 0,
            said: Table::default(),
            words: Table::default(),
            turn: 0,
            renew_due: None,
            calls: Table::default(),
            rung: Table::default(),
            declined: Table::default(),
            meetings: Table::default(),
            knocks: Table::default(),
            queue: None,
            requested: None,
            connections: None,
            files: vec![],
            cards: Table::default(),
            past: Table::default(),
            waits: None,
            seeing: vec![],
            kept: Kept::default(),
            keep_due: None,
            settled: false,
            asks: Table::default(),
            newest: [0; 5],
            todo: VecDeque::new(),
            pause: 0,
            sayings: vec![],
            marks: Table::default(),
            listed: false,
            drawn: Total::default(),
            outside: (0, None),
            known: 0,
            heard: None,
        };
        this.open(step);
        this
    }

    pub(crate) fn job(&self, work: Work) -> Job {
        Job {
            account: self.number,
            me: self.me.clone(),
            work,
            takes_in: false,
        }
    }

    /// Something is on screen, in the list, or waits to be shown.
    fn has_any(&self) -> bool {
        let book = self.book.as_ref();
        !self.sayings.is_empty()
            || self.kept.at.is_some()
            || book.is_some_and(|book| !book.shown.is_empty())
    }

    /// Reads the book.
    fn open(&self, step: &mut Step) {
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
        let own = |asked: &Asked| matches!(asked, Asked::Own(..));
        let asks = self.asks.values().any(own) || !self.todo.is_empty();
        !self.begun || self.waits.is_none() || asks
    }

    /// The threads are asked for again soon.
    pub(crate) fn looks_at_threads(&self) -> bool {
        self.threads_due.is_some()
    }

    // What happened.

    pub fn opened(&mut self, book: Option<Box<Book>>, list: Kept, cx: &mut Cx<'_>) {
        if self.is_read {
            return;
        }
        let Some(book) = book else {
            let is_late = self.tries >= 2;
            self.tries = self.tries.saturating_add(1);
            self.reopen = Some(cx.now.ticks + if is_late { LATER } else { AGAIN });
            if is_late && self.book.is_none() {
                // Notices don't wait any longer. Until it can be read, this lasts as long as the app.
                self.begin_with(Book::default(), list, cx);
            }
            return;
        };
        self.is_read = true;
        self.reopen = None;
        if self.book.is_some() {
            self.found_late(*book, list, cx);
        } else {
            self.begin_with(*book, list, cx);
        }
    }

    /// The store can be read now, and what it has was never here. What was decided since then
    /// stays.
    fn found_late(&mut self, mut found: Book, list: Kept, cx: &mut Cx<'_>) {
        let Some(book) = &mut self.book else {
            return;
        };
        // As in [`One::begin_with`], but the app can have said the same again by now.
        let shown = mem::take(&mut found.shown).into_iter();
        let (own, shown): (Vec<_>, Vec<_>) = shown.partition(|one| one.id.starts_with(OWN));
        found.shown = shown;
        let gone = own
            .into_iter()
            .filter(|old| book.shown.iter().all(|one| one.id != old.id));
        let hides = gone.map(|one| format!("{}{}", self.prefix, one.id));
        cx.step.hides.extend(hides);
        book.cursor = book.cursor.or(found.cursor);
        book.join(found);
        self.dirty = true;
        // The marks in it are still to be sent, and then it is stored as it is now.
        self.kept_before(list);
        self.touch(cx);
        self.keep_list(cx);
        cx.step.changed = true;
    }

    fn begin_with(&mut self, book: Book, list: Kept, cx: &mut Cx<'_>) {
        self.book = Some(book);
        self.kept_before(list);
        // The app knows only in memory what it said, so after a crash nobody could take these
        // back. It says again what still holds.
        self.hide(cx, |one| one.id.starts_with(OWN));
        if let (Some(book), Some(left)) = (&mut self.book, self.left.take()) {
            book.join(left);
            self.dirty = true;
            self.takes_in = true;
        }
        self.end_over(cx);
        if let Some(head) = self.head.take() {
            self.starts_at(head);
        }
        for (seq, kind, data) in mem::take(&mut self.early) {
            self.own_event(seq, &kind, data.as_ref(), cx);
        }
        cx.step.changed = true;
    }

    /// What another process of the app left. Before the book is here, it waits.
    pub fn take_over(&mut self, ledger: &str) {
        let left = Book::of_ledger(ledger);
        match &mut self.book {
            Some(book) => {
                book.join(left);
                self.dirty = true;
                self.takes_in = true;
            }
            None => self.left.get_or_insert_default().join(left),
        }
    }

    /// A save with something of that in it is done. Nobody else has to keep it any more once
    /// all of them are.
    pub fn took_in(&mut self, step: &mut Step) {
        self.taking = self.taking.saturating_sub(1);
        if self.taking == 0 && !self.takes_in && self.left.is_none() {
            step.taken.push(self.number);
        }
    }

    /// The person's own stream begins anew after this event. What was said about cards before
    /// that is in the server's list.
    fn starts_at(&mut self, head: i64) {
        let Some(book) = &mut self.book else {
            self.head = Some(head);
            return;
        };
        if book.cursor.is_none_or(|cursor| cursor < head) {
            book.cursor = Some(head);
            self.dirty = true;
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
            self.touch(cx);
        }
        match news {
            News::Welcome { .. } => {
                self.pause = 0;
                if !self.is_read {
                    // The server allows the store to be read again, and that takes a moment.
                    self.reopen = Some(cx.now.ticks + SOON);
                }
            }
            News::Snapshot { stream, head, data } => {
                if *stream == self.stream() {
                    // Whatever was said in between is unknown.
                    if self.begun {
                        self.refresh(cx);
                    }
                    self.starts_at(*head);
                } else if *stream == self.list_stream() {
                    self.all_waits(
                        parse::<ForYou>(Some(data)).map_or(vec![], |all| all.entries),
                        cx,
                    );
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
                } else if *stream == self.list_stream() {
                    match kind.as_str() {
                        "entry" => {
                            if let Some(change) = parse::<WaitsChange>(data) {
                                self.one_waits(&change.id, change.entry, cx);
                            }
                        }
                        "seen" => {
                            if let Some(seen) = parse::<SeenForYou>(data) {
                                self.were_seen(&seen, cx);
                            }
                        }
                        "list" => {
                            if let Some(all) = parse::<ForYou>(data) {
                                self.all_waits(all.entries, cx);
                            }
                        }
                        _ => {}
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
                }
            }
            News::Closed { stream, .. } => {
                if stream == "workspace" || *stream == self.stream() {
                    self.lose(cx);
                } else if *stream == self.list_stream() {
                    self.all_waits(vec![], cx);
                } else if stream == "calls" {
                    self.calls.clear();
                    self.rung.clear();
                    self.end_rings(cx, |_| true);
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
        match kind {
            "board.assigned" => self.card(Deed::Assigned, parse(data), cx),
            "board.mentioned" => self.card(Deed::Mentioned, parse(data), cx),
            "board.commented" => self.card(Deed::Commented, parse(data), cx),
            "notifications" => self.load_choices(),
            "status" => self.want(Question::Status),
            "threads" => self.look_at_threads(SOON, cx),
            "connection" => {
                self.want(Question::Connections);
                if data.is_none_or(|data| data["service"] == "github") {
                    self.other_queue();
                }
            }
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
        for channel in self.loose.keys() {
            self.loose_due.insert(channel.clone(), ());
        }
        self.look_at_threads(SOON, cx);
    }

    fn look_at_threads(&mut self, after: u64, cx: &Cx<'_>) {
        let due = cx.now.ticks + after;
        self.threads_due = Some(self.threads_due.map_or(due, |own| own.min(due)));
    }

    fn settled(&mut self, op: &Id, failed: Option<&Failure>, cx: &mut Cx<'_>) {
        if self.choices.settled(op, failed.is_none()).is_some() {
            cx.step.changed = true;
            // An answer that is on its way may be from before this.
            let asks = self.asks.values();
            let on_the_way = asks.filter_map(|asked| match asked {
                Asked::Own(question, _) => Some(question.clone()),
                _ => None,
            });
            for question in on_the_way.collect::<Vec<_>>() {
                match question {
                    Question::Preferences(..) => self.load_choices(),
                    Question::Status => self.want(Question::Status),
                    _ => {}
                }
            }
        } else if !self.sent_seen(op, failed.is_none(), cx) && self.marks.remove(op).is_none() {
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
        match account.lists().standing() {
            // Also what an earlier run showed, if the person was removed while the app was away.
            Standing::Outside if self.begun || self.has_any() => self.lose(cx),
            Standing::Member if account.is_online() => {
                let sections = [Section::Meetings, Section::Github, Section::Drive];
                let sections = sections.map(|section| has(account, section));
                self.begin(sections, cx);
            }
            _ => {}
        }
        self.start_at(cx);
        self.look_at_channels(cx);
        self.look_at_loose(cx);
        if self.listed && self.renew_due.is_some_and(|at| at <= cx.now.ticks) {
            self.renew(cx);
        }
        self.look_at_list(cx);
        self.look_at_titles();
        self.send_seen(cx);
        for saying in mem::take(&mut self.sayings) {
            self.offer(saying, cx);
        }
        self.look_at_shown(cx);
        let ready = self.book.is_some() && self.choices.is_known();
        if ready && self.threads_due.is_some_and(|at| at <= cx.now.ticks) {
            self.threads_due = None;
            self.want(Question::Threads);
            for (channel, ()) in mem::take(&mut self.loose_due) {
                self.want(Question::Loose(channel));
            }
        }
        self.pump(cx);
        self.look_at_kept(cx);
        self.save(cx);
        self.count(cx);
    }

    /// Whether something has to be drawn again. A mute that ends changes the numbers too.
    fn count(&mut self, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let account = cx.accounts.account(self.number);
        let waiting = account.map(|account| self.waiting(account, server));
        let waiting = waiting.unwrap_or_default();
        cx.step.changed |= self.listed || waiting != self.drawn;
        self.drawn = waiting;
        // What a choice does beside itself depends on this.
        let outside = account.map(outside).unwrap_or_default();
        cx.step.changed |= outside != self.outside;
        self.outside = outside;
        self.known = account.map_or(0, known);
    }

    /// Whether the account knows something that it didn't at the last look.
    pub fn is_behind(&self, account: &dyn Known) -> bool {
        self.known != known(account)
    }

    /// A new device begins now, by the server's clock: this device's can be wrong. Its store can
    /// take a while to open, and what happens until then is news all the same.
    fn start_at(&mut self, cx: &Cx<'_>) {
        let account = cx.accounts.account(self.number);
        let server = account.and_then(|account| account.server_time(cx.now.ticks));
        self.begins = self.begins.or(server);
        if let (Some(book), Some(begins)) = (&mut self.book, self.begins)
            && book.since == 0
        {
            book.since = begins;
            self.dirty = true;
        }
    }

    /// Follows and asks for what this person has.
    fn begin(&mut self, [meetings, queue, files]: [bool; 3], cx: &mut Cx<'_>) {
        if !self.begun {
            self.begun = true;
            self.refresh(cx);
            self.calls_reader = self.follow("calls", cx);
            self.list_reader = self.follow(&self.list_stream(), cx);
        }
        if meetings && self.meetings_reader.is_none() {
            self.meetings_reader = self.follow("meetings", cx);
        } else if !meetings && self.meetings_reader.is_some() {
            let reader = self.meetings_reader.take();
            self.unfollow(reader, cx);
            self.meetings.clear();
            self.knocks.clear();
        }
        // Whose it is comes first, or all that waits for another account would be news.
        if queue && !self.asked_queue && !(self.requested.is_some() && self.asks_whose()) {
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
        let lists = account.lists();
        let gone = |channel: &&Id| lists.channel(channel).is_none();
        let gone: Vec<Id> = self.watched.keys().filter(gone).cloned().collect();
        let mut asks = vec![];
        let mut check = vec![];
        let mut threads = false;
        let mut moved = vec![];
        let since = self.book.as_ref().map(|book| book.since);
        let since = since.filter(|since| *since > 0);
        if let Some(since) = since.filter(|_| self.choices.is_known()) {
            for channel in lists.channels() {
                let Some(counts) = account.unread(&channel.id) else {
                    continue;
                };
                let new = || Watched {
                    since: since.max(server - FRESH),
                    looked: 0,
                    asking: None,
                    read: counts.read,
                    unread: counts.unread,
                    threads: counts.threads,
                    last: counts.last_seq.unwrap_or(0),
                    cursor: counts.cursor,
                };
                let watched = self.watched.get_or(channel.id.clone(), new);
                threads |= watched.threads != counts.threads;
                // Fewer without reading: something was deleted.
                if counts.unread < watched.unread && counts.read == watched.read {
                    check.push(channel.id.clone());
                }
                watched.threads = counts.threads;
                watched.unread = counts.unread;
                watched.read = counts.read;
                let last = counts.last_seq.unwrap_or(0);
                // With each message it moves on by one. Whatever else it was can be a reply in a
                // thread, also if no stream told of it and somebody only asked for the counts.
                let events = counts.cursor - watched.cursor;
                if events > 0 {
                    moved.push((channel.id.clone(), events > i64::from(last > watched.last)));
                }
                (watched.last, watched.cursor) = (last, counts.cursor);
                if last <= watched.looked || watched.asking.is_some() {
                    continue;
                }
                let place = Place::Channel {
                    channel: channel.id.clone(),
                    message: None,
                };
                let joined = channel.joined || channel.kind.is_direct();
                let wants = self.choices.effective(Some(&channel.id), server);
                let unnamed = Reason::unnamed(channel.kind.is_direct(), false);
                let wanted = joined && wants.wants(unnamed)
                    || counts.mentions > 0
                        && (wants.wants(Reason::Mention) || wants.wants(Reason::Broadcast));
                let front = cx.shared.front.iter();
                let mut front = front.filter(|view| view.account == self.number);
                let visible = front.any(|view| view.place.shows(&place));
                let old = counts.last_at.unwrap_or(0) <= watched.since;
                // The last one can be this person's own, from another device. What came before
                // it is news all the same.
                if counts.unread == 0 || old || visible || !wanted {
                    watched.looked = last;
                } else {
                    watched.asking = Some(last);
                    asks.push(Question::News(channel.id.clone(), Burst::default()));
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
        for (channel, perhaps_replied) in moved {
            self.stirs += 1;
            self.stirred.insert(channel.clone(), self.stirs);
            let is_loose = self.loose.contains_key(&channel);
            if is_loose {
                self.loose_due.insert(channel, ());
            }
            if is_loose || perhaps_replied {
                self.look_at_threads(PERHAPS, cx);
            }
        }
        for channel in check {
            self.look_for_deleted(
                |place| matches!(place, Place::Channel { channel: own, .. } if *own == channel),
            );
        }
    }

    /// Whoever chose to hear everything of a channel hears of all its replies, as with pushes.
    /// That it is usual in the workspace isn't enough.
    fn look_at_loose(&mut self, cx: &mut Cx<'_>) {
        let account = cx.accounts.account(self.number);
        let Some(account) = account.filter(|_| self.begun && self.choices.is_known()) else {
            return;
        };
        let mut wanted = self.choices.whole();
        wanted.retain(|channel| {
            let own = account.lists().channel(channel);
            own.is_some_and(|own| own.joined || own.kind.is_direct())
        });
        self.loose.retain(|channel, _| wanted.contains(channel));
        for channel in wanted {
            let known = self.loose.contains_key(&channel);
            if !known {
                self.loose.insert(channel.clone(), None);
                self.want(Question::Loose(channel));
            }
        }
    }

    /// Asks for the messages in notices about such places, also in those that are about to come.
    fn look_for_deleted(&mut self, is_there: impl Fn(&Place) -> bool) {
        let shown = self.book.iter().flat_map(|book| &book.shown);
        let shown = shown.map(|one| &one.place);
        let places = shown.chain(self.sayings.iter().map(|one| &one.place));
        let mut messages: Vec<Id> = vec![];
        for message in places.filter(|place| is_there(place)).filter_map(said_in) {
            if !messages.contains(message) {
                messages.push(message.clone());
            }
        }
        for some in messages.chunks(MAX_MESSAGES) {
            self.want(Question::Still(some.to_vec()));
        }
    }

    /// Whether the server has said anything of the channel, or of the threads, since a question left.
    fn has_changed(&self, channel: &Id, since: u32) -> bool {
        let stirred = self.stirred.get(channel);
        self.threads_at > since || stirred.is_some_and(|at| *at > since)
    }

    /// Finds what waits in the chat, and asks for its words while someone has the list open.
    fn look_at_list(&mut self, cx: &mut Cx<'_>) {
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let mut waits: Vec<(Id, Seen)> = account
            .lists()
            .channels()
            .filter_map(|channel| {
                let counts = account.unread(&channel.id)?;
                let direct = channel.kind.is_direct() && counts.unread > 0;
                let seen = Seen {
                    read: counts.read,
                    unread: counts.unread,
                    mentions: counts.mentions,
                    last_at: counts.last_at,
                    last_seq: counts.last_seq,
                    cursor: counts.cursor,
                };
                (counts.mentions > 0 || direct).then(|| (channel.id.clone(), seen))
            })
            .collect();
        sort(&mut waits, |(_, a), (_, b)| a.last_at > b.last_at);
        waits.truncate(WORDS);
        self.words
            .retain(|channel, _| waits.iter().any(|(own, _)| own == channel));
        let mut asks = vec![];
        for (channel, seen) in waits {
            let new = || Words::new(seen, vec![]);
            let own = self.words.get_or(channel.clone(), new);
            if own.seen != seen {
                let mut messages = mem::take(&mut own.messages);
                // Any of them can be deleted. While nobody looks, nobody asks which.
                messages.retain(|message| self.listed && message.seq > seen.read);
                *own = Words::new(seen, messages);
            }
            if self.listed && own.turn.is_none() {
                self.turn += 1;
                own.turn = Some(self.turn);
                asks.push((channel, self.turn));
            }
        }
        for (channel, turn) in asks {
            // An older one that hasn't left is of no use any more.
            let older =
                |one: &Question| matches!(one, Question::Waiting(own, _) if *own == channel);
            self.todo.retain(|one| !older(one));
            self.want(Question::Waiting(channel, turn));
        }
        let mut who = self.people();
        who.extend(self.unnamed(&*cx.accounts));
        let dos = cx.accounts.ask_names(self.number, who);
        cx.step.dos.extend(dos);
    }

    /// Takes away what someone has seen, or what is over.
    fn look_at_shown(&mut self, cx: &mut Cx<'_>) {
        let unix = cx.now.unix;
        let mut gone = vec![];
        if let (Some(book), Some(account)) = (&self.book, cx.accounts.account(self.number)) {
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

    pub(crate) fn hide(&mut self, cx: &mut Cx<'_>, gone: impl Fn(&Shown) -> bool) {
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
            .is_some_and(|account| account.is_online());
        if !online || cx.now.ticks < self.pause {
            return;
        }
        while self.asks.len() < AT_ONCE {
            let Some(question) = self.todo.pop_front() else {
                break;
            };
            if let Some((ticket, dos)) = self.put(&question, cx.accounts) {
                cx.step.dos.extend(dos);
                self.asks.insert(ticket, Asked::Own(question, self.stirs));
            }
        }
    }

    fn put(&self, question: &Question, accounts: &mut dyn Host) -> Option<(u64, Vec<Do>)> {
        let number = self.number;
        match question {
            Question::Preferences(_, after) => {
                let after = after.clone();
                accounts.ask(number, &GetPreferences { after })
            }
            Question::Status => accounts.ask(number, &GetStatus {}),
            Question::News(channel, burst) => {
                let (from, limit) = burst.next();
                let history = History {
                    channel: channel.clone(),
                    from,
                    limit,
                };
                accounts.ask(number, &history)
            }
            Question::Waiting(channel, _) => {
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
            Question::Replies(_, fresh) => {
                let messages = fresh.iter().map(|(_, message)| message.id.clone());
                let messages = messages.collect();
                accounts.ask(number, &MessagesById { messages })
            }
            Question::Threads => accounts.ask(number, &Threads { before: None }),
            Question::Older(from, _) | Question::Behind(from, _) => {
                let before = Some(from.clone());
                accounts.ask(number, &Threads { before })
            }
            Question::Thread(thread, .., burst) => {
                let (from, limit) = burst.next();
                let thread = GetThread {
                    thread: thread.clone(),
                    from,
                    limit,
                };
                accounts.ask(number, &thread)
            }
            Question::See(thread, _, before) => {
                let thread = GetThread {
                    thread: thread.clone(),
                    from: before.map_or(Anchor::Newest, Anchor::Before),
                    limit: before.is_none().then_some(20),
                };
                accounts.ask(number, &thread)
            }
            Question::Loose(channel) => {
                let replies = GetLooseReplies {
                    channel: channel.clone(),
                    after: self.loose.get(channel).copied().flatten(),
                };
                accounts.ask(number, &replies)
            }
            Question::Cards(cards) => {
                let cards = cards.clone();
                accounts.ask(number, &CardTitles { cards })
            }
            Question::Meeting(meeting) => {
                let meeting = meeting.clone();
                accounts.ask(number, &GetMeeting { meeting })
            }
            Question::Queue => accounts.ask(number, &github::GetQueue {}),
            Question::Connections => accounts.ask(number, &Connections {}),
            Question::Files => accounts.ask(number, &files::GetNotices {}),
            Question::Over => accounts.ask(number, &SeenNotices {}),
        }
    }

    pub fn answered(&mut self, ticket: u64, answer: &Result<String, Failure>, cx: &mut Cx<'_>) {
        let asked = self.asks.remove(&ticket);
        if let Some(Asked::Own(question, _)) = &asked
            && self.is_outdated(ticket, question, answer)
        {
            return;
        }
        match asked {
            Some(Asked::Own(question, since)) => match answer {
                Ok(text) => {
                    if self.learn(&question, text, since, cx).is_none() {
                        self.unanswered(&question, cx);
                    }
                    cx.step.changed = true;
                }
                Err(failure) if is_busy(failure) => {
                    let after = failure.retry_after_ms.unwrap_or(0).max(AGAIN);
                    self.pause = cx.now.ticks + after;
                    self.want(question);
                }
                Err(_) => self.unanswered(&question, cx),
            },
            Some(Asked::Hush(wake)) => {
                let over = answer.as_ref().ok();
                let over = over.and_then(|text| read::<Vec<GoneNotice>>(text));
                self.over.notices.extend(over.unwrap_or_default());
                self.over.wakes.push(wake);
                self.end_over(cx);
            }
            Some(Asked::Wake(wake)) => self.woken_by(wake, answer, cx),
            Some(Asked::About(wake, woken)) => self.woken_about(wake, &woken, answer, cx),
            None => {}
        }
    }

    /// Two of the same can be on their way at once, and the answer to the older one come last. The
    /// tickets are in the order of the questions.
    fn is_outdated(
        &mut self,
        ticket: u64,
        question: &Question,
        answer: &Result<String, Failure>,
    ) -> bool {
        let Some(at) = question.whole() else {
            return false;
        };
        let is_outdated = ticket < self.newest[at];
        // Otherwise it is asked for again.
        if !is_outdated && !matches!(answer, Err(failure) if is_busy(failure)) {
            self.newest[at] = ticket;
        }
        is_outdated
    }

    /// Nobody will answer this, such as after access was lost, or from a server that is so
    /// new that this app can't read it.
    fn unanswered(&mut self, question: &Question, cx: &mut Cx<'_>) {
        match question {
            Question::Status => self.choices.set_status(Choice::Automatic),
            Question::News(channel, _) => {
                if let Some(watched) = self.watched.get_mut(channel)
                    && let Some(asked) = watched.asking.take()
                {
                    watched.looked = asked;
                }
            }
            // Nothing is there in their place, so nothing of them stays.
            Question::Waiting(channel, turn) => {
                let own = self.words.get_mut(channel);
                if let Some(own) = own.filter(|own| own.turn == Some(*turn)) {
                    own.messages.clear();
                }
            }
            Question::Thread(thread, _, _, turn, _) => {
                let own = self.said.get_mut(thread);
                if let Some(own) = own.filter(|own| own.turn == Some(*turn)) {
                    own.message = None;
                }
            }
            Question::Older(_, pages) if *pages == self.pages => {
                if let Some((found, _)) = self.renewing.take() {
                    self.older = Some(found);
                }
            }
            Question::See(..) => {
                let text = "This couldn’t be saved. Try again.".to_owned();
                cx.step.says.push(text);
            }
            // They are gone, or not for this person any more.
            Question::Cards(cards) => {
                for card in cards {
                    self.forget_card(card, cx);
                }
            }
            Question::Meeting(meeting) => self.forget_subject(meeting),
            Question::Queue => self.queue = Some(vec![]),
            _ => {}
        }
    }

    /// Nothing if the answer can't be read. `since` is how much had changed when the question left.
    fn learn(
        &mut self,
        question: &Question,
        text: &str,
        since: u32,
        cx: &mut Cx<'_>,
    ) -> Option<()> {
        match question {
            Question::Preferences(round, after) => {
                let page = read::<Preferences>(text)?;
                if *round == self.round
                    && let Some(next) = self.choices.page(after.is_none(), page)
                {
                    self.want(Question::Preferences(*round, Some(next)));
                }
            }
            Question::Status => {
                let status = read::<Status>(text)?;
                self.choices.set_status(status.choice);
            }
            Question::News(channel, burst) => {
                self.news(channel, burst.clone(), read::<Window>(text)?, cx);
            }
            Question::Waiting(channel, turn) => {
                let window = read::<Window>(text)?;
                let me = &self.me;
                // Otherwise a newer question is on its way, or comes with the list.
                let own = self.words.get_mut(channel);
                if let Some(own) = own.filter(|own| own.turn == Some(*turn)) {
                    let all = window.messages.into_iter();
                    own.messages = all.filter(|message| is_news(message, me)).collect();
                }
            }
            Question::Still(messages) => {
                let there = read::<Vec<Message>>(text)?;
                let is_there = |id: &Id| {
                    let mut all = there.iter().filter(|own| own.deleted_at.is_none());
                    all.any(|own| own.id == *id)
                };
                let mut gone = messages.clone();
                gone.retain(|id| !is_there(id));
                let is_gone = |place: &Place| said_in(place).is_some_and(|own| gone.contains(own));
                // One can still wait for the name of its person.
                for saying in self.sayings.extract_if(.., |one| is_gone(&one.place)) {
                    done(&saying, Outcome::Nothing, cx.step);
                }
                self.hide(cx, |one| is_gone(&one.place));
            }
            Question::Replies(channel, fresh) => {
                let there = read::<Vec<Message>>(text)?;
                self.still_there(channel, fresh, &there, since, cx);
            }
            Question::Threads => self.all_threads(read::<ThreadPage>(text)?, cx),
            Question::Behind(_, from) => self.behind(&read::<ThreadPage>(text)?, *from, cx),
            Question::Older(_, pages) => {
                let page = read::<ThreadPage>(text)?;
                if *pages == self.pages {
                    self.older_threads(page, cx);
                }
            }
            Question::Thread(_, from, mentioned, turn, burst) => {
                let view = read::<ThreadView>(text)?;
                let mut burst = burst.clone();
                // The oldest page counts.
                burst.since = Some(burst.since.map_or(since, |first| first.min(since)));
                self.thread(view, burst, (*from, *mentioned, *turn), cx);
            }
            Question::See(thread, until, _) => {
                let replies = read::<ThreadView>(text)?.replies;
                let all = replies.messages.iter();
                let seen = all.clone().filter(|one| one.at <= *until);
                let seen = seen.map(|one| one.seq).max();
                let first = all.map(|one| one.seq).min();
                // All of these came since, and nobody has seen them. What was there is before them.
                if let (None, Some(first), true) = (seen, first, replies.older) {
                    self.want(Question::See(thread.clone(), *until, Some(first)));
                    return Some(());
                }
                // What was there can be deleted by now.
                if let Some(seq) = seen.or(first.map(|first| first - 1)) {
                    let thread = thread.clone();
                    let command = SeeThread { thread, seq };
                    mark(cx.accounts, self, &command, cx.now, cx.step);
                }
            }
            Question::Loose(channel) => {
                self.loose_replies(channel, read::<LooseReplies>(text)?, since, cx);
            }
            Question::Cards(cards) => {
                let found = read::<Vec<CardTitle>>(text)?;
                for one in found {
                    self.cards.insert(one.card.clone(), one);
                }
                for card in cards {
                    if !self.cards.contains_key(card) {
                        self.forget_card(card, cx);
                    }
                }
            }
            Question::Meeting(meeting) => {
                let found = read::<Meeting>(text)?;
                self.past.insert(meeting.clone(), found);
            }
            Question::Queue => self.all_reviews(read::<Queue>(text)?, cx),
            Question::Connections => self.all_connections(read::<Vec<Connection>>(text)?, cx),
            Question::Files => self.files = read::<Vec<FileNotice>>(text)?,
            Question::Over => {
                self.over.notices.extend(read::<Vec<GoneNotice>>(text)?);
                self.end_over(cx);
            }
        }
        Some(())
    }

    // What someone does.

    /// The list was opened or closed. Whoever comes back begins with the newest threads.
    pub fn listed(&mut self, cx: &mut Cx<'_>) {
        if self.listed {
            self.renew(cx);
        } else {
            self.renew_due = None;
            self.older = None;
            self.renewing = None;
            self.pages += 1;
            self.next.clone_from(&self.second);
        }
        cx.step.changed = true;
    }

    /// Asks for everything again that the list shows the words of. What is there stays only until
    /// the answer, because any of it can be another one by now, and nobody has to say so.
    fn renew(&mut self, cx: &Cx<'_>) {
        self.renew_due = Some(cx.now.ticks + RENEW);
        for own in self.words.values_mut() {
            own.turn = None;
        }
        for said in self.said.values_mut() {
            said.turn = None;
        }
        self.look_at_threads(0, cx);
    }

    /// Someone has seen a thread whose words aren't here, as it is in the list.
    pub fn see_thread(&mut self, thread: &Id) {
        let mut all = self.threads.iter().chain(self.older.iter().flatten());
        let one = all.find(|one| one.root.id == *thread);
        if let Some(replies) = one.and_then(|one| one.root.replies.as_ref()) {
            let until = replies.last_at;
            self.want(Question::See(thread.clone(), until, None));
        }
    }

    pub fn sent(&mut self, op: Id) {
        self.marks.insert(op, ());
    }

    /// Something of this account is in front of someone.
    pub fn saw(&mut self, place: &Place, cx: &mut Cx<'_>) {
        self.see_those(|row| place.shows(&row.place), false, cx);
    }

    /// Someone wants to see older threads.
    pub fn older(&mut self, cx: &mut Cx<'_>) {
        if let Some((_, wanted)) = &mut self.renewing {
            // One more page than there was.
            *wanted += 1;
        } else if let Some(next) = self.next.clone() {
            self.older.get_or_insert_default();
            self.want(Question::Older(next, self.pages));
        }
        cx.step.changed = true;
    }

    pub(crate) fn is_loading_older(&self) -> bool {
        let older = |question: &Question| matches!(question, Question::Older(..));
        let own = |asked: &Asked| matches!(asked, Asked::Own(question, _) if older(question));
        let is_asked = self.asks.values().any(own) || self.todo.iter().any(older);
        // What is there already is only asked for again.
        is_asked && self.renewing.is_none()
    }

    pub(crate) fn meeting_of(&self, id: &Id) -> Option<&Meeting> {
        self.meetings.get(id).or_else(|| self.past.get(id))
    }

    fn look_at_titles(&mut self) {
        if !self.begun {
            return;
        }
        let asks = self.asks.values();
        let asked = asks.filter_map(|asked| match asked {
            Asked::Own(question, _) => Some(question),
            _ => None,
        });
        let asked: Vec<&Question> = asked.chain(&self.todo).collect();
        let (mut cards, mut meetings) = self.untitled();
        cards.retain(|card| {
            let on_the_way =
                |own: &&Question| matches!(own, Question::Cards(all) if all.contains(card));
            !asked.iter().any(on_the_way)
        });
        meetings.retain(|own| !asked.contains(&&Question::Meeting(own.clone())));
        if !cards.is_empty() {
            self.want(Question::Cards(cards));
        }
        for meeting in meetings {
            self.want(Question::Meeting(meeting));
        }
    }

    /// Someone clicked on a notice, or put it away. Returns where it leads.
    pub fn touched(&mut self, id: &str, cx: &mut Cx<'_>) -> Option<Place> {
        let shown = &self.book.as_ref()?.shown;
        let place = match (shown.iter().find(|one| one.id == id), id.strip_prefix(OWN)) {
            (Some(one), _) => one.place.clone(),
            // From an earlier run, which this one has forgotten.
            (None, Some(route)) => Place::Own {
                route: route.to_owned(),
            },
            (None, None) => return None,
        };
        self.hide(cx, |one| one.id == id);
        Some(place)
    }

    // What ends.

    fn lose_channel(&mut self, channel: &Id, cx: &mut Cx<'_>) {
        self.watched.remove(channel);
        self.words.remove(channel);
        self.loose.remove(channel);
        self.threads.retain(|one| one.root.channel != *channel);
        if let Some(older) = &mut self.older {
            older.retain(|one| one.root.channel != *channel);
        }
        if let Some(waits) = &mut self.waits {
            waits.retain(|one| one.channel.as_ref() != Some(channel));
        }
        let elsewhere = |message: &Message| message.channel != *channel;
        self.said
            .retain(|_, said| said.message.as_ref().is_none_or(elsewhere));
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
        self.hide(cx, |one| own(&one.place));
        self.dirty = true;
        cx.step.changed = true;
    }

    /// The workspace is gone. Nothing of it stays, and answers that are on their way are for
    /// nobody.
    fn lose(&mut self, cx: &mut Cx<'_>) {
        let readers = [
            self.list_reader.take(),
            self.calls_reader.take(),
            self.meetings_reader.take(),
        ];
        for reader in readers {
            self.unfollow(reader, cx);
        }
        for saying in mem::take(&mut self.sayings) {
            done(&saying, Outcome::Nothing, cx.step);
        }
        self.stirred.clear();
        self.chase.clear();
        self.begun = false;
        self.asked_queue = false;
        self.asked_files = false;
        self.watched.clear();
        self.threads.clear();
        self.older = None;
        self.renewing = None;
        self.next = None;
        self.second = None;
        self.threads_due = None;
        self.loose.clear();
        self.loose_due.clear();
        self.said.clear();
        self.words.clear();
        self.calls.clear();
        self.rung.clear();
        self.declined.clear();
        self.meetings.clear();
        self.knocks.clear();
        self.queue = None;
        self.requested = None;
        self.connections = None;
        self.files.clear();
        self.cards.clear();
        self.past.clear();
        self.lose_list(cx);
        self.asks
            .retain(|_, asked| !matches!(asked, Asked::Own(..)));
        self.todo.clear();
        self.choices = Choices::default();
        self.round += 1;
        self.dirty = true;
        self.hide(cx, |_| true);
        cx.step.changed = true;
    }

    /// The account is gone from this device, and its store with it.
    pub fn leave(mut self, step: &mut Step) {
        for saying in mem::take(&mut self.sayings) {
            done(&saying, Outcome::Nothing, step);
        }
        for (_, asked) in self.asks {
            if let Asked::Wake(wake) | Asked::About(wake, _) = asked {
                step.woken.push((wake, Outcome::Nothing));
            }
        }
        // Also those of another process that wait for the store.
        let books = self.book.into_iter().chain(self.left);
        let shown = books.flat_map(|book| book.shown);
        let hides = shown.map(|one| format!("{}{}", self.prefix, one.id));
        step.hides.extend(hides);
        step.leaves.push(self.prefix);
        step.changed = true;
    }

    fn save(&mut self, cx: &mut Cx<'_>) {
        let ticks = cx.now.ticks;
        let note = self.noted.is_some_and(|at| ticks >= at + NOTE);
        let book = self.book.as_ref().filter(|_| self.is_read);
        if let Some(book) = book.filter(|_| self.dirty || note) {
            let mut job = self.job(Work::Keep(Box::new(book.clone())));
            job.takes_in = mem::take(&mut self.takes_in);
            self.taking += u32::from(job.takes_in);
            cx.step.jobs.push(job);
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
            self.keep_due.filter(|at| *at > now.ticks),
            self.renew_due.filter(|_| self.listed),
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

/// Stands for everything that a look depends on and that nobody tells: an answer to the
/// account itself is told to nobody.
fn known(account: &dyn Known) -> u64 {
    let mut mark = DefaultHasher::new();
    let lists = account.lists();
    (account.is_online(), lists.renamed(), lists.me().is_some()).hash(&mut mark);
    (lists.standing() == Standing::Member).hash(&mut mark);
    for channel in lists.channels() {
        (&channel.id, channel.joined).hash(&mut mark);
        if let Some(one) = account.unread(&channel.id) {
            (
                one.read,
                one.unread,
                one.mentions,
                one.threads,
                one.last_seq,
                one.cursor,
            )
                .hash(&mut mark);
        }
    }
    mark.finish()
}

/// How many channels this person sees without being in them, and until when they can't join any.
fn outside(account: &dyn Known) -> (usize, Option<i64>) {
    let lists = account.lists();
    let outside = lists.channels().filter(|channel| !channel.joined).count();
    (outside, lists.me().and_then(|me| me.timeout_until))
}

pub(crate) fn is_nameless(account: &dyn Known, who: &Id) -> bool {
    // `called` has a word for everyone else, also for whoever has left.
    account.lists().called(who) == "…"
}

pub(crate) fn name<'a>(account: &'a dyn Known, who: &Id) -> &'a str {
    if is_nameless(account, who) {
        "Someone"
    } else {
        account.lists().called(who)
    }
}

pub(crate) fn knock(one: &Waiting) -> String {
    format!("knock:{}:{}:{}", one.meeting, one.user, one.requested_at)
}

/// Whether a message is news for this person. A line such as "pinned a message" is quiet.
pub(crate) fn is_news(message: &Message, me: &Id) -> bool {
    message.author != *me && message.deleted_at.is_none() && message.system.is_none()
}

/// Whether it names this person, or everyone.
fn names(message: &Message) -> bool {
    message.mentions_me || message.mentions.everyone || message.mentions.here
}

/// The server can't answer now, and may later.
fn is_busy(failure: &Failure) -> bool {
    matches!(failure.code, Code::Unavailable | Code::RateLimited)
}

fn unreached(failure: &Failure) -> Outcome {
    match failure.code {
        Code::Denied | Code::NotFound | Code::SignInRequired => Outcome::Nothing,
        _ => Outcome::Unreachable,
    }
}

/// The push that this was for has its answer.
/// The message that a notice is about.
fn said_in(place: &Place) -> Option<&Id> {
    match place {
        Place::Channel { message, .. } | Place::Thread { message, .. } => message.as_ref(),
        _ => None,
    }
}

fn done(saying: &Saying, outcome: Outcome, step: &mut Step) {
    if let Some(wake) = &saying.wake {
        step.woken.push((wake.clone(), outcome));
    }
}
