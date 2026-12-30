//! What someone changes: cards, the board itself, moves, comments and files. Everything
//! shows at once, says that it isn't saved yet, and goes back with the server's reason if it
//! is refused.

use std::collections::VecDeque;

use aulora_account::Bytes;
use aulora_api::{
    Code, Failure, Id,
    attachments::Started,
    board::{
        AddComment, ArchiveBoard, ArchiveCard, Card, CardSummary, CreateBoard, DeleteBoard,
        DeleteCard, DeleteComment, DetachFile, EditComment, GetCard, MAX_FILES, MoveCard,
        StartTimer, StopTimer, UpdateCard, github_link,
    },
};
use aulora_client_board::{
    Change, Detail, ItemChange, Live, Next, Refusal, Rights, Slot, Step, Writing,
};
use aulora_client_chat::seen::{self, Seen};
use aulora_client_files::Trouble;
use aulora_conversation::Picked;
use serde_json::Value;

use crate::{
    Act, BoardSpot, Boards, FormState, Fresh, Now, Out, Read, Say, Setting, Spot, Want,
    boards::{Asked, Unkept},
    cabinet::Words,
    open::{Changing, Open, Sent, outline},
    settings, uploads,
    uploads::Sending,
    words,
};

/// How often others may be quicker before someone is told so.
const TRIES: u8 = 5;
/// A text that makes something new, and that waits for the store. It leaves only once this device
/// has its ID, or a retry after an abrupt end could make a second one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Held {
    /// A line for the checklist of this card.
    Line(Id),
    /// A column or a label of this board.
    Part(Id, BoardSpot),
}

/// How long the newer board may take to arrive that a conflict is about.
const LATE: u64 = 1500;

const REMOVED: &str = "Someone else removed this meanwhile.";
const NO_TITLE: &str = "A card needs a title.";
const NO_NAME: &str = "This needs a name.";
const COLUMN_USED: &str = "That column still has cards, or archived ones. Move them first.";
const LABEL_USED: &str = "Cards still use that label. Take it off them first.";

/// What an answer is about.
#[derive(Debug)]
pub(crate) enum Doing {
    Move {
        board: Id,
        sent: MoveCard,
    },
    Edit {
        board: Id,
        card: Id,
    },
    Setting(Id),
    NewBoard,
    /// Another text for a comment.
    Comment {
        board: Id,
        card: Id,
        spot: Spot,
        text: String,
    },
    /// Nothing but its success matters.
    Simple {
        board: Id,
        card: Option<Id>,
    },
    Start(u64),
    Finish(u64, Id),
    Attach(u64),
    /// Nobody waits for it.
    Discard,
}

impl Doing {
    pub(crate) fn is_on(&self, wanted: &Id) -> bool {
        match self {
            Self::Move { board, .. }
            | Self::Edit { board, .. }
            | Self::Setting(board)
            | Self::Comment { board, .. }
            | Self::Simple { board, .. } => board == wanted,
            Self::NewBoard
            | Self::Start(_)
            | Self::Finish(..)
            | Self::Attach(_)
            | Self::Discard => false,
        }
    }
}

struct Waiting {
    /// In [`Detail::expect`].
    number: u32,
    change: Change,
    /// The card that the person was looking at.
    seen: Card,
    /// Where they wrote it, and what.
    from: Option<(Spot, String)>,
}

/// The changes of one card. One is on its way at a time, so that the next one goes over the
/// revision that it makes.
pub(crate) struct Edits {
    pub board: Id,
    queue: VecDeque<Waiting>,
    sent: Option<Box<UpdateCard>>,
    /// The newest card that was asked for, while no view has it open.
    base: Option<Card>,
    asking: bool,
    /// The revision that was too old, and what the server said then.
    beaten: Option<(i64, String)>,
    tries: u8,
}

/// Why something isn't done.
enum Not {
    /// Somebody else changed the same.
    Contested,
    Refused(String),
}

/// An answer in the type that it should have.
fn output<T: serde::de::DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value).ok()
}

/// Whether a comment is short enough.
fn fits(text: &str) -> Result<(), String> {
    let over = text.chars().count();
    match over.saturating_sub(aulora_api::board::MAX_COMMENT) {
        0 => Ok(()),
        over => Err(format!("This is {over} characters too long.")),
    }
}

/// Whether any card has this, archived ones too.
fn any_card(live: &Live, has: impl Fn(&CardSummary) -> bool) -> bool {
    let columns = live.board().columns.iter();
    let mut cards = columns.flat_map(|column| live.column(&column.id));
    cards.any(&has) || live.archived().into_iter().any(has)
}

fn of_card(own: &DeleteCard) -> Seen {
    Seen::of(&(own.revision, own.changes))
}

fn of_board(own: &DeleteBoard) -> Seen {
    Seen::of(&(own.revision, &own.cards))
}

/// Whether a question was about what is there now. The server compares it again.
fn same(asked: Seen, now: Seen) -> Result<(), &'static str> {
    if asked == now {
        Ok(())
    } else {
        Err(seen::CHANGED)
    }
}

impl Boards {
    fn act(&mut self, doing: Doing, act: impl Into<Act>) {
        self.send(doing, Box::new(act.into()));
    }

    fn send(&mut self, doing: Doing, act_on: Box<Act>) {
        let act = self.number();
        self.acts.insert(act, (doing, act_on.clone()));
        self.out.wants.push(Want::Change { act, act_on });
    }

    /// The board of a card that is open, or on an open board.
    fn board_of(&self, card: &Id) -> Option<Id> {
        let sheet = self.cards.get(card).and_then(|sheet| sheet.board.clone());
        sheet.or_else(|| {
            let mut boards = self.boards.values();
            let found = boards.find(|open| open.card(card).is_some())?;
            Some(found.id.clone())
        })
    }

    /// The card that the person sees: whole if it is open, or else its summary.
    fn seen_card(&self, card: &Id) -> Option<Card> {
        if let Some(shown) = self.cards.get(card).and_then(|sheet| sheet.card()) {
            return Some(shown.clone());
        }
        let mut boards = self.boards.values();
        boards.find_map(|open| Some(outline(&open.id, open.card(card)?)))
    }

    fn card_deletion(&self, card: &Id) -> Option<DeleteCard> {
        let card = self.seen_card(card)?;
        Some(DeleteCard::seen(&card.summary))
    }

    fn board_deletion(&self, board: &Id) -> Option<DeleteBoard> {
        self.boards.get(board)?.live().map(Live::deletion)
    }

    /// A card with all that is in it now, for the question whether to delete it.
    pub fn card_seen(&self, card: &Id) -> Option<Seen> {
        self.card_deletion(card).as_ref().map(of_card)
    }

    /// The same for a board with every card on it.
    pub fn board_seen(&self, board: &Id) -> Option<Seen> {
        self.board_deletion(board).as_ref().map(of_board)
    }

    /// Whether this person may do something with a card that is here.
    ///
    /// # Errors
    ///
    /// The reason, if not.
    pub fn may_card(
        &self,
        card: &Id,
        now: Now,
        ask: impl FnOnce(Rights<'_>, &CardSummary) -> Result<(), Refusal>,
    ) -> Result<(), &'static str> {
        let seen = self.seen_card(card).ok_or(words::NOT_HERE)?;
        self.may(&seen.board, now, |rights| ask(rights, &seen.summary))
    }

    // Moves.

    /// Moves a card one step, as with the arrow keys. It says where the card is then.
    pub fn step(&mut self, card: &Id, step: Step, now: Now) -> Out {
        let board = self.board_of(card);
        let live = board
            .as_ref()
            .and_then(|board| self.boards.get(board)?.live());
        match live.and_then(|live| live.step(card, step)) {
            Some(to) => self.go(card, to, now),
            None => {
                self.out.say(Say::Speak(words::NO_FURTHER.to_owned()));
                self.finish(now)
            }
        }
    }

    /// Moves a card in front of another one, or to the end of a column.
    pub fn go(&mut self, card: &Id, to: Slot, now: Now) -> Out {
        if let Err(why) = self.may_card(card, now, |rights, _| rights.arrange()) {
            self.out.tell(why);
            return self.finish(now);
        }
        let Some(board) = self.board_of(card) else {
            return self.finish(now);
        };
        let Some(open) = self.boards.get_mut(&board) else {
            return self.finish(now);
        };
        let Some(live) = &mut open.live else {
            return self.finish(now);
        };
        let column = live.board().columns.iter().find(|own| own.id == to.column);
        let full = column.is_some_and(|column| live.is_full(column, Some(card)));
        let Some(sent) = live.go(card, to) else {
            if full {
                self.out.tell(words::FULL);
            }
            return self.finish(now);
        };
        let place = words::place(live, card);
        open.wait(card);
        if let Some(place) = place {
            self.out.say(Say::Speak(place));
        }
        self.out.say(Say::Board(board.clone()));
        let doing = Doing::Move {
            board,
            sent: sent.clone(),
        };
        self.act(doing, sent);
        self.finish(now)
    }

    // Changes of a card.

    /// Changes something with a click, also from the board. If somebody else was faster with
    /// the same thing, [`Say::Tell`] says so.
    pub fn change(&mut self, card: &Id, change: Change, now: Now) -> Out {
        if let Err(why) = self.edit(card, change, None, now) {
            self.out.tell(why);
        }
        self.finish(now)
    }

    /// Puts an address on github.com on the card. Everyone who sees the board sees it.
    pub fn link(&mut self, card: &Id, url: &str, now: Now) -> Out {
        let url = url.trim();
        if github_link(url).is_none() {
            self.out.tell(words::NOT_A_LINK);
            return self.finish(now);
        }
        self.change(card, Change::GithubLink(url.to_owned(), true), now)
    }

    fn edit(
        &mut self,
        card: &Id,
        change: Change,
        from: Option<(Spot, String)>,
        now: Now,
    ) -> Result<(), String> {
        self.may_card(card, now, |rights, card| rights.edit(card))?;
        let seen = self.seen_card(card).ok_or(words::NOT_HERE)?;
        let mut number = 0;
        if let Some(sheet) = self.cards.get_mut(card)
            && let Some(detail) = &mut sheet.detail
        {
            number = detail.expect(change.clone());
            sheet.redraw();
            self.out.say(Say::Card(card.clone()));
        }
        if let Some(open) = self.boards.get_mut(&seen.board) {
            open.wait(card);
            self.out.say(Say::Board(seen.board.clone()));
        }
        let edits = self.edits.entry(card.clone()).or_insert_with(|| Edits {
            board: seen.board.clone(),
            queue: VecDeque::new(),
            sent: None,
            base: None,
            asking: false,
            beaten: None,
            tries: 0,
        });
        edits.queue.push_back(Waiting {
            number,
            change,
            seen,
            from,
        });
        self.go_edits(card, now);
        Ok(())
    }

    fn go_edits(&mut self, card: &Id, now: Now) {
        while let Some(edits) = self.edits.get_mut(card) {
            if edits.sent.is_some() || edits.asking {
                return;
            }
            let Some(first) = edits.queue.front() else {
                self.edits.remove(card);
                return;
            };
            let sheet = self.cards.get(card);
            let held = sheet.and_then(|sheet| sheet.detail.as_ref().map(Detail::held));
            let next = held
                .or(edits.base.as_ref())
                .map(|held| first.change.over(&first.seen, held));
            match next {
                None => {
                    edits.asking = true;
                    self.ask(Asked::Card(card.clone()), GetCard { card: card.clone() });
                    return;
                }
                Some(Next::Send(command)) => {
                    edits.sent = Some(command.clone());
                    let (board, card) = (edits.board.clone(), card.clone());
                    self.act(Doing::Edit { board, card }, *command);
                    return;
                }
                Some(Next::Nothing) => self.edited(card, Ok(()), now),
                Some(Next::Contested) => self.edited(card, Err(Not::Contested), now),
            }
        }
    }

    /// The first change of a card is over.
    fn edited(&mut self, card: &Id, result: Result<(), Not>, now: Now) {
        let Some(edits) = self.edits.get_mut(card) else {
            return;
        };
        (edits.sent, edits.beaten, edits.tries) = (None, None, 0);
        let Some(over) = edits.queue.pop_front() else {
            return;
        };
        if let Some(open) = self.boards.get_mut(&edits.board) {
            open.answered(card);
            self.out.say(Say::Board(edits.board.clone()));
        }
        let sheet = self.cards.get_mut(card);
        if let Some(sheet) = sheet {
            if let Some(detail) = &mut sheet.detail {
                detail.settled(over.number);
                sheet.touch(now.ticks);
            }
            self.out.say(Say::Card(card.clone()));
        }
        match over.from {
            Some((spot, text)) => self.form_answered(card, &spot, &text, result, now),
            None => match result {
                Ok(()) => {}
                Err(Not::Contested) => self.out.tell(words::CONTESTED),
                Err(Not::Refused(why)) => self.out.tell(why),
            },
        }
    }

    /// What became of a text that someone saved.
    fn form_answered(
        &mut self,
        card: &Id,
        spot: &Spot,
        text: &str,
        result: Result<(), Not>,
        now: Now,
    ) {
        let Some(sheet) = self.cards.get_mut(card) else {
            // Nobody has it open. The words are kept, and this says why they are still there.
            if let Err(Not::Refused(why)) = result {
                self.out.tell(why);
            }
            return;
        };
        let there = sheet.saved(spot).is_some();
        let ticks = now.ticks;
        match result {
            Ok(()) if *spot == Spot::NewItem => sheet.forms.sent(spot, text, ticks),
            Ok(()) => sheet.forms.saved(spot, text, ticks),
            Err(Not::Contested) if there => sheet.forms.set(spot, FormState::Contested, ticks),
            Err(Not::Contested) => {
                let why = FormState::Refused(REMOVED.to_owned());
                sheet.forms.set(spot, why, ticks);
            }
            Err(Not::Refused(why)) => sheet.forms.set(spot, FormState::Refused(why), ticks),
        }
        self.out.say(Say::Card(card.clone()));
    }

    /// The card as it is now, after somebody else was faster, or for a change from the board.
    pub(crate) fn card_again(&mut self, card: &Id, answer: Result<Card, Failure>, now: Now) {
        let Some(edits) = self.edits.get_mut(card) else {
            return;
        };
        edits.asking = false;
        let beaten = edits.beaten.take();
        let not = match (&answer, beaten) {
            (Err(failure), _) => Some(failure.message.clone()),
            // The conflict is about something else, such as a label that is gone.
            (Ok(found), Some((revision, why))) if found.summary.revision == revision => Some(why),
            (Ok(_), Some(_)) => {
                edits.tries += 1;
                (edits.tries >= TRIES).then(|| words::BUSY.to_owned())
            }
            (Ok(_), None) => None,
        };
        if let Ok(found) = answer {
            let sheet = self.cards.get_mut(card);
            match sheet.filter(|sheet| sheet.detail.is_some()) {
                Some(sheet) => {
                    if let Some(detail) = &mut sheet.detail {
                        detail.received(found);
                    }
                    sheet.touch(now.ticks);
                }
                None => edits.base = Some(found),
            }
        }
        if let Some(why) = not {
            self.edited(card, Err(Not::Refused(why)), now);
        }
        self.go_edits(card, now);
    }

    // Texts of a card.

    /// Someone typed here. It is kept on this device, and [`Boards::save`] sends it.
    pub fn write(&mut self, card: &Id, spot: &Spot, text: String, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card)
            && !sheet.fresh.is_gone()
        {
            let base = sheet.saved(spot).map(str::to_owned);
            // Nothing can be written over what isn't known.
            if base.is_some() || sheet.forms.get(spot).is_some() {
                let base = base.unwrap_or_default();
                sheet.forms.write(spot.clone(), &base, text, now.ticks);
                self.out.say(Say::Card(card.clone()));
            }
        }
        self.finish(now)
    }

    /// Throws away what someone wrote here. What the server has stays. If an earlier start left
    /// another text, that one is here then.
    pub fn discard(&mut self, card: &Id, spot: &Spot, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.forms.remove(spot, now.ticks);
            sheet.meet(now.ticks);
            self.out.say(Say::Card(card.clone()));
        }
        self.finish(now)
    }

    /// For a text that is contested: saves it in place of what somebody else wrote, or of what an
    /// earlier start left. They have to have seen that.
    pub fn replace(&mut self, card: &Id, spot: &Spot, now: Now) -> Out {
        if let Some(sheet) = self.cards.get_mut(card)
            && !sheet.forms.chooses(spot, now.ticks)
            && let Some(theirs) = sheet.saved(spot).map(str::to_owned)
        {
            sheet.forms.accept(spot, &theirs, now.ticks);
        }
        self.save(card, spot, now)
    }

    /// Sends what someone wrote here, but for a new comment. See [`Boards::comment`].
    pub fn save(&mut self, card: &Id, spot: &Spot, now: Now) -> Out {
        if let Err(why) = self.save_text(card, spot, now)
            && let Some(sheet) = self.cards.get_mut(card)
        {
            let why = FormState::Refused(why);
            sheet.forms.set(spot, why, now.ticks);
            self.out.say(Say::Card(card.clone()));
        }
        self.finish(now)
    }

    fn save_text(&mut self, card: &Id, spot: &Spot, now: Now) -> Result<(), String> {
        let Some(sheet) = self.cards.get_mut(card) else {
            return Ok(());
        };
        let Some(form) = sheet.forms.get(spot) else {
            return Ok(());
        };
        if form.waits() {
            return Ok(());
        }
        // Against the card from before, there can seem to be nothing to do. It can also be older
        // than what this text goes over.
        let is_other = sheet.saved(spot) != Some(form.writing.base.as_str());
        if (is_other || sheet.forms.is_open(spot)) && sheet.fresh != Fresh::Now {
            return Ok(());
        }
        let writing = form.writing.clone();
        let tried = sheet.forms.tried(spot, writing.text.trim());
        // An older copy of the card doesn't say whether the server has this line already.
        let waits = sheet.forms.is_left(spot) && sheet.fresh != Fresh::Now;
        let text = writing.text.clone();
        let trimmed = Writing {
            base: writing.base.clone(),
            text: text.trim().to_owned(),
        };
        let change = match spot {
            Spot::Comment => return Ok(()),
            Spot::EditComment(comment) => {
                return self.edit_comment(card, comment, text, now);
            }
            Spot::Title if trimmed.text.is_empty() => return Err(NO_TITLE.to_owned()),
            Spot::Title => Change::Title(trimmed),
            Spot::Notes => Change::Notes(writing),
            Spot::Item(id) => Change::Item(ItemChange::Write {
                id: id.clone(),
                text: trimmed,
            }),
            Spot::NewItem if trimmed.text.is_empty() => return Ok(()),
            Spot::NewItem => {
                self.may_card(card, now, |rights, card| rights.edit(card))?;
                if waits {
                    return Ok(());
                }
                let id = self.new_or(tried)?;
                if let Some(sheet) = self.cards.get_mut(card) {
                    sheet.forms.tries(spot, &id, &trimmed.text, now.ticks);
                }
                self.held.insert(Held::Line(card.clone()));
                self.out.say(Say::Card(card.clone()));
                return Ok(());
            }
        };
        self.edit(card, change, Some((spot.clone(), text)), now)?;
        // Unless it is over already, because the card was that way.
        let waits = self.edits.get(card).is_some_and(|edits| {
            let mut queue = edits.queue.iter();
            queue.any(|one| one.from.as_ref().is_some_and(|(own, _)| own == spot))
        });
        if waits && let Some(sheet) = self.cards.get_mut(card) {
            sheet.forms.sends(spot, now.ticks);
        }
        Ok(())
    }

    /// Gives a text that makes something new its ID before it is written down for the first time.
    /// Then the store never has such a text without one.
    pub(crate) fn name_new(&mut self) {
        let open = self.cards.iter().filter(|(_, own)| own.loaded);
        let open = open.filter(|(_, own)| own.forms.lacks_id(&Spot::NewItem));
        for card in open.map(|(card, _)| card.clone()).collect::<Vec<_>>() {
            let Ok(id) = self.fresh_id() else { return };
            if let Some(sheet) = self.cards.get_mut(&card) {
                sheet.forms.names(&Spot::NewItem, id.to_string());
            }
        }
        for spot in [BoardSpot::NewColumn, BoardSpot::NewLabel] {
            let open = self.boards.iter().filter(|(_, own)| own.loaded);
            let open = open.filter(|(_, own)| own.forms.lacks_id(&spot));
            for board in open.map(|(board, _)| board.clone()).collect::<Vec<_>>() {
                let Ok(id) = self.fresh_id() else { return };
                if let Some(open) = self.boards.get_mut(&board) {
                    open.forms.names(&spot, id.to_string());
                }
            }
        }
    }

    /// Whether the store has all that was written there, or can't take it. Then it can still have an
    /// older text, but with the same ID.
    fn is_stored(&self, board: &Id, of: Words) -> bool {
        let unkept = self.unkept.get(&(board.clone(), of));
        unkept.is_none_or(Unkept::is_refused)
    }

    /// Sends what was held until the store has it.
    pub(crate) fn go_held(&mut self, now: Now) {
        for held in std::mem::take(&mut self.held) {
            match &held {
                Held::Line(card) => {
                    let Some(sheet) = self.cards.get(card).filter(|sheet| !sheet.fresh.is_gone())
                    else {
                        continue;
                    };
                    let of = Words::Card(card.clone());
                    let board = sheet.board.as_ref();
                    let waits = board.is_some_and(|board| !self.is_stored(board, of));
                    if waits || !sheet.loaded {
                        self.held.insert(held);
                        continue;
                    }
                    let Some((id, text, typed)) = sheet.forms.on_its_way(&Spot::NewItem) else {
                        continue;
                    };
                    let change = Change::Item(ItemChange::Add { id, text });
                    let from = Some((Spot::NewItem, typed));
                    if let Err(why) = self.edit(card, change, from, now)
                        && let Some(sheet) = self.cards.get_mut(card)
                    {
                        let why = FormState::Refused(why);
                        sheet.forms.set(&Spot::NewItem, why, now.ticks);
                        self.out.say(Say::Card(card.clone()));
                    }
                }
                Held::Part(board, spot) => {
                    let Some(open) = self.boards.get(board).filter(|open| !open.fresh.is_gone())
                    else {
                        continue;
                    };
                    if !open.loaded || !self.is_stored(board, Words::Board) {
                        self.held.insert(held);
                        continue;
                    }
                    let Some((id, name, _)) = open.forms.on_its_way(spot) else {
                        continue;
                    };
                    let setting = if *spot == BoardSpot::NewColumn {
                        Setting::AddColumn { id, name }
                    } else {
                        let color = None;
                        Setting::AddLabel { id, name, color }
                    };
                    self.change_setting(board, setting, Some(spot.clone()), now);
                }
            }
        }
    }

    /// The ID for something new: the one that it was sent with before, or a fresh one.
    fn new_or(&mut self, tried: Option<String>) -> Result<String, String> {
        match tried {
            Some(id) => Ok(id),
            None => Ok(self.fresh_id()?.to_string()),
        }
    }

    // Comments.

    /// Sends the comment that someone wrote. `mentions` are the people whose names are in
    /// it. The field is empty at once, and [`Sheet::coming`](crate::Sheet::coming) has the
    /// comment until the server does.
    pub fn comment(&mut self, card: &Id, mentions: Vec<Id>, now: Now) -> Out {
        if let Err(why) = self.say_comment(card, mentions, now)
            && let Some(sheet) = self.cards.get_mut(card)
        {
            let why = FormState::Refused(why);
            sheet.forms.set(&Spot::Comment, why, now.ticks);
            self.out.say(Say::Card(card.clone()));
        }
        self.finish(now)
    }

    fn say_comment(&mut self, card: &Id, mentions: Vec<Id>, now: Now) -> Result<(), String> {
        let sheet = self.cards.get(card);
        let form = sheet.and_then(|sheet| sheet.form(&Spot::Comment));
        let Some(body) = form.map(|form| form.writing.text.clone()) else {
            return Ok(());
        };
        if body.trim().is_empty() {
            return Ok(());
        }
        self.may_card(card, now, |rights, own| rights.comment(own))?;
        fits(&body)?;
        let board = self.board_of(card).ok_or(words::NOT_HERE)?;
        let comment = AddComment {
            card: card.clone(),
            body,
            mentions,
        };
        self.post_comment(board, comment)?;
        if let Some(sheet) = self.cards.get_mut(card) {
            sheet.forms.remove(&Spot::Comment, now.ticks);
        }
        self.out.say(Say::Card(card.clone()));
        Ok(())
    }

    /// Saves another text for a comment.
    fn edit_comment(
        &mut self,
        card: &Id,
        comment: &Id,
        text: String,
        now: Now,
    ) -> Result<(), String> {
        let all = self.cards.get(card).map(crate::Sheet::comments);
        let found = all.and_then(|all| all.iter().find(|one| one.id == *comment));
        self.may_card(card, now, |rights, own| {
            found.map_or(Err(Refusal::NotAllowed), |one| {
                rights.change_comment(one, own)
            })
        })?;
        let revision = found.map_or(0, |one| one.revision);
        let theirs = found.and_then(|one| one.body.clone()).unwrap_or_default();
        fits(&text)?;
        let board = self.board_of(card).ok_or(words::NOT_HERE)?;
        let spot = Spot::EditComment(comment.clone());
        if let Some(sheet) = self.cards.get_mut(card) {
            // It isn't what someone began from, so they have to see it first.
            let form = sheet.forms.get(&spot);
            if form.is_some_and(|form| form.writing.is_contested(&theirs)) {
                sheet.forms.set(&spot, FormState::Contested, now.ticks);
                self.out.say(Say::Card(card.clone()));
                return Ok(());
            }
            sheet.forms.sends(&spot, now.ticks);
        }
        let command = EditComment {
            comment: comment.clone(),
            revision,
            body: text.clone(),
        };
        let doing = Doing::Comment {
            board,
            card: card.clone(),
            spot,
            text,
        };
        self.act(doing, command);
        self.out.say(Say::Card(card.clone()));
        Ok(())
    }

    /// Ask first. `revision` is the one that the comment had then.
    pub fn delete_comment(&mut self, card: &Id, comment: &Id, revision: i64, now: Now) -> Out {
        let all = self.cards.get(card).map(crate::Sheet::comments);
        let own = all.and_then(|all| all.iter().find(|one| one.id == *comment));
        let Some(own) = own.cloned() else {
            return self.finish(now);
        };
        let may = self.may_card(card, now, |rights, card| rights.change_comment(&own, card));
        let command = DeleteComment {
            comment: comment.clone(),
            revision: Some(revision),
        };
        self.simple(card, may, command, now)
    }

    // What needs no more than a click.

    /// Marks the card until there is an answer. A second click does nothing.
    fn simple(
        &mut self,
        card: &Id,
        may: Result<(), &'static str>,
        act: impl Into<Act>,
        now: Now,
    ) -> Out {
        let act = Box::new(act.into());
        if let Err(why) = may {
            self.out.tell(why);
        } else if let Some(board) = self.board_of(card)
            && self.acts.values().all(|(_, own)| *own != act)
        {
            if let Some(open) = self.boards.get_mut(&board) {
                open.wait(card);
            }
            self.out.say(Say::Board(board.clone()));
            let card = Some(card.clone());
            self.send(Doing::Simple { board, card }, act);
        }
        self.finish(now)
    }

    /// Archives a card, or brings it back.
    pub fn archive_card(&mut self, card: &Id, archived: bool, now: Now) -> Out {
        let may = self.may_card(card, now, |rights, _| rights.arrange());
        let own = card.clone();
        let command = ArchiveCard {
            card: own,
            archived,
        };
        self.simple(card, may, command, now)
    }

    /// For good, with its comments and files. Ask first. `seen` is from [`Boards::card_seen`] then.
    /// If anything has come to the card since, also a comment, nothing is deleted.
    pub fn delete_card(&mut self, card: &Id, seen: Seen, now: Now) -> Out {
        let may = self.may_card(card, now, |rights, _| rights.manage());
        let Some(command) = self.card_deletion(card) else {
            self.out.tell(words::NOT_HERE);
            return self.finish(now);
        };
        let may = may.and_then(|()| same(seen, of_card(&command)));
        self.simple(card, may, command, now)
    }

    /// Starts the person's clock on this card.
    pub fn start_timer(&mut self, card: &Id, now: Now) -> Out {
        let may = self.may_card(card, now, |rights, own| rights.start_timer(own));
        self.simple(card, may, StartTimer { card: card.clone() }, now)
    }

    pub fn stop_timer(&mut self, card: &Id, now: Now) -> Out {
        let may = self.may_card(card, now, |rights, own| rights.stop_timer(own));
        self.simple(card, may, StopTimer { card: card.clone() }, now)
    }

    /// Takes a file off a card. It is deleted if no other card has it. Ask first.
    pub fn detach(&mut self, card: &Id, file: &Id, now: Now) -> Out {
        let may = self.may_card(card, now, |rights, own| rights.edit(own));
        let command = DetachFile {
            card: card.clone(),
            file: file.clone(),
        };
        self.simple(card, may, command, now)
    }

    // Boards.

    /// Makes a board with the usual columns. [`Say::MadeBoard`] follows, or why not.
    pub fn create_board(&mut self, name: &str, private: bool, members: Vec<Id>, now: Now) -> Out {
        let name = name.trim().to_owned();
        let act = Box::new(Act::from(CreateBoard {
            name: name.clone(),
            private,
            members,
        }));
        if name.is_empty() {
            self.out.tell(NO_NAME);
        } else if let Err(why) = self.may_create(now) {
            self.out.tell(why);
        } else if self.acts.values().all(|(_, own)| *own != act) {
            self.send(Doing::NewBoard, act);
        }
        self.finish(now)
    }

    /// Archives a board, or brings it back.
    pub fn archive_board(&mut self, board: &Id, archived: bool, now: Now) -> Out {
        let own = board.clone();
        let command = ArchiveBoard {
            board: own,
            archived,
        };
        let may = self.may(board, now, |rights| rights.manage());
        self.end_board(board, may, command, now)
    }

    /// For good, with everything on it. Ask first. `seen` is from [`Boards::board_seen`] then. If
    /// anything has come to the board since, also a comment, nothing is deleted.
    pub fn delete_board(&mut self, board: &Id, seen: Seen, now: Now) -> Out {
        let Some(command) = self.board_deletion(board) else {
            self.out.tell(words::NOT_HERE);
            return self.finish(now);
        };
        let may = self.may(board, now, |rights| rights.manage());
        let may = may.and_then(|()| same(seen, of_board(&command)));
        self.end_board(board, may, command, now)
    }

    fn end_board(
        &mut self,
        board: &Id,
        may: Result<(), &'static str>,
        act: impl Into<Act>,
        now: Now,
    ) -> Out {
        let act = Box::new(act.into());
        if let Err(why) = may {
            self.out.tell(why);
        } else if self.acts.values().all(|(_, own)| *own != act) {
            let (board, card) = (board.clone(), None);
            self.send(Doing::Simple { board, card }, act);
        }
        self.finish(now)
    }

    /// Changes something about a board with a click. [`Boards::save_board`] is for texts.
    pub fn set(&mut self, board: &Id, setting: Setting, now: Now) -> Out {
        if let Err(why) = self.setting(board, setting, None, now) {
            self.out.tell(why);
        }
        self.finish(now)
    }

    fn setting(
        &mut self,
        board: &Id,
        setting: Setting,
        spot: Option<BoardSpot>,
        now: Now,
    ) -> Result<(), String> {
        let shares = matches!(setting, Setting::Share { .. });
        self.may(board, now, |rights| {
            if shares {
                rights.share()
            } else {
                rights.change_board()
            }
        })?;
        let Some(open) = self.boards.get_mut(board) else {
            return Ok(());
        };
        let Some(live) = &open.live else {
            return Err(words::NOT_HERE.to_owned());
        };
        // The server says so too, and this is faster.
        match &setting {
            Setting::RemoveColumn { id, .. } if any_card(live, |card| card.column == *id) => {
                return Err(COLUMN_USED.to_owned());
            }
            Setting::RemoveLabel { id, .. } if any_card(live, |card| card.labels.contains(id)) => {
                return Err(LABEL_USED.to_owned());
            }
            _ => {}
        }
        if let Some(spot) = &spot {
            match &setting {
                Setting::AddColumn { id, name } | Setting::AddLabel { id, name, .. } => {
                    open.forms.tries(spot, id, name, now.ticks);
                    self.held.insert(Held::Part(board.clone(), spot.clone()));
                    self.out.say(Say::Board(board.clone()));
                    return Ok(());
                }
                _ => open.forms.sends(spot, now.ticks),
            }
        }
        self.change_setting(board, setting, spot, now);
        Ok(())
    }

    /// The change goes after those that are on their way.
    fn change_setting(&mut self, board: &Id, setting: Setting, spot: Option<BoardSpot>, now: Now) {
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        let Some(live) = &open.live else {
            return;
        };
        let before = open.changing.iter();
        let seen = before.fold(live.board().clone(), |board, own| own.setting.after(board));
        open.changing.push_back(Changing {
            setting,
            seen,
            spot,
            tries: 0,
        });
        self.out.say(Say::Board(board.clone()));
        self.go_settings(board, now);
    }

    pub(crate) fn go_settings(&mut self, board: &Id, now: Now) {
        while let Some(open) = self.boards.get_mut(board) {
            let (Some(live), Some(first)) = (&open.live, open.changing.front()) else {
                return;
            };
            match &open.sent {
                Sent::Away => return,
                // What it waits for hasn't come yet.
                Sent::Beaten { revision, .. } if live.board().revision <= *revision => return,
                _ => {}
            }
            let next = first.setting.over(&first.seen, live.board());
            open.sent = Sent::Nothing;
            match next {
                settings::Next::Send(act) => {
                    open.sent = Sent::Away;
                    self.send(Doing::Setting(board.clone()), act);
                    return;
                }
                settings::Next::Nothing => self.was_set(board, Ok(()), now),
                settings::Next::Contested => self.was_set(board, Err(Not::Contested), now),
            }
        }
    }

    /// The first change of the settings is over.
    fn was_set(&mut self, board: &Id, result: Result<(), Not>, now: Now) {
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        open.sent = Sent::Nothing;
        let Some(over) = open.changing.pop_front() else {
            return;
        };
        self.out.say(Say::Board(board.clone()));
        let Some(spot) = over.spot else {
            match result {
                Ok(()) => {}
                Err(Not::Contested) => self.out.tell(words::CONTESTED),
                Err(Not::Refused(why)) => self.out.tell(why),
            }
            return;
        };
        let there = open.saved(&spot).is_some();
        let text = match open.forms.get(&spot) {
            Some(form) => form.writing.text.clone(),
            None => return,
        };
        let ticks = now.ticks;
        match result {
            Ok(()) => {
                let sent = match &over.setting {
                    Setting::Name(own) | Setting::Description(own) => &own.text,
                    Setting::RenameColumn { name, .. } | Setting::RenameLabel { name, .. } => {
                        &name.text
                    }
                    Setting::AddColumn { name, .. } | Setting::AddLabel { name, .. } => name,
                    _ => &text,
                };
                // Blanks around it don't count as something new.
                let sent = if text.trim() == sent { &text } else { sent };
                if matches!(spot, BoardSpot::NewColumn | BoardSpot::NewLabel) {
                    open.forms.sent(&spot, sent, ticks);
                } else {
                    open.forms.saved(&spot, sent, ticks);
                }
            }
            Err(Not::Contested) if there => {
                open.forms.set(&spot, FormState::Contested, ticks);
            }
            Err(Not::Contested) => {
                let why = FormState::Refused(REMOVED.to_owned());
                open.forms.set(&spot, why, ticks);
            }
            Err(Not::Refused(why)) => {
                open.forms.set(&spot, FormState::Refused(why), ticks);
            }
        }
    }

    /// A conflict that no newer board followed is about something else.
    pub(crate) fn give_up_settings(&mut self, now: Now) {
        let late =
            |open: &&Open| matches!(open.sent, Sent::Beaten { until, .. } if until <= now.ticks);
        let late: Vec<Id> = self
            .boards
            .values()
            .filter(late)
            .map(|o| o.id.clone())
            .collect();
        for board in late {
            let sent = self
                .boards
                .get_mut(&board)
                .map(|o| std::mem::take(&mut o.sent));
            if let Some(Sent::Beaten { why, .. }) = sent {
                self.was_set(&board, Err(Not::Refused(why)), now);
                self.go_settings(&board, now);
            }
        }
    }

    // Texts of a board.

    /// As [`Boards::write`], for a text of the board.
    pub fn write_board(&mut self, board: &Id, spot: &BoardSpot, text: String, now: Now) -> Out {
        if let Some(open) = self.boards.get_mut(board)
            && !open.fresh.is_gone()
        {
            let base = open.saved(spot).map(str::to_owned);
            if base.is_some() || open.forms.get(spot).is_some() {
                let base = base.unwrap_or_default();
                open.forms.write(spot.clone(), &base, text, now.ticks);
                self.out.say(Say::Board(board.clone()));
            }
        }
        self.finish(now)
    }

    pub fn discard_board(&mut self, board: &Id, spot: &BoardSpot, now: Now) -> Out {
        if let Some(open) = self.boards.get_mut(board) {
            open.forms.remove(spot, now.ticks);
            open.meet(now.ticks);
            self.out.say(Say::Board(board.clone()));
        }
        self.finish(now)
    }

    /// As [`Boards::replace`], for a text of the board.
    pub fn replace_board(&mut self, board: &Id, spot: &BoardSpot, now: Now) -> Out {
        if let Some(open) = self.boards.get_mut(board)
            && !open.forms.chooses(spot, now.ticks)
            && let Some(theirs) = open.saved(spot).map(str::to_owned)
        {
            open.forms.accept(spot, &theirs, now.ticks);
        }
        self.save_board(board, spot, now)
    }

    /// Sends what someone wrote here. For [`BoardSpot::NewCard`] the field is empty at once,
    /// for the next one, and the card stands at the end of its column.
    pub fn save_board(&mut self, board: &Id, spot: &BoardSpot, now: Now) -> Out {
        if let Err(why) = self.save_board_text(board, spot, now)
            && let Some(open) = self.boards.get_mut(board)
        {
            let why = FormState::Refused(why);
            open.forms.set(spot, why, now.ticks);
            self.out.say(Say::Board(board.clone()));
        }
        self.finish(now)
    }

    fn save_board_text(&mut self, board: &Id, spot: &BoardSpot, now: Now) -> Result<(), String> {
        let Some(open) = self.boards.get(board) else {
            return Ok(());
        };
        let Some(form) = open.form(spot) else {
            return Ok(());
        };
        if form.waits() {
            return Ok(());
        }
        let is_other = open.saved(spot) != Some(form.writing.base.as_str());
        if (is_other || open.forms.is_open(spot)) && open.fresh != Fresh::Now {
            return Ok(());
        }
        let writing = Writing {
            base: form.writing.base.clone(),
            text: form.writing.text.trim().to_owned(),
        };
        let tried = open.forms.tried(spot, &writing.text);
        // An older copy of the board doesn't say whether the server has it already.
        if open.forms.is_left(spot) && open.fresh != Fresh::Now {
            self.may(board, now, |rights| rights.change_board())?;
            return Ok(());
        }
        if writing.text.is_empty() && *spot != BoardSpot::Description {
            return Err(NO_NAME.to_owned());
        }
        let setting = match spot {
            BoardSpot::NewCard(column) => return self.add_card(board, column, writing.text, now),
            BoardSpot::Name => Setting::Name(writing),
            BoardSpot::Description => Setting::Description(writing),
            BoardSpot::Column(id) => Setting::RenameColumn {
                id: id.clone(),
                name: writing,
            },
            BoardSpot::NewColumn => Setting::AddColumn {
                id: self.new_or(tried)?,
                name: writing.text,
            },
            BoardSpot::Label(id) => Setting::RenameLabel {
                id: id.clone(),
                name: writing,
            },
            BoardSpot::NewLabel => Setting::AddLabel {
                id: self.new_or(tried)?,
                name: writing.text,
                color: None,
            },
        };
        self.setting(board, setting, Some(spot.clone()), now)
    }

    // New cards.

    fn add_card(
        &mut self,
        board: &Id,
        column: &str,
        title: String,
        now: Now,
    ) -> Result<(), String> {
        self.may_add(board, column, now)?;
        self.post_card(board, column, &title, None)?;
        if let Some(open) = self.boards.get_mut(board) {
            let spot = BoardSpot::NewCard(column.to_owned());
            open.forms.remove(&spot, now.ticks);
        }
        self.out.say(Say::Board(board.clone()));
        Ok(())
    }

    /// Whether a new card can go into this column.
    pub(crate) fn may_add(&self, board: &Id, column: &str, now: Now) -> Result<(), String> {
        self.may(board, now, |rights| rights.arrange())?;
        let live = self.boards.get(board).and_then(|open| {
            let live = open.live()?;
            Some((open, live))
        });
        let (open, live) = live.ok_or(words::NOT_HERE)?;
        let own = live.board().columns.iter().find(|own| own.id == column);
        let own = own.ok_or(REMOVED)?;
        let coming = open.making.iter().filter(|new| new.column == column);
        let limit = own.wip_limit.map_or(usize::MAX, |limit| limit as usize);
        if live.column(column).len() + coming.count() >= limit {
            return Err(words::FULL.to_owned());
        }
        Ok(())
    }

    // Files.

    /// How many more files this card takes, with those that are on their way to it. Look before
    /// anything is read or copied, and say [`too_many_files`](crate::too_many_files) if they are
    /// too many.
    pub fn file_places(&self, card: &Id) -> usize {
        let there = self.seen_card(card);
        let there = there.map_or(0, |card| card.files.len().max(card.summary.files));
        let coming = self.uploads.iter().filter(|own| own.card == *card).count();
        MAX_FILES.saturating_sub(there + coming)
    }

    /// Adds a file to a card. [`Boards::uploads`] says how far it is. Nothing if they may not.
    ///
    /// The app takes out of a photo, a film or a voice where it was recorded, before it calls
    /// this: others on the board get the file as it is here. `asks` if that couldn't be done.
    /// Then it is [`Going::Asks`](crate::Going::Asks), and nothing of it leaves before
    /// [`Boards::send_anyway`] or [`Boards::stop`].
    pub fn attach(
        &mut self,
        card: &Id,
        picked: Picked,
        asks: bool,
        now: Now,
    ) -> (Option<u64>, Out) {
        let may = self.may_card(card, now, |rights, own| rights.attach(own));
        let board = self.board_of(card);
        let (Ok(()), Some(board)) = (may, board) else {
            self.out.tell(may.err().unwrap_or(words::NOT_HERE));
            self.out.wants.push(Want::Free(picked.source));
            return (None, self.finish(now));
        };
        if self.file_places(card) == 0 {
            self.out.tell(words::too_many_files());
            self.out.wants.push(Want::Free(picked.source));
            return (None, self.finish(now));
        }
        let number = self.number();
        let sending = Sending::new(number, board, card.clone(), picked, asks);
        self.uploads.push(sending);
        self.out.say(Say::Card(card.clone()));
        (Some(number), self.finish(now))
    }

    /// Someone sends a file although it may say where it was taken.
    pub fn send_anyway(&mut self, file: u64, now: Now) -> Out {
        self.with_upload(file, now, Sending::anyway);
        self.finish(now)
    }

    /// Stops a file that isn't on its card yet, or takes one away that failed.
    pub fn stop(&mut self, file: u64, now: Now) -> Out {
        self.stop_uploads(|own| own.number == file);
        self.finish(now)
    }

    /// Sends a file once more that failed.
    pub fn retry(&mut self, file: u64, now: Now) -> Out {
        self.with_upload(file, now, Sending::again);
        self.finish(now)
    }

    pub(crate) fn stop_uploads(&mut self, which: impl Fn(&Sending) -> bool) {
        let all = std::mem::take(&mut self.uploads);
        for mut own in all {
            if !which(&own) {
                self.uploads.push(own);
                continue;
            }
            if let Some(discard) = own.on_server() {
                self.act(Doing::Discard, discard);
            }
            self.out.say(Say::Card(own.card));
            self.out.wants.push(Want::Free(own.picked.source));
        }
    }

    pub(crate) fn with_upload(&mut self, file: u64, now: Now, change: impl FnOnce(&mut Sending)) {
        if let Some(own) = self.uploads.iter_mut().find(|own| own.number == file) {
            change(own);
            own.look(now.ticks);
            self.out.say(Say::Card(own.card.clone()));
        }
    }

    pub(crate) fn go_uploads(&mut self, now: Now) {
        if !self.online {
            return;
        }
        let mut moves = vec![];
        for own in &mut self.uploads {
            while let Some(next) = own.next(now.ticks) {
                moves.push((own.number, next));
            }
        }
        for (number, next) in moves {
            match next {
                uploads::Move::Read(read) => self.out.wants.push(Want::Read(read)),
                uploads::Move::Ask(question) => {
                    if let crate::Question::GetProgress(own) = &question {
                        let asked = Asked::Upload(number, own.id.clone());
                        self.ask(asked, question);
                    }
                }
                uploads::Move::Act(act) => {
                    let doing = match &*act {
                        Act::Start(_) => Doing::Start(number),
                        Act::Finish(own) => Doing::Finish(number, own.id.clone()),
                        _ => Doing::Attach(number),
                    };
                    self.send(doing, act);
                }
            }
        }
    }

    /// The bytes of a [`Want::Read`], or nothing if they can't be read any more.
    pub fn read(&mut self, read: Read, bytes: Option<Bytes>, now: Now) -> Out {
        // A file that is shorter by now is another one.
        let length = read.bytes.end - read.bytes.start;
        let bytes = bytes.filter(|bytes| bytes.0.len() as u64 == length);
        let mut all = self.uploads.iter_mut();
        let own = all.find(|own| own.number == read.file && own.has(&read.upload));
        let Some(own) = own else {
            return self.finish(now);
        };
        if let Some(bytes) = bytes {
            let put = self.number();
            let path = read.path.clone();
            self.puts.insert(put, read);
            self.out.wants.push(Want::Put { put, path, bytes });
        } else {
            let gone = own.unreadable();
            self.out.say(Say::Card(own.card.clone()));
            if let Some(gone) = gone {
                self.act(Doing::Discard, gone);
            }
        }
        self.finish(now)
    }

    /// What came of a [`Want::Put`].
    pub fn arrived(&mut self, put: u64, result: Result<(), Failure>, now: Now) -> Out {
        if let Some(read) = self.puts.remove(&put) {
            self.with_upload(read.file, now, |own| {
                if let Some(upload) = own.upload(&read.upload) {
                    match &result {
                        Ok(()) => upload.arrived(read.piece),
                        Err(failure) => {
                            let trouble = Trouble::of(Some(failure));
                            upload.failed(Some(read.piece), trouble, now.ticks);
                        }
                    }
                }
            });
        }
        self.finish(now)
    }

    // Answers.

    /// What came of a [`Want::Change`]: what the server returned, or why not.
    pub fn done(&mut self, act: u64, result: Result<Value, Failure>, now: Now) -> Out {
        if let Some((doing, act)) = self.acts.remove(&act) {
            self.did(doing, &act, result, now);
        }
        self.finish(now)
    }

    fn did(&mut self, doing: Doing, act: &Act, result: Result<Value, Failure>, now: Now) {
        match doing {
            Doing::Move { board, sent } => {
                if let Some(open) = self.boards.get_mut(&board) {
                    if let Some(live) = &mut open.live {
                        // Without the number, the next order is taken for the one with it.
                        let done = result.as_ref().ok().cloned();
                        live.answered(&sent, done.map(|own| output(own).unwrap_or_default()));
                    }
                    open.answered(&sent.card);
                    self.out.say(Say::Board(board));
                }
                self.explain(result);
            }
            Doing::Edit { card, .. } => self.card_saved(&card, result, now),
            Doing::Setting(board) => self.board_saved(&board, act, result, now),
            Doing::NewBoard => match result {
                Ok(value) => {
                    if let Some(board) = output::<Id>(value) {
                        self.out.say(Say::MadeBoard(board));
                    }
                }
                failed => self.explain(failed),
            },
            Doing::Comment {
                card, spot, text, ..
            } => {
                let result = match result {
                    Ok(value) => {
                        self.comment_saved(&card, &spot, &text, output::<i64>(value));
                        Ok(())
                    }
                    // Theirs shows with its event. Until then, trying again changes nothing.
                    Err(failure) if failure.code == Code::Conflict => {
                        let sheet = self.cards.get(&card);
                        let theirs = sheet.and_then(|sheet| sheet.saved(&spot));
                        // Both can have written the same.
                        if theirs == Some(text.as_str()) {
                            Ok(())
                        } else {
                            Err(Not::Contested)
                        }
                    }
                    Err(failure) => Err(Not::Refused(failure.message)),
                };
                self.form_answered(&card, &spot, &text, result, now);
            }
            Doing::Simple { board, card } => {
                if let (Some(open), Some(card)) = (self.boards.get_mut(&board), card) {
                    open.answered(&card);
                }
                self.out.say(Say::Board(board));
                self.explain(result);
            }
            Doing::Start(number) => {
                let started = result.map(output::<Started>);
                self.with_upload(number, now, |own| match started {
                    Ok(Some(started)) => own.started(&started),
                    Ok(None) => own.failed(Trouble::Later(None), now.ticks),
                    Err(failure) => own.failed(Trouble::of(Some(&failure)), now.ticks),
                });
            }
            Doing::Finish(number, id) => self.with_upload(number, now, |own| match &result {
                Ok(_) => own.finished(&id),
                Err(failure) => {
                    if let Some(upload) = own.upload(&id) {
                        upload.failed(None, Trouble::of(Some(failure)), now.ticks);
                    }
                }
            }),
            Doing::Attach(number) => match result {
                Ok(_) => {
                    let mut all = self.uploads.iter();
                    if let Some(at) = all.position(|own| own.number == number) {
                        let own = self.uploads.remove(at);
                        self.out.say(Say::Card(own.card));
                        self.out.wants.push(Want::Free(own.picked.source));
                    }
                }
                Err(failure) => self.with_upload(number, now, |own| {
                    own.failed(Trouble::of(Some(&failure)), now.ticks);
                }),
            },
            Doing::Discard => {}
        }
    }

    fn comment_saved(&mut self, card: &Id, spot: &Spot, text: &str, revision: Option<i64>) {
        let sheet = self.cards.get_mut(card);
        let detail = sheet.and_then(|sheet| sheet.detail.as_mut());
        if let (Spot::EditComment(comment), Some(detail), Some(revision)) = (spot, detail, revision)
        {
            detail.comment_saved(comment, text, revision);
        }
    }

    fn explain(&mut self, result: Result<Value, Failure>) {
        if let Err(failure) = result {
            self.out.tell(failure.message);
        }
    }

    fn card_saved(&mut self, card: &Id, result: Result<Value, Failure>, now: Now) {
        let Some(edits) = self.edits.get_mut(card) else {
            return;
        };
        let Some(sent) = edits.sent.take() else {
            return;
        };
        match result {
            Ok(value) => {
                // Whoever has it open knows the next revision, and others ask for it.
                edits.base = None;
                let sheet = self.cards.get_mut(card);
                if let (Some(sheet), Some(revision)) = (sheet, output::<i64>(value))
                    && let Some(detail) = &mut sheet.detail
                {
                    detail.saved(&sent, revision);
                }
                self.edited(card, Ok(()), now);
            }
            Err(failure) if failure.code == Code::Conflict => {
                edits.beaten = Some((sent.revision, failure.message));
                edits.asking = true;
                self.ask(Asked::Card(card.clone()), GetCard { card: card.clone() });
                return;
            }
            Err(failure) => self.edited(card, Err(Not::Refused(failure.message)), now),
        }
        self.go_edits(card, now);
    }

    fn board_saved(&mut self, board: &Id, act: &Act, result: Result<Value, Failure>, now: Now) {
        let Some(open) = self.boards.get_mut(board) else {
            return;
        };
        let revision = match act {
            Act::UpdateBoard(change) => change.revision,
            Act::ShareBoard(change) => change.revision,
            _ => return,
        };
        match result {
            Ok(value) => {
                if let (Act::UpdateBoard(change), Some(revision)) = (act, output::<i64>(value)) {
                    open.board_saved(change, revision);
                }
                self.was_set(board, Ok(()), now);
            }
            Err(failure) if failure.code == Code::Conflict => {
                let tries = open.changing.front_mut().map_or(0, |first| {
                    first.tries += 1;
                    first.tries
                });
                if tries >= TRIES {
                    let why = Not::Refused(words::BUSY.to_owned());
                    self.was_set(board, Err(why), now);
                } else {
                    open.sent = Sent::Beaten {
                        revision,
                        why: failure.message,
                        until: now.ticks + LATE,
                    };
                }
            }
            Err(failure) => self.was_set(board, Err(Not::Refused(failure.message)), now),
        }
        self.go_settings(board, now);
    }
}
