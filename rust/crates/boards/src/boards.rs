//! Everything about boards that one account has open. It is told what happened, and answers
//! with what to do about it. What someone changes is in `edits.rs`.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Failure, Id,
    access::{Me, Permission, Section, SectionState},
    attachments::{Attachment, Get, MAX_IDS, Progress},
    board::{
        Activity, Board, BoardChange, BoardSnapshot, BoardSummary, Card, CardChange, CardPage,
        CardSnapshot, ColumnOrder, CommentChange, CommentPage, Comments, SearchCards,
    },
};
use aulora_api_client::{Again, Link, News};
use aulora_client_board::{Refusal, Rights, received, rights};
use aulora_client_files::Trouble;
use aulora_conversation::Added;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    Act, Back, Fresh, Job, LIST, Now, Open, Out, Question, Rescued, Say, Search, Sheet, Want,
    board_stream,
    cabinet::{Came, Edit, Kept, KeptCard, Left, Piece, Words, Work, pieces},
    card_stream,
    edits::{Doing, Edits, Held},
    forms::Forms,
    mail::Mail,
    open::Sent,
    uploads::Sending,
    words,
};

/// The stream that everyone in a workspace can read.
const WORKSPACE: &str = "workspace";

/// How long the store has after it failed for the first time. It is twice as long each time.
const AGAIN: u64 = 1_000;

/// The same for what a file is. After so many times only a person asks, or a new connection.
const FILES_AGAIN: u64 = 5_000;
const FILES_TRIES: u32 = 6;

/// Whose answer it is.
pub(crate) enum Asked {
    Search(u64),
    Older(Id),
    /// Files of this card.
    Files(Id, Vec<Id>),
    /// The card as it is now, because somebody else was faster.
    Card(Id),
    Upload(u64, Id),
}

/// A stream that is about boards.
enum Of {
    List,
    Board(Id),
    Card(Id),
}

impl Of {
    fn stream(stream: &str) -> Option<Self> {
        if stream == LIST {
            return Some(Self::List);
        }
        let (kind, id) = stream.split_once(':')?;
        let id = Id::new(id)?;
        match kind {
            "board" => Some(Self::Board(id)),
            "card" => Some(Self::Card(id)),
            _ => None,
        }
    }
}

/// Words that were handed to the store, and that it hasn't kept yet.
#[derive(Debug, Default)]
pub(crate) struct Unkept {
    /// Of the last time. An answer under another one is about older words.
    mark: u64,
    /// How often the store has failed.
    tries: u32,
    /// When to hand them over again. Nothing while the store has them.
    again: Option<u64>,
}

impl Unkept {
    /// The store couldn't take it.
    pub(crate) fn is_refused(&self) -> bool {
        self.tries > 0
    }
}

/// One for each account.
pub struct Boards {
    /// For what someone makes. Each is used once.
    ids: Vec<Id>,
    rights: Option<Me>,
    pub(crate) online: bool,
    list: Vec<BoardSummary>,
    fresh: Fresh,
    /// When to ask for the list again, if it is gone.
    again: Again,
    /// The last event that is in the list. The same one can come twice.
    seq: i64,
    pub(crate) boards: BTreeMap<Id, Open>,
    pub(crate) cards: BTreeMap<Id, Sheet>,
    /// By card.
    pub(crate) edits: BTreeMap<Id, Edits>,
    searches: BTreeMap<u64, Search>,
    pub(crate) uploads: Vec<Sending>,
    /// New cards and comments that the server doesn't have yet.
    pub(crate) mail: Vec<Mail>,
    /// Those that the outbox was told to forget and may still have.
    pub(crate) given_up: BTreeSet<Id>,
    /// Every text that someone hasn't finished, as the store keeps it, also on boards and cards
    /// that nobody has open. When access ends, the store is empty before anyone can ask it.
    pub(crate) left: BTreeMap<(Id, Words), String>,
    /// Those of `left` that the store doesn't have yet, and those that it still has although they
    /// are gone from there.
    pub(crate) unkept: BTreeMap<(Id, Words), Unkept>,
    /// What leaves once the store has it.
    pub(crate) held: BTreeSet<Held>,
    /// Someone knows that this device can't keep what they write.
    warned: bool,
    /// The store has said what is in there.
    knows_left: bool,
    /// How often it couldn't read something of that, and when to ask it again.
    unread: u32,
    rereads: Again,
    /// Places where the store has found words, and that have them now.
    taken: BTreeSet<(Id, Words)>,
    asks: BTreeMap<u64, Asked>,
    pub(crate) acts: BTreeMap<u64, (Doing, Box<Act>)>,
    /// Parts of files on their way: which upload, and which part of it.
    pub(crate) puts: BTreeMap<u64, crate::Read>,
    /// Whose names were asked for.
    named: BTreeSet<Id>,
    last: u64,
    pub(crate) out: Out,
}

pub(crate) fn parse<T: DeserializeOwned>(answer: Result<String, Failure>) -> Result<T, Failure> {
    let text = answer?;
    serde_json::from_str(&text).map_err(|_| Failure {
        code: aulora_api::Code::Invalid,
        message: "This version of Aulora can’t read the answer. Update it.".to_owned(),
        retry_after_ms: None,
    })
}

impl Boards {
    pub fn new() -> (Self, Out) {
        let this = Self {
            ids: vec![],
            rights: None,
            online: false,
            list: vec![],
            fresh: Fresh::Loading,
            again: Again::default(),
            seq: 0,
            boards: BTreeMap::new(),
            cards: BTreeMap::new(),
            edits: BTreeMap::new(),
            searches: BTreeMap::new(),
            uploads: vec![],
            mail: vec![],
            given_up: BTreeSet::new(),
            left: BTreeMap::new(),
            unkept: BTreeMap::new(),
            held: BTreeSet::new(),
            warned: false,
            knows_left: false,
            unread: 0,
            rereads: Again::default(),
            taken: BTreeSet::new(),
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
            puts: BTreeMap::new(),
            named: BTreeSet::new(),
            last: 0,
            out: Out::default(),
        };
        let first = Out {
            wants: vec![Want::Store(Job(Work::OpenList))],
            ..Out::default()
        };
        (this, first)
    }

    // What there is to show.

    /// Every board that this person may open, archived ones too, by name.
    pub fn list(&self) -> &[BoardSummary] {
        &self.list
    }

    /// The state of [`Boards::list`].
    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// The device is still looking whether it has [`Boards::list`].
    pub fn is_reading(&self) -> bool {
        !self.knows_left
    }

    /// Whether there is a connection. Without one, what isn't on this device can't come.
    pub fn is_online(&self) -> bool {
        self.online
    }

    pub fn listed(&self, board: &Id) -> Option<&BoardSummary> {
        self.list.iter().find(|own| own.id == *board)
    }

    /// An open board.
    pub fn board(&self, board: &Id) -> Option<&Open> {
        self.boards.get(board)
    }

    /// An open card.
    pub fn card(&self, card: &Id) -> Option<&Sheet> {
        self.cards.get(card)
    }

    /// The search of this view. Nothing before its first one.
    pub fn search(&self, view: u64) -> Option<&Search> {
        self.searches.get(&view)
    }

    /// Files on their way to a card, in the order in which someone added them.
    pub fn uploads(&self, card: &Id) -> Vec<Added> {
        let own = self.uploads.iter().filter(|own| own.card == *card);
        own.map(|own| own.added(!self.online)).collect()
    }

    /// Whether this person may do something on a board that is here, by the shared rules.
    /// `Err` has the reason. See [`refusal`](crate::refusal).
    ///
    /// # Errors
    ///
    /// Also if the board or their rights aren't known yet.
    pub fn may(
        &self,
        board: &Id,
        now: Now,
        ask: impl FnOnce(Rights<'_>) -> Result<(), Refusal>,
    ) -> Result<(), &'static str> {
        let me = self.rights.as_ref().ok_or(words::UNKNOWN)?;
        let board = self.boards.get(board).and_then(Open::board);
        let board = board.ok_or(words::NOT_HERE)?;
        let now = now.server;
        ask(Rights { me, board, now }).map_err(words::refusal)
    }

    /// Whether they may make boards.
    ///
    /// # Errors
    ///
    /// The reason, if not.
    pub fn may_create(&self, now: Now) -> Result<(), &'static str> {
        let me = self.rights.as_ref().ok_or(words::UNKNOWN)?;
        rights::create(me, now.server).map_err(words::refusal)
    }

    /// Whether something would be lost if the app ended now: changes without an answer, files on
    /// their way, and whatever the store was given and hasn't kept yet. Texts, new cards and
    /// comments that it has don't count.
    pub fn is_busy(&self) -> bool {
        let counts = |doing: &Doing| !matches!(doing, Doing::Discard);
        self.acts.values().any(|(doing, _)| counts(doing))
            || self
                .unkept
                .keys()
                .any(|place| self.left.contains_key(place))
            || !self.edits.is_empty()
            || self.cards.values().any(Sheet::waits_for_store)
            || self.has_loose_mail()
            || self.boards.values().any(Open::is_busy)
            || self.uploads.iter().any(|own| !own.has_failed())
    }

    /// Whether the server lacks anything that someone wrote or did here, also on what is closed
    /// by now. It goes with the account. Nothing while the store hasn't said yet what it has.
    pub fn has_unsaved(&self) -> Option<bool> {
        let has = !self.left.is_empty()
            || !self.mail.is_empty()
            || !self.uploads.is_empty()
            || self.boards.values().any(|open| open.forms.has_unsaved())
            || self.cards.values().any(|sheet| sheet.forms.has_unsaved())
            || self.is_busy();
        (has || (self.knows_left && self.unread == 0)).then_some(has)
    }

    // Views.

    /// A view shows this board. Others share it. Call [`Boards::close`] as often.
    pub fn open(&mut self, board: &Id, now: Now) -> Out {
        self.hold(board);
        self.finish(now)
    }

    pub(crate) fn hold(&mut self, board: &Id) {
        let own = self.boards.entry(board.clone()).or_insert_with(|| {
            self.out
                .wants
                .push(Want::Store(Job(Work::Open(board.clone()))));
            Open::new(board.clone())
        });
        own.holds += 1;
        self.deliver();
    }

    pub(crate) fn release(&mut self, board: &Id) {
        if let Some(own) = self.boards.get_mut(board) {
            own.holds = own.holds.saturating_sub(1);
        }
    }

    pub fn close(&mut self, board: &Id, now: Now) -> Out {
        self.release(board);
        self.finish(now)
    }

    /// A view shows this card. `board` is where it is, if whoever opens it knows. Call
    /// [`Boards::close_card`] as often.
    pub fn open_card(&mut self, card: &Id, board: Option<&Id>, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.holds += 1;
            return self.finish(now);
        }
        let mut sheet = Sheet::new(card.clone());
        sheet.holds = 1;
        self.cards.insert(card.clone(), sheet);
        self.deliver();
        self.follow(&card_stream(card), None);
        let has = |open: &&Open| open.card(card).is_some();
        let known = self.boards.values().find(has).map(|open| open.id.clone());
        match known.or_else(|| board.cloned()) {
            Some(board) => self.place(card, &board),
            None => self.find(card),
        }
        self.finish(now)
    }

    pub fn close_card(&mut self, card: &Id, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.holds = sheet.holds.saturating_sub(1);
        }
        self.finish(now)
    }

    /// Looks on this device for the board of a card. The server says it too.
    fn find(&mut self, card: &Id) {
        let boards: Vec<Id> = self.list.iter().map(|board| board.id.clone()).collect();
        if !boards.is_empty() {
            let card = card.clone();
            self.store(Work::Find { card, boards });
        } else if self.knows_left {
            self.not_kept(card);
        }
    }

    /// The device has no board with this card.
    fn not_kept(&mut self, card: &Id) {
        if let Some(sheet) = self.cards.get_mut(card)
            && sheet.board.is_none()
        {
            sheet.reads = false;
            self.out.say(Say::Card(card.clone()));
        }
    }

    /// The board of an open card is known.
    fn place(&mut self, card: &Id, board: &Id) {
        let Some(sheet) = self.cards.get_mut(card) else {
            return;
        };
        if sheet.board.as_ref() == Some(board) {
            return;
        }
        let before = sheet.board.replace(board.clone());
        self.hold(board);
        if let Some(before) = before {
            self.release(&before);
        }
        let (board, card) = (board.clone(), card.clone());
        self.store(Work::OpenCard { board, card });
    }

    /// Looks for cards on all boards, for a view with a number of its own.
    pub fn find_cards(&mut self, view: u64, wanted: SearchCards, now: Now) -> Out {
        self.seek(view, Some(wanted));
        self.finish(now)
    }

    /// Goes on with the same search.
    pub fn find_more(&mut self, view: u64, now: Now) -> Out {
        self.seek(view, None);
        self.finish(now)
    }

    fn seek(&mut self, view: u64, wanted: Option<SearchCards>) {
        let ask = self.last + 1;
        let search = self.searches.entry(view).or_default();
        if let Some(question) = search.begin(ask, wanted) {
            self.ask(Asked::Search(view), question);
        }
        self.out.say(Say::Search(view));
    }

    /// The view of a search is gone.
    pub fn stop_search(&mut self, view: u64) {
        self.searches.remove(&view);
    }

    /// Loads the comments before those that are here.
    pub fn load_older(&mut self, card: &Id, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card)
            && !sheet.loading
            && let Some(before) = sheet.detail.as_ref().and_then(|own| own.older().cloned())
        {
            sheet.loading = true;
            let question = Comments {
                card: card.clone(),
                before: Some(before),
            };
            self.ask(Asked::Older(card.clone()), question);
            self.out.say(Say::Card(card.clone()));
        }
        self.finish(now)
    }

    /// The system stops the app soon, or it goes to the background. Everything that someone
    /// wrote is handed to the store at once, and what they took back is deleted there.
    pub fn pause(&mut self, now: Now) -> Out {
        self.write_down(now, true);
        self.write_again(now, true);
        let current = self.current();
        self.seen(current, now);
        self.finish(now)
    }

    /// The time of [`Out::wake`] is over.
    pub fn tick(&mut self, now: Now) -> Out {
        self.finish(now)
    }

    // What happened.

    /// What someone may do in the workspace, and nothing if that isn't known or they aren't
    /// in it. Call it whenever that can have changed.
    pub fn set_rights(&mut self, me: Option<&Me>, now: Now) -> Out {
        if self.rights.as_ref() == me {
            return self.finish(now);
        }
        // A change of roles can show or hide any board, and the stream doesn't say which.
        let sees = |me: &Me| (me.owner, me.permissions, me.roles.clone());
        let other = match (&self.rights, me) {
            (Some(old), Some(new)) => sees(old) != sees(new),
            _ => false,
        };
        self.rights = me.cloned();
        // Whoever may not see any isn't sent one. If they lose that, the stream ends.
        if self.may_look() && (other || self.fresh.is_gone()) {
            self.out.wants.push(Want::Leave(LIST.to_owned()));
            self.fresh = match self.fresh {
                Fresh::Gone(_) => Fresh::Loading,
                _ => self.fresh.clone(),
            };
            self.fresh.ages(now.server);
            self.follow(LIST, None);
        }
        self.out.say(Say::List);
        self.say_all();
        self.finish(now)
    }

    fn say_all(&mut self) {
        for board in self.boards.keys() {
            self.out.say(Say::Board(board.clone()));
        }
        for card in self.cards.keys() {
            self.out.say(Say::Card(card.clone()));
        }
    }

    /// What the connection said, in order. Pass on all of it. What isn't about boards
    /// changes nothing.
    pub fn hear(&mut self, news: &News, now: Now) -> Out {
        match news {
            News::Link(link) => self.linked(*link == Link::Online, now),
            News::Welcome { .. } => self.linked(true, now),
            News::Snapshot { stream, head, data } => match Of::stream(stream) {
                Some(Of::List) => self.list_arrived(*head, data, now),
                Some(Of::Board(board)) => self.board_arrived(&board, *head, data, now),
                Some(Of::Card(card)) => self.card_arrived(&card, *head, data, now),
                None => {}
            },
            News::Event {
                stream,
                seq,
                kind,
                data,
            } => {
                let (kind, data) = (kind.as_str(), data.as_ref());
                match Of::stream(stream) {
                    Some(Of::List) => self.list_event(*seq, kind, data),
                    Some(Of::Board(board)) => self.board_event(&board, *seq, kind, data, now),
                    Some(Of::Card(card)) => self.card_event(&card, *seq, kind, data, now),
                    None => {}
                }
            }
            News::Ready { stream } => self.current_again(stream, now),
            News::Delayed { stream, .. } => self.late(stream, now),
            News::Closed { stream, .. } if stream == WORKSPACE => self.lose_all(),
            News::Closed { stream, .. } => match Of::stream(stream) {
                Some(Of::List) => {
                    if !self.fresh.is_gone() {
                        self.lose_all();
                    }
                    self.again.ended(now.ticks);
                }
                Some(Of::Board(board)) => {
                    self.lose_board(&board);
                    if let Some(open) = self.boards.get_mut(&board) {
                        open.again.ended(now.ticks);
                    }
                }
                Some(Of::Card(card)) => {
                    self.lose_card(&card, now);
                    if let Some(sheet) = self.cards.get_mut(&card) {
                        sheet.again.ended(now.ticks);
                    }
                }
                None => {}
            },
            _ => {}
        }
        self.finish(now)
    }

    fn linked(&mut self, online: bool, now: Now) {
        if self.online == online {
            return;
        }
        self.online = online;
        if online {
            for upload in &mut self.uploads {
                upload.go_on();
            }
            for sheet in self.cards.values_mut() {
                sheet.ask_again(now.ticks);
            }
        } else {
            let current = self.current();
            self.seen(current, now);
            self.fresh.ages(now.server);
            for open in self.boards.values_mut() {
                open.fresh.ages(now.server);
            }
            for sheet in self.cards.values_mut() {
                sheet.fresh.ages(now.server);
            }
        }
        self.out.say(Say::List);
        self.say_all();
    }

    /// The streams of the store that are current.
    fn current(&self) -> Vec<String> {
        let list = (self.fresh == Fresh::Now).then(|| LIST.to_owned());
        let boards = self.boards.values();
        let boards = boards.filter(|open| open.fresh == Fresh::Now);
        list.into_iter()
            .chain(boards.map(|open| board_stream(&open.id)))
            .collect()
    }

    fn seen(&mut self, streams: Vec<String>, now: Now) {
        for stream in streams {
            let at = now.server;
            self.store(Work::Seen { stream, at });
        }
    }

    fn current_again(&mut self, stream: &str, now: Now) {
        let Some(of) = Of::stream(stream) else {
            return;
        };
        let fresh = match &of {
            Of::List => &mut self.fresh,
            Of::Board(board) => match self.boards.get_mut(board) {
                // Without the board there is nothing that could be current.
                Some(open) if open.live.is_some() => &mut open.fresh,
                _ => return,
            },
            Of::Card(card) => match self.cards.get_mut(card) {
                Some(sheet) if sheet.detail.is_some() => &mut sheet.fresh,
                _ => return,
            },
        };
        if fresh.is_gone() {
            return;
        }
        *fresh = Fresh::Now;
        // Only now it is certain what became of a text that an earlier start sent.
        match &of {
            Of::List => {}
            Of::Board(board) => {
                if let Some(open) = self.boards.get_mut(board) {
                    open.meet(now.ticks);
                }
            }
            Of::Card(card) => self.meet_card(card, now),
        }
        if !matches!(of, Of::Card(_)) {
            self.seen(vec![stream.to_owned()], now);
        }
        self.say_of(of);
    }

    fn say_of(&mut self, of: Of) {
        self.out.say(match of {
            Of::List => Say::List,
            Of::Board(board) => Say::Board(board),
            Of::Card(card) => Say::Card(card),
        });
    }

    /// The server can't serve it now. That costs nobody anything.
    fn late(&mut self, stream: &str, now: Now) {
        let Some(of) = Of::stream(stream) else {
            return;
        };
        let fresh = match &of {
            Of::List => Some(&mut self.fresh),
            Of::Board(board) => self.boards.get_mut(board).map(|open| &mut open.fresh),
            Of::Card(card) => self.cards.get_mut(card).map(|sheet| &mut sheet.fresh),
        };
        if let Some(fresh) = fresh {
            fresh.ages(now.server);
            self.say_of(of);
        }
    }

    // The list.

    fn sort(&mut self) {
        self.list
            .sort_by_cached_key(|board| (board.name.to_lowercase(), board.id.clone()));
    }

    fn list_arrived(&mut self, head: i64, data: &Value, now: Now) {
        let Ok(found) = Vec::<BoardSummary>::deserialize(data) else {
            return;
        };
        if self.fresh.is_gone() && !self.again.is_asked() {
            return;
        }
        self.again = Again::default();
        self.store(Work::Snapshot {
            stream: LIST.to_owned(),
            head,
            at: now.server,
            pieces: found.iter().cloned().map(Piece::Listed).collect(),
        });
        // Whatever went while this device was away.
        let boards: Vec<Id> = found.iter().map(|board| board.id.clone()).collect();
        for board in self.known() {
            // One that is open closes with its own stream.
            if !boards.contains(&board) && !self.boards.contains_key(&board) {
                self.lose_board(&board);
            }
        }
        self.store(Work::Retain(boards));
        self.list = found;
        self.sort();
        (self.fresh, self.seq) = (Fresh::Now, head);
        self.out.say(Say::List);
        for board in self.boards.keys().cloned().collect::<Vec<_>>() {
            self.back_again(&board);
        }
        // Nobody ever knew the board of these.
        let lost = self.cards.values().filter(|sheet| sheet.board.is_none());
        for card in lost.map(|sheet| sheet.id.clone()).collect::<Vec<_>>() {
            self.ask_card(&card);
        }
    }

    fn list_event(&mut self, seq: i64, kind: &str, data: Option<&Value>) {
        if seq <= self.seq {
            return;
        }
        self.seq = seq;
        let change = data.filter(|_| kind == "board");
        let change = change.and_then(|data| BoardChange::deserialize(data).ok());
        self.store(Work::Event {
            stream: LIST.to_owned(),
            seq,
            edit: change.as_ref().map_or(Edit::Nothing, Edit::from),
        });
        let Some(change) = change else {
            return;
        };
        let (board, there) = (change.id.clone(), change.board.is_some());
        received(&mut self.list, change);
        self.sort();
        self.out.say(Say::List);
        if there {
            self.back_again(&board);
        } else {
            // Its own stream closes too, which comes to the same.
            self.lose_board(&board);
        }
    }

    /// Someone still looks at a board that was gone, and it is in the list again. It stays gone
    /// until the server sends it.
    fn back_again(&mut self, board: &Id) {
        if self.listed(board).is_none() {
            return;
        }
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        if open.fresh.is_gone() {
            open.again.asks();
            self.follow(&board_stream(board), None);
        }
    }

    /// The same for a card that is on its board again.
    fn card_is_back(&mut self, card: &Id) {
        let board = self.cards.get(card).and_then(|sheet| sheet.board.as_ref());
        let open = board.and_then(|board| self.boards.get(board));
        if open.is_some_and(|open| open.card(card).is_some()) {
            self.ask_card(card);
        }
    }

    fn ask_card(&mut self, card: &Id) {
        let sheet = self.cards.get_mut(card);
        if let Some(sheet) = sheet.filter(|sheet| sheet.fresh.is_gone()) {
            sheet.again.asks();
            self.follow(&card_stream(card), None);
        }
    }

    /// Whether this person may see boards at all, so that asking can help.
    fn may_look(&self) -> bool {
        self.rights.as_ref().is_some_and(|me| {
            let mut sections = me.sections.iter();
            let own = sections.find(|(section, _)| *section == Section::Board);
            let is_on = own.is_none_or(|(_, state)| *state == SectionState::Available);
            is_on && me.permissions.has(Permission::ViewKanban)
        })
    }

    /// The server says nothing when something is there again, and its end can come later than
    /// that. So whatever is still open is asked for once more.
    fn look_for_lost(&mut self, now: Now) {
        if self.again.is_due(now.ticks) && self.fresh.is_gone() && self.may_look() {
            self.again.asks();
            self.follow(LIST, None);
        }
        let boards = self.boards.values_mut();
        let boards = boards.filter_map(|open| {
            let is_due = open.holds > 0 && open.again.is_due(now.ticks);
            is_due.then(|| open.id.clone())
        });
        for board in boards.collect::<Vec<_>>() {
            self.back_again(&board);
        }
        let cards = self.cards.values_mut();
        let cards = cards.filter_map(|sheet| {
            let is_due = sheet.holds > 0 && sheet.again.is_due(now.ticks);
            is_due.then(|| sheet.id.clone())
        });
        for card in cards.collect::<Vec<_>>() {
            self.card_is_back(&card);
        }
    }

    // One board.

    fn board_arrived(&mut self, board: &Id, head: i64, data: &Value, now: Now) {
        let Ok(found) = BoardSnapshot::deserialize(data) else {
            return;
        };
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        if open.fresh.is_gone() {
            if !open.again.is_asked() {
                return;
            }
            // Nothing of it was left on this device.
            open.loaded = true;
        }
        open.again = Again::default();
        self.store(Work::Snapshot {
            stream: board_stream(board),
            head,
            at: now.server,
            pieces: pieces(&found),
        });
        self.show_board(board, found, (Fresh::Now, head), now);
        // The snapshot took the whole cards with it.
        for sheet in self.cards.values_mut() {
            if sheet.board.as_ref() == Some(board) && sheet.detail.is_some() {
                sheet.due = Some(now.ticks);
            }
        }
        let own = self.cards.values();
        let own = own.filter(|sheet| sheet.board.as_ref() == Some(board));
        for card in own.map(|sheet| sheet.id.clone()).collect::<Vec<_>>() {
            self.card_is_back(&card);
        }
    }

    fn show_board(&mut self, board: &Id, found: BoardSnapshot, as_of: (Fresh, i64), now: Now) {
        self.name_all(found.board.members.iter());
        self.name_all(found.cards.iter().flat_map(|card| &card.assignees));
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        open.replace(found, as_of.1);
        (open.fresh, open.seq) = as_of;
        open.meet(now.ticks);
        self.out.say(Say::Board(board.clone()));
        self.go_settings(board, now);
    }

    fn board_event(&mut self, board: &Id, seq: i64, kind: &str, data: Option<&Value>, now: Now) {
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        if seq <= open.seq {
            return;
        }
        open.seq = seq;
        let mut people: Vec<Id> = vec![];
        let mut edit = Edit::Nothing;
        if let Some(live) = &mut open.live {
            match (kind, data) {
                ("board", Some(data)) => {
                    if let Ok(change) = Board::deserialize(data) {
                        edit = Edit::Put(Piece::Board(Box::new(change.clone())));
                        people.clone_from(&change.members);
                        live.board_changed(change);
                        open.touch_all();
                        open.meet(now.ticks);
                    }
                }
                ("card", Some(data)) => {
                    if let Ok(change) = CardChange::deserialize(data) {
                        edit = Edit::from(&change);
                        let card = change.id.clone();
                        people.extend(change.card.iter().flat_map(|c| c.assignees.clone()));
                        live.card_changed(change);
                        open.touch(&card);
                    }
                }
                ("column", Some(data)) => {
                    if let Ok(change) = ColumnOrder::deserialize(data) {
                        edit = Edit::Put(Piece::Order(change.clone()));
                        live.column_changed(change, seq);
                    }
                }
                _ => {}
            }
        }
        self.store(Work::Event {
            stream: board_stream(board),
            seq,
            edit,
        });
        self.name_all(people.iter());
        self.out.say(Say::Board(board.clone()));
        self.go_settings(board, now);
    }

    /// Nobody may see it any more. Nothing of it stays, except for the words that someone
    /// was writing, once.
    fn lose_board(&mut self, board: &Id) {
        self.store(Work::Purge(board.clone()));
        self.hand_back_board(board);
        let left = self.left.keys().filter(|(own, _)| own == board);
        let left: Vec<Words> = left.map(|(_, of)| of.clone()).collect();
        self.unkept.retain(|(own, _), _| own != board);
        for (view, search) in &mut self.searches {
            if search.forget(board) {
                self.out.say(Say::Search(*view));
            }
        }
        let mut rescued = vec![];
        let own = |sheet: &&Sheet| sheet.board.as_ref() == Some(board);
        let cards: Vec<Id> = self
            .cards
            .values()
            .filter(own)
            .map(|s| s.id.clone())
            .collect();
        for of in left {
            rescued.extend(self.take_left(board, &of));
        }
        for card in cards {
            rescued.extend(self.empty_card(&card, words::BOARD_GONE));
        }
        // Also for cards that are closed already.
        self.edits.retain(|_, edits| edits.board != *board);
        self.stop_uploads(|upload| upload.board == *board);
        self.acts.retain(|_, (doing, _)| !doing.is_on(board));
        if let Some(open) = self.boards.get_mut(board)
            && !open.fresh.is_gone()
        {
            let texts = open.forms.rescue();
            let about = open.live.as_ref().map(aulora_client_board::Live::board);
            rescued.extend(texts.into_iter().map(|(spot, text)| Rescued {
                what: words::of_board(&spot, about),
                text,
            }));
            open.fresh = Fresh::Gone(words::BOARD_GONE.to_owned());
            open.live = None;
            open.sent = Sent::Nothing;
            open.changing.clear();
            open.waits.clear();
            open.touch_all();
            self.out.say(Say::Board(board.clone()));
        }
        self.rescue(rescued);
    }

    /// Every board that anything is known of here.
    fn known(&self) -> BTreeSet<Id> {
        let listed = self.list.iter().map(|board| &board.id);
        let left = self.left.keys().map(|(board, _)| board);
        let mail = self.mail.iter().map(Mail::board);
        let all = self.boards.keys().chain(listed).chain(left).chain(mail);
        all.cloned().collect()
    }

    /// The words that someone left there. Nothing if it is open, because then its fields have
    /// them.
    fn take_left(&mut self, board: &Id, of: &Words) -> Vec<Rescued> {
        let Some(kept) = self.left.remove(&(board.clone(), of.clone())) else {
            return vec![];
        };
        let open = self.boards.get(board);
        match of {
            // The mail itself comes back.
            Words::Mail => vec![],
            Words::Board => {
                if open.is_some_and(|open| open.loaded) {
                    return vec![];
                }
                let texts = Forms::<crate::BoardSpot>::kept_words(kept);
                let texts = texts.into_iter().map(|(spot, text)| Rescued {
                    what: words::of_board(&spot, None),
                    text,
                });
                texts.collect()
            }
            Words::Card(card) => {
                if self.has_fields(card) {
                    return vec![];
                }
                let title = open.and_then(|open| open.card(card));
                let title = title.map(|card| card.title.clone());
                let texts = Forms::<crate::Spot>::kept_words(kept);
                let texts = texts.into_iter().map(|(spot, text)| Rescued {
                    what: words::of_card(&spot, title.as_deref()),
                    text,
                });
                texts.collect()
            }
        }
    }

    /// Whether the fields of this card have its texts, so that the store can have older ones.
    pub(crate) fn has_fields(&self, card: &Id) -> bool {
        let sheet = self.cards.get(card);
        sheet.is_some_and(|sheet| sheet.loaded && !sheet.fresh.is_gone())
    }

    /// What the store has in this place. Empty if there is nothing.
    pub(crate) fn left_of(&self, board: &Id, of: &Words) -> &str {
        let kept = self.left.get(&(board.clone(), of.clone()));
        kept.map(String::as_str).unwrap_or_default()
    }

    /// Every text that someone hasn't finished, as the store has it, and on which board.
    pub(crate) fn left_words(&self) -> impl Iterator<Item = (&Id, &Words, &str)> {
        let all = self.left.iter();
        all.map(|((board, of), words)| (board, of, words.as_str()))
    }

    pub(crate) fn keep_words(&mut self, board: Id, of: Words, text: String) {
        let place = (board, of);
        if text.is_empty() {
            self.left.remove(&place);
        } else {
            self.left.insert(place.clone(), text);
        }
        self.hand_over(place);
    }

    /// Gives the store what there is for this place now.
    fn hand_over(&mut self, place: (Id, Words)) {
        let mark = self.number();
        let text = self.left.get(&place).cloned().unwrap_or_default();
        let own = self.unkept.entry(place.clone()).or_default();
        (own.mark, own.again) = (mark, None);
        let knows = self.taken.contains(&place);
        let (board, of) = place;
        self.store(Work::Words {
            board,
            of,
            text,
            mark,
            knows,
        });
    }

    /// The store has these words, or couldn't take them.
    fn words_kept(&mut self, place: &(Id, Words), mark: u64, kept: bool, now: Now) {
        let own = self.unkept.get_mut(place);
        let Some(own) = own.filter(|own| own.mark == mark) else {
            return;
        };
        if kept {
            self.unkept.remove(place);
            self.warned &= self.unkept.values().any(|own| own.tries > 0);
            return;
        }
        let pause = AGAIN << own.tries.min(6);
        own.tries += 1;
        own.again = Some(now.ticks + pause);
        // Nobody misses what they took back.
        if self.left.contains_key(place) && !std::mem::replace(&mut self.warned, true) {
            self.out.tell(words::NOT_KEPT);
        }
    }

    /// What the store couldn't take, once more.
    fn write_again(&mut self, now: Now, at_once: bool) {
        let due = |own: &Unkept| own.again.is_some_and(|at| at_once || at <= now.ticks);
        let due = self.unkept.iter().filter(|(_, own)| due(own));
        for place in due.map(|(place, _)| place.clone()).collect::<Vec<_>>() {
            self.hand_over(place);
        }
    }

    /// The words of this place. The store can still have older ones, and says `kept`, or that it
    /// can't read them. Then they come later.
    fn newest(&mut self, place: &(Id, Words), kept: Option<String>, now: Now) -> String {
        if kept.is_none() {
            self.missed(false, now);
        }
        let kept = kept.filter(|_| !self.unkept.contains_key(place));
        kept.unwrap_or_else(|| self.left_of(&place.0, &place.1).to_owned())
    }

    /// Something that someone wrote can't be read. Nothing is written over it, and it is read
    /// again. `is_answer` to asking for it.
    fn missed(&mut self, is_answer: bool, now: Now) {
        if !is_answer && self.rereads.wake().is_some() {
            return;
        }
        self.rereads.ended(now.ticks);
        self.unread += 1;
        // The first time can be too early, before the server has accepted the account.
        if self.unread == 2 {
            self.out.tell(words::UNREAD);
        }
    }

    /// What the store has found that an earlier start left.
    fn take_left_over(&mut self, left: Left, is_answer: bool, now: Now) {
        for (board, of, text) in left.words {
            self.take_in(board, of, text);
        }
        if left.whole {
            (self.unread, self.rereads) = (0, Again::default());
        } else {
            self.missed(is_answer, now);
        }
    }

    /// Words of a place, beside what someone has written there since without knowing of them.
    fn take_in(&mut self, board: Id, of: Words, text: String) {
        let place = (board.clone(), of.clone());
        self.taken.insert(place.clone());
        let known = self.left_of(&board, &of).to_owned();
        if known == text {
            return;
        }
        self.out.say(Say::Board(board.clone()));
        if known.is_empty() {
            // The store has it as it is. Whatever was to be written there was about something else.
            self.left.insert(place.clone(), text.clone());
            self.unkept.remove(&place);
        }
        // The fields write down both together at once.
        match &of {
            Words::Mail => return self.found_loose(&board, &text),
            Words::Board => {
                let open = self.boards.get_mut(&board);
                let open = open.filter(|open| open.loaded && !open.fresh.is_gone());
                if let Some(open) = open {
                    self.unkept.remove(&place);
                    return open.forms.join(text);
                }
            }
            Words::Card(card) if self.has_fields(card) => {
                self.unkept.remove(&place);
                if let Some(sheet) = self.cards.get_mut(card) {
                    sheet.forms.join(text);
                }
                self.out.say(Say::Card(card.clone()));
                return;
            }
            Words::Card(_) => {}
        }
        if !known.is_empty() {
            let text = match &of {
                Words::Board => Forms::<crate::BoardSpot>::joined(known, text),
                _ => Forms::<crate::Spot>::joined(known, text),
            };
            self.keep_words(board, of, text);
        }
    }

    pub(crate) fn rescue(&mut self, rescued: Vec<Rescued>) {
        if !rescued.is_empty() {
            self.out.say(Say::Rescue(rescued));
        }
    }

    fn lose_all(&mut self) {
        for board in self.known() {
            self.lose_board(&board);
        }
        for card in self.cards.keys().cloned().collect::<Vec<_>>() {
            let rescued = self.empty_card(&card, words::CARD_GONE);
            self.rescue(rescued);
        }
        for (view, search) in &mut self.searches {
            search.clear();
            self.out.say(Say::Search(*view));
        }
        self.store(Work::PurgeAll);
        (self.unread, self.rereads) = (0, Again::default());
        self.list.clear();
        self.fresh = Fresh::Gone(words::NO_BOARDS.to_owned());
        self.out.say(Say::List);
    }

    // One card.

    fn card_arrived(&mut self, card: &Id, head: i64, data: &Value, now: Now) {
        let Ok(found) = CardSnapshot::deserialize(data) else {
            return;
        };
        let Some(sheet) = self.cards.get_mut(card) else {
            return;
        };
        let was_gone = sheet.fresh.is_gone();
        if was_gone && !sheet.again.is_asked() {
            return;
        }
        sheet.again = Again::default();
        let board = found.card.board.clone();
        if was_gone {
            // What someone wrote here can still be on this device.
            let kept = self.left_of(&board, &Words::Card(card.clone())).to_owned();
            if let Some(sheet) = self.cards.get_mut(card) {
                sheet.loaded = true;
                sheet.forms.found(kept);
            }
        }
        self.show_card(card, found, Fresh::Now);
        self.place(card, &board);
        self.meet_card(card, now);
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.seq = head;
            sheet.touch(now.ticks);
        }
    }

    fn show_card(&mut self, card: &Id, found: CardSnapshot, fresh: Fresh) {
        self.name_all(found.card.summary.assignees.iter());
        self.name_all(
            found
                .comments
                .comments
                .iter()
                .map(|comment| &comment.author),
        );
        self.name_all(found.activity.iter().map(|one| &one.actor));
        let Some(sheet) = self.cards.get_mut(card) else {
            return;
        };
        sheet.replace(found);
        sheet.fresh = fresh;
        self.forget_older(card);
        self.ask_files(card);
        self.out.say(Say::Card(card.clone()));
    }

    /// An answer about older comments goes on where the ones here ended when it was asked for. With
    /// others here, there would be a gap between them that nobody sees.
    fn forget_older(&mut self, card: &Id) {
        self.asks
            .retain(|_, asked| !matches!(asked, Asked::Older(own) if own == card));
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.loading = false;
        }
    }

    /// Texts that someone writes stand beside what the card has now.
    fn meet_card(&mut self, card: &Id, now: Now) {
        let Some(sheet) = self.cards.get_mut(card) else {
            return;
        };
        sheet.meet(now.ticks);
    }

    fn card_event(&mut self, card: &Id, seq: i64, kind: &str, data: Option<&Value>, now: Now) {
        let Some(sheet) = self.cards.get_mut(card) else {
            return;
        };
        if seq <= sheet.seq {
            return;
        }
        sheet.seq = seq;
        let (Some(detail), Some(data)) = (&mut sheet.detail, data) else {
            return;
        };
        let mut people: Vec<Id> = vec![];
        match kind {
            "card" => {
                if let Ok(card) = Card::deserialize(data) {
                    people.clone_from(&card.summary.assignees);
                    detail.received(card);
                }
            }
            "comment" => {
                if let Ok(change) = CommentChange::deserialize(data) {
                    people.extend(change.comment.iter().map(|own| own.author.clone()));
                    detail.comment_changed(change);
                }
            }
            "activity" => {
                if let Ok(activity) = Activity::deserialize(data) {
                    people.push(activity.actor.clone());
                    detail.happened(activity);
                }
            }
            _ => {}
        }
        sheet.touch(now.ticks);
        self.name_all(people.iter());
        self.ask_files(card);
        self.meet_card(card, now);
        self.out.say(Say::Card(card.clone()));
    }

    /// It is deleted, or its board isn't for this person any more.
    fn lose_card(&mut self, card: &Id, now: Now) {
        let board = self.cards.get(card).and_then(|sheet| sheet.board.clone());
        let is_open = |board: &Id| {
            let open = self.boards.get(board);
            open.is_some_and(|open| !open.fresh.is_gone())
        };
        if let Some(board) = board.clone().filter(is_open) {
            // The store has the last words too then, and the board shows them. If that goes as
            // well, they are handed back with it.
            let of = Words::Card(card.clone());
            let waits = self.cards.get(card).filter(|own| own.waits_for_store());
            if let Some(text) = waits.map(|sheet| sheet.forms.text()) {
                // It hasn't said yet what it has of this card, and that stays too.
                let left = self.left_of(&board, &of).to_owned();
                self.keep_words(board, of, Forms::<crate::Spot>::joined(text, left));
            } else if self.has_fields(card)
                && let Some(sheet) = self.cards.get_mut(card)
                && let Some(text) = sheet.forms.keep(now.ticks, true)
            {
                self.keep_words(board, of, text);
            }
            let _ = self.empty_card(card, words::CARD_GONE);
            self.stop_uploads(|upload| upload.card == *card);
            return;
        }
        let rescued = self.empty_card(card, words::CARD_GONE);
        if let Some(board) = board {
            // If the board went too, this does nothing any more.
            self.keep_words(board, Words::Card(card.clone()), String::new());
        }
        self.stop_uploads(|upload| upload.card == *card);
        self.rescue(rescued);
    }

    fn empty_card(&mut self, card: &Id, why: &str) -> Vec<Rescued> {
        if let Some(edits) = self.edits.remove(card)
            && let Some(open) = self.boards.get_mut(&edits.board)
        {
            // Nobody waits for them any more.
            open.waits.remove(card);
            open.touch(card);
        }
        let Some(sheet) = self.cards.get_mut(card) else {
            return vec![];
        };
        if sheet.fresh.is_gone() {
            return vec![];
        }
        let title = sheet.card().map(|own| own.summary.title.clone());
        let texts = sheet.forms.rescue().into_iter();
        let rescued = texts.map(|(spot, text)| Rescued {
            what: words::of_card(&spot, title.as_deref()),
            text,
        });
        let rescued = rescued.collect();
        sheet.fresh = Fresh::Gone(why.to_owned());
        sheet.detail = None;
        sheet.redraw();
        sheet.files.clear();
        sheet.due = None;
        self.forget_older(card);
        self.out.say(Say::Card(card.clone()));
        rescued
    }

    fn ask_files(&mut self, card: &Id) {
        let asking = self.asks.values().filter_map(|asked| match asked {
            Asked::Files(own, files) if own == card => Some(files),
            _ => None,
        });
        let asking: Vec<Id> = asking.flatten().cloned().collect();
        let Some(sheet) = self.cards.get(card) else {
            return;
        };
        let Some(shown) = sheet.card() else {
            return;
        };
        let unknown = |file: &&Id| !sheet.files.contains_key(*file) && !asking.contains(file);
        let mut ids: Vec<Id> = shown.files.iter().filter(unknown).cloned().collect();
        ids.truncate(MAX_IDS);
        if !ids.is_empty() {
            let asked = Asked::Files(card.clone(), ids.clone());
            self.ask(asked, Get { ids });
        }
    }

    /// Asks once more what the files of this card are.
    pub fn look_again(&mut self, card: &Id, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.ask_again(now.ticks);
        }
        self.finish(now)
    }

    fn files_due(&mut self, now: Now) {
        let due = self.cards.values_mut().filter_map(|sheet| {
            let at = sheet.files_at.filter(|_| sheet.holds > 0)?;
            (at <= now.ticks).then(|| {
                sheet.files_at = None;
                sheet.id.clone()
            })
        });
        for card in due.collect::<Vec<_>>() {
            self.ask_files(&card);
        }
    }

    // Answers.

    /// The answer to a [`Want::Ask`].
    pub fn answered(&mut self, ask: u64, answer: Result<String, Failure>, now: Now) -> Out {
        match self.asks.remove(&ask) {
            Some(Asked::Search(view)) => {
                if let Some(search) = self.searches.get_mut(&view) {
                    search.answered(ask, parse::<CardPage>(answer));
                    self.out.say(Say::Search(view));
                }
            }
            Some(Asked::Older(card)) => {
                let page = parse::<CommentPage>(answer);
                if let Ok(page) = &page {
                    self.name_all(page.comments.iter().map(|own| &own.author));
                }
                if let Some(sheet) = self.cards.get_mut(&card) {
                    sheet.loading = false;
                    match page {
                        Ok(page) => {
                            if let Some(detail) = &mut sheet.detail {
                                detail.add_older(page);
                            }
                            // What an earlier start left can be about one of them.
                            sheet.meet(now.ticks);
                        }
                        Err(failure) => self.out.tell(failure.message),
                    }
                    self.out.say(Say::Card(card));
                }
            }
            Some(Asked::Files(card, ids)) => {
                let found = parse::<Vec<Attachment>>(answer);
                let sheet = self.cards.get_mut(&card);
                let sheet = sheet.filter(|sheet| !sheet.fresh.is_gone());
                if let Some(sheet) = sheet {
                    match found {
                        Ok(found) => {
                            let found = found.into_iter().map(|one| (one.id.clone(), one));
                            let mut found: BTreeMap<Id, Attachment> = found.collect();
                            for id in ids {
                                let about = found.remove(&id).map(Into::into);
                                sheet.files.insert(id, about);
                            }
                            (sheet.unknown, sheet.files_tries) = (None, 0);
                            sheet.touch(now.ticks);
                            // One question has room for only so many.
                            self.ask_files(&card);
                        }
                        Err(failure) => {
                            let pause = FILES_AGAIN << sheet.files_tries;
                            let pause = pause.max(failure.retry_after_ms.unwrap_or(0));
                            sheet.files_tries += 1;
                            let again = sheet.files_tries < FILES_TRIES;
                            sheet.files_at = again.then_some(now.ticks + pause);
                            sheet.unknown = Some(failure.message);
                        }
                    }
                    self.out.say(Say::Card(card));
                }
            }
            Some(Asked::Card(card)) => self.card_again(&card, parse::<Card>(answer), now),
            Some(Asked::Upload(number, id)) => {
                let found = parse::<Progress>(answer);
                self.with_upload(number, now, |own| {
                    if let Some(upload) = own.upload(&id) {
                        match &found {
                            Ok(progress) => upload.progress(progress),
                            Err(failure) => {
                                upload.failed(None, Trouble::of(Some(failure)), now.ticks);
                            }
                        }
                    }
                });
            }
            None => {}
        }
        self.finish(now)
    }

    /// What came of a [`Want::Store`].
    pub fn back(&mut self, back: Back, now: Now) -> Out {
        match back.0 {
            Came::List { kept, left } => {
                self.knows_left = true;
                // Also if nothing was there: until now nobody knew.
                self.out.say(Say::List);
                self.take_left_over(left, true, now);
                if let Some(kept) = kept
                    && self.fresh == Fresh::Loading
                {
                    self.list = kept.what;
                    self.sort();
                    (self.fresh, self.seq) = (Fresh::Old(kept.at), kept.cursor);
                }
                if !self.fresh.is_gone() {
                    // All of it, and not only what came since: roles can have changed while the
                    // app was closed, and no event says which boards that hides.
                    self.follow(LIST, None);
                }
                // Cards that were opened before the list was here.
                let lost = self.cards.values().filter(|sheet| sheet.board.is_none());
                for card in lost.map(|sheet| sheet.id.clone()).collect::<Vec<_>>() {
                    self.find(&card);
                }
            }
            Came::Board { board, kept, words } => self.board_kept(&board, kept, words, now),
            Came::Card { card, kept, words } => self.card_kept(&card, kept, words, now),
            Came::Left(left) => self.take_left_over(left, true, now),
            Came::Words {
                place,
                mark,
                kept,
                left,
            } => {
                self.take_left_over(left, false, now);
                self.words_kept(&place, mark, kept, now);
            }
            Came::Found { card, board: None } => self.not_kept(&card),
            Came::Found {
                card,
                board: Some(board),
            } => {
                let lost = self.cards.get(&card).is_some_and(|own| own.board.is_none());
                if lost {
                    self.place(&card, &board);
                }
            }
        }
        self.finish(now)
    }

    fn board_kept(
        &mut self,
        board: &Id,
        kept: Option<Box<Kept<BoardSnapshot>>>,
        words: Option<String>,
        now: Now,
    ) {
        let words = self.newest(&(board.clone(), Words::Board), words, now);
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        open.reads = false;
        if open.loaded || open.fresh.is_gone() {
            return;
        }
        open.loaded = true;
        open.forms.found(words);
        self.out.say(Say::Board(board.clone()));
        let from = kept.as_ref().map(|kept| kept.cursor);
        self.follow(&board_stream(board), from);
        if let Some(kept) = kept {
            let as_of = (Fresh::Old(kept.at), kept.cursor);
            self.show_board(board, kept.what, as_of, now);
        }
    }

    fn card_kept(
        &mut self,
        card: &Id,
        kept: Option<Box<KeptCard>>,
        words: Option<String>,
        now: Now,
    ) {
        let board = self.cards.get(card).and_then(|sheet| sheet.board.clone());
        let words = match board {
            Some(board) => self.newest(&(board, Words::Card(card.clone())), words, now),
            None => words.unwrap_or_default(),
        };
        let Some(sheet) = self.cards.get_mut(card) else {
            return;
        };
        sheet.reads = false;
        if sheet.loaded || sheet.fresh.is_gone() {
            return;
        }
        sheet.loaded = true;
        sheet.forms.found(words);
        self.out.say(Say::Card(card.clone()));
        match kept {
            // The server can have been faster.
            Some(kept) if sheet.detail.is_none() => {
                for file in &kept.files {
                    sheet.files.insert(file.id.clone(), Some(file.clone()));
                }
                let (at, older) = (kept.at, kept.older);
                self.show_card(card, kept.snapshot(), Fresh::Old(at));
                if let Some(sheet) = self.cards.get_mut(card) {
                    sheet.cut = older;
                    sheet.meet(now.ticks);
                }
            }
            _ if sheet.detail.is_some() => self.meet_card(card, now),
            _ => {}
        }
    }

    // The rest.

    /// Another number each time.
    pub(crate) fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Whether [`Boards::supply`] should bring another ID before the next call.
    pub fn needs_ids(&self) -> bool {
        self.ids.len() < 2
    }

    /// An ID for something new that someone makes, such as from
    /// [`Accounts::new_id`](aulora_account::Accounts::new_id).
    pub fn supply(&mut self, id: Id) {
        self.ids.push(id);
    }

    pub(crate) fn fresh_id(&mut self) -> Result<Id, String> {
        self.ids.pop().ok_or_else(|| words::UNSAVED.to_owned())
    }

    pub(crate) fn store(&mut self, work: Work) {
        self.out.wants.push(Want::Store(Job(work)));
    }

    fn follow(&mut self, stream: &str, from: Option<i64>) {
        let stream = stream.to_owned();
        self.out.wants.push(Want::Follow { stream, from });
    }

    pub(crate) fn ask(&mut self, asked: Asked, question: impl Into<Question>) {
        let ask = self.number();
        self.asks.insert(ask, asked);
        let question = question.into();
        self.out.wants.push(Want::Ask { ask, question });
    }

    fn name_all<'a>(&mut self, people: impl Iterator<Item = &'a Id>) {
        let new: BTreeSet<&Id> = people.filter(|one| !self.named.contains(*one)).collect();
        if !new.is_empty() {
            let new: Vec<Id> = new.into_iter().cloned().collect();
            self.named.extend(new.iter().cloned());
            self.out.wants.push(Want::Names(new));
        }
    }

    /// Whatever someone wrote, and cards that changed.
    fn write_down(&mut self, now: Now, at_once: bool) {
        let (mut texts, mut cards) = (vec![], vec![]);
        for (board, open) in &mut self.boards {
            // Before that the store can have words that aren't here.
            if open.loaded
                && !open.fresh.is_gone()
                && let Some(text) = open.forms.keep(now.ticks, at_once)
            {
                texts.push((board.clone(), Words::Board, text));
            }
        }
        for (card, sheet) in &mut self.cards {
            let Some(board) = sheet.board.clone().filter(|_| sheet.loaded) else {
                continue;
            };
            if sheet.fresh.is_gone() {
                continue;
            }
            if let Some(text) = sheet.forms.keep(now.ticks, at_once) {
                texts.push((board, Words::Card(card.clone()), text));
            }
            if sheet.due.is_some_and(|due| at_once || due <= now.ticks) {
                sheet.due = None;
                let at = match sheet.fresh {
                    Fresh::Old(at) => at,
                    _ => now.server,
                };
                cards.extend(sheet.kept(at).map(Work::KeepCard));
            }
        }
        for (board, of, text) in texts {
            self.keep_words(board, of, text);
        }
        for card in cards {
            self.store(card);
        }
    }

    /// Lets go of what nobody looks at any more, once all of it has its answer.
    fn sweep(&mut self, now: Now) {
        let idle = |sheet: &&Sheet| {
            sheet.holds == 0
                && !self.edits.contains_key(&sheet.id)
                && !sheet.forms.is_saving()
                && !sheet.waits_for_store()
        };
        let cards: Vec<Id> = self
            .cards
            .values()
            .filter(idle)
            .map(|s| s.id.clone())
            .collect();
        let boards = |this: &Self| -> Vec<Id> {
            let idle = |open: &&Open| open.holds == 0 && !open.is_busy();
            let idle = this.boards.values().filter(idle);
            idle.map(|open| open.id.clone()).collect()
        };
        if cards.is_empty() && boards(self).is_empty() {
            return;
        }
        self.write_down(now, true);
        for card in cards {
            self.forget_older(&card);
            if let Some(sheet) = self.cards.remove(&card) {
                self.out.wants.push(Want::Leave(card_stream(&card)));
                if let Some(board) = &sheet.board {
                    self.release(board);
                }
            }
        }
        for board in boards(self) {
            if let Some(open) = self.boards.remove(&board) {
                let stream = board_stream(&board);
                if open.fresh == Fresh::Now {
                    self.seen(vec![stream.clone()], now);
                }
                self.out.wants.push(Want::Leave(stream));
            }
        }
    }

    pub(crate) fn finish(&mut self, now: Now) -> Out {
        self.go_uploads(now);
        self.give_up_settings(now);
        if self.rereads.is_due(now.ticks) {
            self.store(Work::Reread);
        }
        if self.online {
            self.files_due(now);
            self.look_for_lost(now);
        }
        self.name_new();
        self.write_down(now, false);
        self.write_again(now, false);
        self.go_held(now);
        self.look_for_strays();
        self.sweep(now);
        let boards = self.boards.values().flat_map(|open| {
            let beaten = match &open.sent {
                Sent::Beaten { until, .. } => Some(*until),
                _ => None,
            };
            [open.forms.wake().filter(|_| open.loaded), beaten]
        });
        let cards = self
            .cards
            .values()
            .filter(|own| own.loaded && own.board.is_some());
        let cards = cards.flat_map(|sheet| [sheet.forms.wake(), sheet.due]);
        let uploads = self.uploads.iter().filter(|_| self.online);
        let uploads = uploads.map(Sending::wake);
        let again = self.unkept.values().map(|own| own.again);
        let files = self
            .cards
            .values()
            .filter(|own| self.online && own.holds > 0);
        let files = files.map(|sheet| sheet.files_at);
        let lost = self.boards.values().filter(|open| open.holds > 0);
        let lost = lost.map(|open| open.again.wake());
        let own = self.cards.values().filter(|sheet| sheet.holds > 0);
        let lost = lost.chain(own.map(|sheet| sheet.again.wake()));
        let lost = lost.chain([self.again.wake()]).filter(|_| self.online);
        let next = boards.chain(cards).chain(uploads).chain(again).chain(files);
        let next = next.chain(lost).chain([self.rereads.wake()]);
        let next = next.flatten().min();
        let mut out = std::mem::take(&mut self.out);
        out.wake = next.map(|at| at.saturating_sub(now.ticks));
        out
    }
}
