//! Boards on a phone: the list, a board as one column at a time, a card, and everything that
//! someone can change there. `aulora-boards` keeps all of it current and decides what is
//! allowed. This says what each screen shows and what a tap means.

mod card;
mod columns;
mod desks;
pub mod drag;
mod pick;
mod settings;
mod strays;
mod tile;
mod wall;
mod words;
mod write;

use aulora_account::{Account, Lists};
use aulora_api::{
    Id,
    board::{Board, CardSummary, Priority},
};
use aulora_boards::{BoardSpot, Boards, Now, Open, Spot, StrayKey};
use aulora_client_board::{Refusal, Rights, Step};
use aulora_client_chat::seen;
use serde::{Deserialize, Serialize};

pub(crate) use self::desks::Desks;
pub use self::{
    columns::Head,
    settings::Sift,
    tile::{Detail, Fact, Mark, State, Tile, Tone},
    wall::{Cards, Wall, Walled},
};
use crate::{
    Numbers, rows,
    view::{Action, Button, Kind, Row, Shape, Sign, View},
};
pub use aulora_client_board::day::{day_of, start_of};

/// Which day of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum When {
    Start,
    Due,
}

/// What is chosen for a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pick {
    Column,
    Priority,
    People,
    Labels,
    Day(When),
    /// With the calendar of the phone.
    OtherDay(When),
    Estimate,
}

/// Where a text belongs that someone writes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Text {
    Card(Id, Spot),
    Board(Id, BoardSpot),
    /// An address on github.com for this card.
    Link(Id),
    /// The estimate of this card in minutes.
    Estimate(Id),
    /// The most cards that this column of the board takes at once.
    Limit(Id, String),
    /// Part of a title, for the filter of this board.
    Filter(Id),
    /// The name of a board that isn't there yet.
    NewBoard,
}

/// Something that can't be undone, so someone is asked first. Each one says what they saw then: a
/// mark of all of it, the revision, or something that nobody can change. Until the yes, others can.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ask {
    /// With all that is in it.
    DeleteCard(Id, seen::Seen),
    /// With every card on it.
    DeleteBoard(Id, seen::Seen),
    DeleteComment(Id, Id, i64),
    /// Takes this file off the card.
    Detach(Id, Id),
    /// Takes this address off the card.
    Unlink(Id, String),
    /// Something that isn't on this board and that nobody else has.
    Drop(Id, StrayKey, seen::Seen),
}

/// What someone adds to a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Photos,
    Files,
}

/// What can be open of boards, on top of a workspace's first screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    List,
    Archived,
    /// Making a board.
    New,
    Search,
    Board(Id),
    Card(Id),
    /// What a long press on a card offers.
    Choices(Id),
    /// The same for a new card on this board that the server didn't take, by its number.
    Unmade(Id, u64),
    Pick(Id, Pick),
    /// A line of the checklist.
    Item(Id, String),
    Comment(Id, Id),
    /// The addresses in this piece of its description.
    Links(Id, usize),
    Write(Text),
    Ask(Ask),
    Filter(Id),
    /// Everything about this board that isn't a card.
    Menu(Id),
    About(Id),
    Columns(Id),
    Column(Id, String),
    Labels(Id),
    Label(Id, String),
    People(Id),
    /// Its archived cards.
    Stored(Id),
    /// What someone wrote there and that didn't get in, and one of those.
    Strays(Id),
    Stray(Id, StrayKey),
}

impl Pane {
    /// Whether it is there again after a restart. What someone writes is kept apart from
    /// this, and stands on the card or the board that it belongs to.
    pub(crate) fn lasts(&self) -> bool {
        matches!(
            self,
            Self::List | Self::Archived | Self::Board(_) | Self::Card(_)
        )
    }

    /// It is only there to choose from, and closes with the choice.
    fn is_menu(&self) -> bool {
        match self {
            Self::Choices(_)
            | Self::Unmade(..)
            | Self::Item(..)
            | Self::Comment(..)
            | Self::Links(..)
            | Self::Column(..)
            | Self::Label(..)
            | Self::Stray(..)
            | Self::Ask(_) => true,
            Self::Pick(_, pick) => pick.is_one(),
            _ => false,
        }
    }

    /// The board that has to be open for it.
    fn board(&self) -> Option<&Id> {
        match self {
            Self::Board(board)
            | Self::Filter(board)
            | Self::Menu(board)
            | Self::About(board)
            | Self::Columns(board)
            | Self::Column(board, _)
            | Self::Labels(board)
            | Self::Label(board, _)
            | Self::People(board)
            | Self::Stored(board)
            | Self::Strays(board)
            | Self::Stray(board, _)
            | Self::Unmade(board, _)
            | Self::Ask(Ask::DeleteBoard(board, _) | Ask::Drop(board, ..))
            | Self::Write(Text::Board(board, _) | Text::Limit(board, _) | Text::Filter(board)) => {
                Some(board)
            }
            _ => None,
        }
    }

    /// The card that has to be open for it, with everything that is on it. A menu on a board
    /// only needs what the board has.
    fn card(&self) -> Option<&Id> {
        match self {
            Self::Card(card)
            | Self::Item(card, _)
            | Self::Comment(card, _)
            | Self::Links(card, _)
            | Self::Write(Text::Card(card, _) | Text::Link(card) | Text::Estimate(card))
            | Self::Ask(
                Ask::DeleteComment(card, ..) | Ask::Detach(card, _) | Ask::Unlink(card, _),
            ) => Some(card),
            _ => None,
        }
    }
}

/// What a tap means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    /// Moves a card, as dragging does.
    Step(Id, Step),
    /// To the end of another column.
    MoveTo(Id, String),
    Priority(Id, Priority),
    Person(Id, Id, bool),
    Label(Id, String, bool),
    /// `2026-12-28`, or no day.
    Day(Id, When, Option<String>),
    /// In minutes.
    Estimate(Id, Option<u32>),
    Tick(Id, String, bool),
    /// In front of another line, or to the end.
    MoveItem(Id, String, Option<String>),
    /// With what the line said when they chose it.
    RemoveItem(Id, String, String),
    Timer(Id, bool),
    Archive(Id, bool),
    /// Loads the comments before those that are here.
    Older(Id),
    /// Asks once more what the files of this card are.
    LookAgain(Id),
    /// The app lets someone choose a photo or a file for this card, and hands it to
    /// [`Client::attach_to_card`](crate::Client::attach_to_card).
    AddFile(Id, Source),
    /// Opens a file of a card.
    File(Id),
    /// Sends a file again that didn't arrive.
    Again(u64),
    Stop(u64),
    /// Sends a photo or a film to the card, although it may say where it was taken.
    Anyway(u64),
    /// Sends a new card or a comment again that the server didn't take.
    Retry(u64),
    /// Makes a card in this column of one that didn't get in.
    PutStray(Id, StrayKey, String),
    Copy(String),
    /// Opens this address in the browser.
    Browse(String),
    Channel(Id),
    /// A message of a channel, which comes first.
    Message(Id, Id),
    /// Saves a text, goes on over what somebody else wrote, or throws it away.
    Save(Text),
    Replace(Text),
    Discard(Text),
    /// Brings this column into view.
    Show(Id, String),
    Filter(Id, Sift),
    Unfilter(Id),
    MoreHits,
    /// Whether the board that someone makes is private.
    NewPrivate(bool),
    ArchiveBoard(Id, bool),
    MoveColumn(Id, String, Option<String>),
    /// With its name when they chose it.
    RemoveColumn(Id, String, String),
    ColorLabel(Id, String, String),
    /// The same.
    RemoveLabel(Id, String, String),
    Private(Id, bool),
    Member(Id, Id, bool),
    /// Someone was asked, and is sure.
    Sure(Ask),
}

pub(crate) fn action(account: u64, act: Act) -> Action {
    Action::Board(account, act)
}

/// The rows of one screen, where a tap is something about boards.
pub(crate) struct List<'a> {
    account: u64,
    all: rows::List<'a>,
}

impl<'a> List<'a> {
    fn new(account: &'a Account, numbers: &'a mut Numbers, pane: &Pane) -> Self {
        let screen = format!("board {pane:?}");
        Self {
            account: account.number,
            all: rows::List::new(account, numbers, screen),
        }
    }

    fn row(&mut self, key: &str, title: impl Into<String>, detail: impl Into<String>) -> &mut Row {
        self.all.row(key, title, detail)
    }

    fn tap(
        &mut self,
        key: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
        act: Act,
        spoken: &'static str,
    ) -> &mut Row {
        let action = action(self.account, act);
        self.all.tap(key, title, detail, action, spoken)
    }

    fn heading(&mut self, title: impl Into<String>) {
        self.all.heading(title);
    }

    fn rows(self) -> Vec<Row> {
        self.all.rows
    }
}

/// Marks a row as one out of several, of which one is chosen.
fn one(row: &mut Row, is_chosen: bool) {
    row.check = Some(is_chosen);
    row.sign = Sign::One;
}

/// Everything that a screen needs to know of one account's boards.
pub(crate) struct Seen<'a> {
    pub account: u64,
    pub me: &'a Id,
    pub boards: &'a Boards,
    /// Files that someone chose, and of which the phone has no copy yet.
    pub coming: &'a [desks::Coming],
    pub lists: &'a Lists,
    pub now: Now,
}

impl<'a> Seen<'a> {
    fn is_online(&self) -> bool {
        self.boards.is_online()
    }

    fn may(&self, board: &Id, ask: impl FnOnce(Rights<'_>) -> Result<(), Refusal>) -> bool {
        self.boards.may(board, self.now, ask).is_ok()
    }

    fn may_card(
        &self,
        card: &Id,
        ask: impl FnOnce(Rights<'_>, &CardSummary) -> Result<(), Refusal>,
    ) -> bool {
        self.boards.may_card(card, self.now, ask).is_ok()
    }

    fn board(&self, board: &Id) -> Option<(&'a Open, &'a Board)> {
        let open = self.boards.board(board)?;
        Some((open, open.board()?))
    }

    /// A card on any board that is open.
    fn find(&self, card: &Id) -> Option<(&'a Open, &'a Board, &'a CardSummary)> {
        let own = self.boards.card(card).and_then(|sheet| sheet.board());
        let (open, board) = match own {
            Some(board) => self.board(board)?,
            None => self
                .boards
                .list()
                .iter()
                .filter_map(|listed| self.board(&listed.id))
                .find(|(open, _)| open.card(card).is_some())?,
        };
        Some((open, board, open.card(card)?))
    }

    /// Everyone whose name is here, and these too, by name.
    fn everyone(&self, also: &[Id]) -> Vec<(Id, String)> {
        let known = self.lists.people();
        let mut people: Vec<(Id, String)> = known
            .map(|(id, name)| (id.clone(), name.to_owned()))
            .collect();
        for id in also {
            if !people.iter().any(|(own, _)| own == id) {
                people.push((id.clone(), self.lists.called(id).to_owned()));
            }
        }
        people.sort_by_cached_key(|(id, name)| (name.to_lowercase(), id.clone()));
        people
    }

    /// Who can be on the cards of this board, and whoever is already.
    fn people(&self, board: &Board, also: &[Id]) -> Vec<(Id, String)> {
        if !board.private {
            return self.everyone(also);
        }
        let mut people = self.everyone(&board.members);
        people.retain(|(id, _)| board.members.contains(id) || also.contains(id));
        people
    }

    /// The title of a card for a question or above a text.
    fn title(&self, card: &Id) -> String {
        match self.find(card) {
            Some((_, _, card)) if card.damaged => tile::UNREADABLE.into(),
            Some((_, _, card)) => format!("“{}”", card.title),
            None => "this card".into(),
        }
    }
}

/// A list on a screen of its own.
fn listed(title: impl Into<String>, status: Option<String>, rows: Vec<Row>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            is_list: true,
            ..Shape::default()
        },
        status,
        busy: false,
        rows,
    }
}

impl Seen<'_> {
    /// A screen of boards. `None` for those that `desks` draws, because they need to know
    /// what someone looks at.
    fn view(&self, numbers: &mut Numbers, account: &Account, pane: &Pane) -> Option<View> {
        let mut list = List::new(account, numbers, pane);
        let open = |act| Button::other(action(self.account, Act::Open(act)), "");
        let named = |button: Button, label: &str| Button {
            label: label.into(),
            ..button
        };
        let board = pane.board().and_then(|board| self.board(board));
        let gone = pane.board().and_then(|board| {
            let open = self.boards.board(board)?;
            let is_coming = self.is_online() || open.is_reading();
            words::freshness(open.fresh(), is_coming, self.now.server)
        });
        Some(match pane {
            Pane::List | Pane::Archived => {
                let archived = *pane == Pane::Archived;
                self.boards(&mut list, archived);
                let mut view = listed(
                    if archived {
                        "Archived boards"
                    } else {
                        "Boards"
                    },
                    self.no_boards(archived),
                    list.rows(),
                );
                if !archived {
                    let buttons = &mut view.shape.buttons;
                    buttons.push(named(open(Pane::Search), "Search"));
                    if self.boards.may_create(self.now).is_ok() {
                        buttons.push(named(open(Pane::New), "New board"));
                    }
                }
                view
            }
            Pane::Search => {
                let status = self.hits(&mut list, desks::VIEW);
                let mut view = listed("Search cards", status, list.rows());
                view.shape.fields = vec![Kind::SearchCards];
                view
            }
            Pane::Card(id) => {
                let sheet = self.boards.card(id)?;
                self.card_rows(&mut list, sheet);
                let is_coming = self.is_online() || sheet.is_reading();
                let state = words::freshness(sheet.fresh(), is_coming, self.now.server);
                let card = sheet.card();
                let away = card.filter(|card| card.summary.archived);
                let away = away.map(|_| "This card is archived. Restore it to change it.".into());
                let title = card.and_then(|card| self.board(&card.board));
                let title = title.map_or("Card", |(_, board)| board.name.as_str());
                listed(title, state.or(away), list.rows())
            }
            Pane::Choices(id) => {
                self.choices(&mut list, id);
                let gone = list.all.rows.is_empty();
                let gone = gone.then(|| "This card isn’t here any more.".into());
                listed(self.title(id), gone, list.rows())
            }
            Pane::Pick(id, pick) => {
                self.picks(&mut list, id, *pick);
                let mut view = listed(pick.title(), None, list.rows());
                if let Pick::OtherDay(when) = pick {
                    view.shape.is_list = false;
                    view.shape.day = self.first_day(id, *when);
                }
                view
            }
            Pane::Item(id, item) => {
                // They can have opened this long ago, and it is about what the line says now.
                let text = self.item(&mut list, id, item);
                listed("Checklist", text, list.rows())
            }
            Pane::Comment(id, comment) => {
                let text = self.comment_choices(&mut list, id, comment);
                listed("Comment", text, list.rows())
            }
            Pane::Links(id, at) => {
                self.addresses(&mut list, id, *at);
                listed("Links", None, list.rows())
            }
            Pane::Ask(ask) => self.asks(ask),
            Pane::Menu(_) => {
                let (open, board) = board?;
                self.menu(&mut list, open, board);
                listed(board.name.as_str(), gone, list.rows())
            }
            Pane::About(_) => {
                let (open, board) = board?;
                self.about(&mut list, open, board);
                listed("Name and description", gone, list.rows())
            }
            Pane::Columns(_) => {
                let (open, board) = board?;
                self.columns(&mut list, open, board);
                listed("Columns", gone, list.rows())
            }
            Pane::Column(_, column) => {
                let (_, board) = board?;
                self.column(&mut list, board, column);
                let name = board.columns.iter().find(|own| own.id == *column);
                let name = name.map_or("Column", |own| own.name.as_str());
                listed(name, gone, list.rows())
            }
            Pane::Labels(_) => {
                let (open, board) = board?;
                self.labels(&mut list, open, board);
                listed("Labels", gone, list.rows())
            }
            Pane::Label(_, label) => {
                let (_, board) = board?;
                self.label(&mut list, board, label);
                let name = board.labels.iter().find(|own| own.id == *label);
                let name = name.map_or("Label", |own| own.name.as_str());
                listed(name, gone, list.rows())
            }
            Pane::People(_) => {
                let (_, board) = board?;
                self.readers(&mut list, board);
                listed("Who can see it", gone, list.rows())
            }
            Pane::Stored(_) => {
                let (open, _) = board?;
                self.stored(&mut list, open);
                let none = list.all.rows.is_empty();
                let none = none.then(|| "There are no archived cards.".into());
                listed("Archived cards", gone.or(none), list.rows())
            }
            Pane::Unmade(_, number) => {
                let (open, _) = board?;
                self.unmade(list, open, *number)
            }
            Pane::Strays(id) => self.strays(list, id),
            Pane::Stray(_, key) => {
                let (_, board) = board?;
                self.stray(list, board, key)
            }
            Pane::Board(_) | Pane::Filter(_) | Pane::Write(_) | Pane::New => return None,
        })
    }

    fn asks(&self, ask: &Ask) -> View {
        let (title, text, sure) = match ask {
            Ask::DeleteCard(id, _) => (
                format!("Delete {}?", self.title(id)),
                "Its description, comments and files are gone for everyone. You can archive it \
                 instead.",
                "Delete",
            ),
            Ask::DeleteBoard(id, _) => {
                let board = self.boards.listed(id);
                let name = board.map_or("this board", |board| board.name.as_str());
                (
                    format!("Delete “{name}”?"),
                    "Everything on it is gone for everyone. You can archive it instead.",
                    "Delete",
                )
            }
            Ask::DeleteComment(..) => (
                "Delete this comment?".into(),
                "It is gone for everyone.",
                "Delete",
            ),
            Ask::Detach(..) => (
                "Remove this file?".into(),
                "It is deleted if no other card has it.",
                "Remove",
            ),
            Ask::Unlink(_, url) => (
                "Remove this link?".into(),
                // The address says best which one it is.
                url.as_str(),
                "Remove",
            ),
            Ask::Drop(..) => (
                "Discard what you wrote?".into(),
                "It isn’t on the board, so nobody else has it. Nothing brings it back.",
                "Discard",
            ),
        };
        View {
            shape: Shape {
                title,
                text: Some(text.into()),
                buttons: vec![
                    Button::danger(action(self.account, Act::Sure(ask.clone())), sure),
                    Button::other(Action::Back, "Cancel"),
                ],
                goes_back: true,
                ..Shape::default()
            },
            status: None,
            busy: false,
            rows: vec![],
        }
    }
}
