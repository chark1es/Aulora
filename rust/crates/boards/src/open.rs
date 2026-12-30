//! One open board: its columns and cards, the cards that are being made, and the changes of
//! its settings.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aulora_api::{
    Id,
    board::{Board, BoardSnapshot, Card, CardSummary, UpdateBoard},
};
use aulora_api_client::Again;
use aulora_client_board::{Filter, Live, tracked_ms};

use crate::{BoardSpot, Form, Fresh, Setting, StrayKey, forms::Forms};

/// A card that isn't on the server yet. Show it at the end of its column. It is there again
/// after a restart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCard {
    /// Names it until the app ends.
    pub number: u64,
    pub column: String,
    pub title: String,
    /// What somebody wrote for it. A link to GitHub is more than the title that it gets.
    pub text: String,
    /// Why the server didn't take it. Offer [`Boards::send_again`](crate::Boards::send_again)
    /// and [`Boards::give_up`](crate::Boards::give_up). Nothing while it is on its way.
    pub problem: Option<String>,
}

/// What a row of a column is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Card(Id),
    New(u64),
}

/// One row of a column, for lists that only draw what is in view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: Key,
    /// Another number whenever the row looks different. Names of people and how late a card
    /// is aren't in it.
    pub revision: u64,
}

/// A change of the settings that isn't over.
#[derive(Debug)]
pub(crate) struct Changing {
    pub setting: Setting,
    /// The board that the person was looking at, with what they had changed before.
    pub seen: Board,
    /// Where someone wrote it.
    pub spot: Option<BoardSpot>,
    pub tries: u8,
}

#[derive(Debug, Default)]
pub(crate) enum Sent {
    #[default]
    Nothing,
    /// An answer is still to come.
    Away,
    /// Somebody else was faster. It goes on with the next revision, and until then this is
    /// what the server said about it. It isn't about that if nothing comes by this time.
    Beaten {
        revision: i64,
        why: String,
        until: u64,
    },
}

/// One board, for all views that show it.
#[derive(Debug)]
pub struct Open {
    pub(crate) id: Id,
    /// How many views and open cards need it.
    pub(crate) holds: u32,
    pub(crate) fresh: Fresh,
    /// When to ask for it again, if it is gone.
    pub(crate) again: Again,
    /// The last event that is in here. The same one can come twice.
    pub(crate) seq: i64,
    pub(crate) live: Option<Live>,
    /// The store has said what it has.
    pub(crate) loaded: bool,
    /// It was asked, and hasn't answered.
    pub(crate) reads: bool,
    pub(crate) forms: Forms<BoardSpot>,
    pub(crate) making: Vec<NewCard>,
    pub(crate) changing: VecDeque<Changing>,
    pub(crate) sent: Sent,
    /// What was found last without a place here.
    pub(crate) strays: BTreeSet<StrayKey>,
    /// Changes of a card that have no answer yet, as its moves.
    pub(crate) waits: BTreeMap<Id, u32>,
    revisions: BTreeMap<Id, u64>,
    /// The revision of every card that isn't in `revisions`.
    all: u64,
    beat: u64,
}

impl Open {
    pub(crate) fn new(id: Id) -> Self {
        Self {
            id,
            holds: 0,
            fresh: Fresh::Loading,
            again: Again::default(),
            seq: 0,
            live: None,
            loaded: false,
            reads: true,
            forms: Forms::default(),
            making: vec![],
            changing: VecDeque::new(),
            sent: Sent::Nothing,
            strays: BTreeSet::new(),
            waits: BTreeMap::new(),
            revisions: BTreeMap::new(),
            all: 0,
            beat: 0,
        }
    }

    pub fn id(&self) -> &Id {
        &self.id
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// The device is still looking whether it has the board. Until it is done, nobody knows
    /// whether [`Fresh::Loading`] needs a connection.
    pub fn is_reading(&self) -> bool {
        self.reads
    }

    /// Nothing until it is here, and once it is gone.
    pub fn board(&self) -> Option<&Board> {
        self.live.as_ref().map(Live::board)
    }

    /// The board with every move that isn't answered yet, by the shared rules.
    pub fn live(&self) -> Option<&Live> {
        self.live.as_ref()
    }

    pub fn card(&self, card: &Id) -> Option<&CardSummary> {
        self.live.as_ref()?.card(card)
    }

    /// Whether a change of this card is still on its way. Show it as not saved yet.
    pub fn is_waiting(&self, card: &Id) -> bool {
        self.waits.contains_key(card)
    }

    /// Whether a change of the settings is still on its way.
    pub fn is_changing(&self) -> bool {
        !self.changing.is_empty()
    }

    /// The rows of a column from top to bottom. After the cards come those that are being
    /// made, whatever the filter is.
    pub fn rows(&self, column: &str, filter: &Filter) -> Vec<Row> {
        let cards = self.live.iter().flat_map(|live| live.column(column));
        let cards = cards.filter(|card| filter.shows(card)).map(|card| Row {
            key: Key::Card(card.id.clone()),
            revision: self.revision(&card.id),
        });
        let making = self.making.iter().filter(|new| new.column == column);
        let making = making.map(|new| Row {
            key: Key::New(new.number),
            revision: u64::from(new.problem.is_some()),
        });
        cards.chain(making).collect()
    }

    /// How many cards a column has in all, and how many of them the filter shows.
    pub fn count(&self, column: &str, filter: &Filter) -> (usize, usize) {
        let held = self.live.iter().flat_map(|live| live.column(column));
        held.fold((0, 0), |(all, shown), card| {
            (all + 1, shown + usize::from(filter.shows(card)))
        })
    }

    pub fn revision(&self, card: &Id) -> u64 {
        self.revisions.get(card).copied().unwrap_or(self.all)
    }

    pub fn new_card(&self, number: u64) -> Option<&NewCard> {
        self.making.iter().find(|new| new.number == number)
    }

    /// What someone writes in this place.
    pub fn form(&self, spot: &BoardSpot) -> Option<&Form> {
        self.forms.get(spot)
    }

    /// The text to show in a field: what someone writes there, or else what is saved.
    pub fn text(&self, spot: &BoardSpot) -> &str {
        match self.forms.get(spot) {
            Some(form) => &form.writing.text,
            None => self.saved(spot).unwrap_or_default(),
        }
    }

    /// What the server has in this place. Nothing if the place is gone.
    pub fn saved(&self, spot: &BoardSpot) -> Option<&str> {
        let board = self.board()?;
        match spot {
            BoardSpot::NewCard(_) | BoardSpot::NewColumn | BoardSpot::NewLabel => Some(""),
            BoardSpot::Name => Some(&board.name),
            BoardSpot::Description => Some(&board.description),
            BoardSpot::Column(id) => {
                let own = board.columns.iter().find(|own| own.id == *id)?;
                Some(&own.name)
            }
            BoardSpot::Label(id) => {
                let own = board.labels.iter().find(|own| own.id == *id)?;
                Some(&own.name)
            }
        }
    }

    /// Whether the place of a text is gone from the board.
    pub(crate) fn is_stray(&self, spot: &BoardSpot) -> bool {
        let Some(board) = self.board() else {
            return false;
        };
        match spot {
            BoardSpot::NewCard(column) => board.columns.iter().all(|own| own.id != *column),
            _ => self.saved(spot).is_none(),
        }
    }

    /// All the time on a card until now, in milliseconds.
    pub fn tracked_ms(&self, card: &Id, server: i64) -> i64 {
        self.card(card)
            .map_or(0, |card| tracked_ms(&card.timer, server))
    }

    pub(crate) fn touch(&mut self, card: &Id) {
        self.beat += 1;
        self.revisions.insert(card.clone(), self.beat);
    }

    /// Every row looks different, such as with other labels.
    pub(crate) fn touch_all(&mut self) {
        self.beat += 1;
        self.all = self.beat;
        self.revisions.clear();
    }

    pub(crate) fn wait(&mut self, card: &Id) {
        *self.waits.entry(card.clone()).or_default() += 1;
        self.touch(card);
    }

    pub(crate) fn answered(&mut self, card: &Id) {
        if let Some(count) = self.waits.get_mut(card) {
            *count -= 1;
            if *count == 0 {
                self.waits.remove(card);
            }
            self.touch(card);
        }
    }

    /// Everything as the server has it now.
    pub(crate) fn replace(&mut self, snapshot: BoardSnapshot, head: i64) {
        match &mut self.live {
            Some(live) => live.replace(snapshot, head),
            None => self.live = Some(Live::new(snapshot, head)),
        }
        self.touch_all();
    }

    /// What was written over something that has another text now, or that is gone.
    pub(crate) fn meet(&mut self, now: u64) {
        let is_fresh = self.fresh == Fresh::Now;
        if let Some(live) = &self.live {
            let board = live.board();
            let column = |id: &str| board.columns.iter().any(|own| own.id == id);
            self.forms
                .meet_new(&BoardSpot::NewColumn, column, is_fresh, now);
            let label = |id: &str| board.labels.iter().any(|own| own.id == id);
            self.forms
                .meet_new(&BoardSpot::NewLabel, label, is_fresh, now);
        }
        let spots: Vec<BoardSpot> = self.forms.iter().map(|(spot, _)| spot.clone()).collect();
        for spot in spots {
            // The words stay if the place is gone. Saving them then says why it can't be.
            let Some(theirs) = self.saved(&spot).map(str::to_owned) else {
                continue;
            };
            self.forms.meet(&spot, &theirs, is_fresh, now);
        }
    }

    pub(crate) fn board_saved(&mut self, change: &UpdateBoard, revision: i64) {
        if let Some(live) = &mut self.live {
            live.board_saved(change, revision);
        }
        self.touch_all();
    }

    /// Whether something here would be lost, or have no one to hear its answer.
    pub(crate) fn is_busy(&self) -> bool {
        !self.waits.is_empty() || !self.changing.is_empty() || self.forms.is_saving()
    }
}

/// A card of which only the summary is here. It is enough for whatever a summary shows.
pub(crate) fn outline(board: &Id, summary: &CardSummary) -> Card {
    Card {
        board: board.clone(),
        summary: summary.clone(),
        notes: String::new(),
        checklist: vec![],
        github_links: vec![],
        links: vec![],
        files: vec![],
    }
}
