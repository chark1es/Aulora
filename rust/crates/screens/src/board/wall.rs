//! An open board, as the columns that someone swipes between.

use aulora_account::{Do, Now};
use aulora_api::Id;
use aulora_boards::{BoardSpot, Key};
use aulora_client_board::Slot;

use super::{
    Act, List, Pane, Seen, Text, Tile, action,
    columns::{Head, Looking, dropped, heads, row_name},
    desks::Desk,
    listed,
    settings::sifted,
    words,
};
use crate::{
    Client, Numbers,
    chat::Hint,
    view::{Action, Button, View},
};

const DAY: i64 = 86_400_000;
const MINUTE: i64 = 60_000;

/// One column: its rows by ID, each with something that differs when the row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cards {
    pub column: String,
    pub keys: Vec<(i64, (u64, u64, i64))>,
    /// Makes a card at the end of it. Nothing if this person may not, or it is full.
    pub add: Option<Action>,
}

/// All that a board shows, except for the cards themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wall {
    pub heads: Vec<Head>,
    /// Which column is in view.
    pub at: usize,
    pub columns: Vec<Cards>,
    /// What the filter does. A tap opens it.
    pub sifted: Option<String>,
}

/// A card in its column, with what can be done to it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walled {
    pub tile: Tile,
    pub tap: Option<Action>,
    /// A long press, and the button beside the title. It only opens a menu or a question, because
    /// its name says no more than that.
    pub more: Option<Action>,
    /// It can be dragged, and let go with [`Client::drop_card`].
    pub card: Option<Id>,
}

impl Seen<'_> {
    pub(super) fn wall_view(&self, desk: &Desk, id: &Id) -> View {
        let found = self.board(id);
        let listed_as = self.boards.listed(id).map(|board| board.name.as_str());
        let name = found.map(|(_, board)| board.name.as_str()).or(listed_as);
        let open = self.boards.board(id);
        let fresh = open.and_then(|open| {
            let is_coming = self.is_online() || open.is_reading();
            words::freshness(open.fresh(), is_coming, self.now.server)
        });
        let own = found.and_then(|(_, board)| {
            if board.archived {
                Some("This board is archived. Restore it to change it.")
            } else if board.columns.is_empty() {
                Some("This board has no columns yet.")
            } else if !self.may(id, |rights| rights.arrange()) {
                Some("You can look at this board, but not change it.")
            } else {
                None
            }
        });
        let states = [fresh.or(own.map(str::to_owned)), self.strayed(id)];
        let states: Vec<String> = states.into_iter().flatten().collect();
        let state = (!states.is_empty()).then(|| states.join(" "));
        let mut view = listed(name.unwrap_or("Board"), state, vec![]);
        if found.is_some() {
            view.shape.wall = Some((self.account, id.clone()));
            let filter = desk.looking.get(id).map(|looking| &looking.filter);
            let is_on = filter.is_some_and(|filter| !filter.is_empty());
            for (label, pane) in [
                (
                    if is_on { "Filter, on" } else { "Filter" },
                    Pane::Filter(id.clone()),
                ),
                ("More", Pane::Menu(id.clone())),
            ] {
                let act = action(self.account, Act::Open(pane));
                view.shape.buttons.push(Button::other(act, label));
            }
        }
        view
    }

    pub(super) fn filter_view(
        &self,
        numbers: &mut Numbers,
        account: &aulora_account::Account,
        desk: &Desk,
        id: &Id,
    ) -> Option<View> {
        let (_, board) = self.board(id)?;
        let mut list = List::new(account, numbers, &Pane::Filter(id.clone()));
        let looking = desk.looking.get(id).cloned().unwrap_or_default();
        self.filter(&mut list, board, &looking.filter);
        Some(listed("Filter", sifted(&looking.filter), list.rows()))
    }
}

impl Client {
    /// What a board shows now. Nothing once it is gone.
    pub fn wall(&mut self, account: u64, board: &Id) -> Option<Wall> {
        let mut numbers = std::mem::take(&mut self.numbers);
        let wall = self.wall_of(&mut numbers, account, board);
        self.numbers = numbers;
        wall
    }

    fn wall_of(&self, numbers: &mut Numbers, account: u64, id: &Id) -> Option<Wall> {
        let (seen, own, desk) = self.seen_boards(account)?;
        let (open, board) = seen.board(id)?;
        let looking = desk.looking.get(id).cloned().unwrap_or_default();
        let renamed = seen.lists.renamed();
        let may = seen.may(id, |rights| rights.arrange());
        let columns = board.columns.iter().map(|column| {
            let rows = open.rows(&column.id, &looking.filter).into_iter();
            let keys = rows.map(|row| {
                let beat = match &row.key {
                    Key::Card(card) => {
                        let timer = open.card(card).map(|card| &card.timer);
                        let runs = timer.is_some_and(|timer| timer.running.is_some());
                        // Tomorrow it is late, and a clock goes on.
                        let step = if runs { MINUTE } else { DAY };
                        seen.now.server / step
                    }
                    Key::New(_) => 0,
                };
                let id = numbers.of(own, row_name(&row.key));
                (id, (row.revision, renamed, beat))
            });
            let full = open.live().is_some_and(|live| live.is_full(column, None));
            let text = Text::Board(id.clone(), BoardSpot::NewCard(column.id.clone()));
            let add = action(account, Act::Open(Pane::Write(text)));
            Cards {
                column: column.id.clone(),
                keys: keys.collect(),
                add: (may && !full).then_some(add),
            }
        });
        Some(Wall {
            columns: columns.collect(),
            heads: heads(open, &looking.filter),
            at: looking.at(open),
            sifted: sifted(&looking.filter),
        })
    }

    /// One card, when the list of its column asks for it.
    pub fn walled(&self, account: u64, id: &Id, column: &str, at: usize) -> Option<Walled> {
        let (seen, _, desk) = self.seen_boards(account)?;
        let (open, board) = seen.board(id)?;
        let filter = desk.looking.get(id).map(|looking| looking.filter.clone());
        let rows = open.rows(column, &filter.unwrap_or_default());
        Some(match &rows.get(at)?.key {
            Key::Card(card) => {
                let act = |pane| Some(action(account, Act::Open(pane)));
                Walled {
                    tile: Tile::new(open, board, open.card(card)?, seen.lists, seen.now.server),
                    tap: act(Pane::Card(card.clone())),
                    more: act(Pane::Choices(card.clone())),
                    card: seen
                        .may(id, |rights| rights.arrange())
                        .then(|| card.clone()),
                }
            }
            Key::New(number) => {
                let new = open.new_card(*number)?;
                // Nobody else has it, so whatever someone touches first only opens its menu.
                let menu = Act::Open(Pane::Unmade(id.clone(), *number));
                let menu = new.problem.as_ref().map(|_| action(account, menu));
                Walled {
                    tile: Tile::making(new),
                    tap: menu.clone(),
                    more: menu,
                    card: None,
                }
            }
        })
    }

    /// Someone went to this column, with a swipe, its name, or a card in their hand.
    pub fn show_column(&mut self, account: u64, board: &Id, column: &str) {
        let mut is_other = false;
        self.look_at(account, board, |looking: &mut Looking| {
            is_other = looking.column.as_deref() != Some(column);
            looking.column = Some(column.to_owned());
        });
        if is_other {
            self.hints.push(Hint::Tick);
        }
    }

    /// Someone dragged a card and let it go in this column, in front of the first one of the
    /// rows `below` that is still there, or below everything. See [`drag`](super::drag).
    ///
    /// The rows are those that they saw. Others can have moved cards since the card was lifted,
    /// so the place where a row is now says nothing.
    pub fn drop_card(
        &mut self,
        account: u64,
        id: &Id,
        card: &Id,
        (column, below): (&str, &[i64]),
        now: Now,
    ) -> Vec<Do> {
        let mut numbers = std::mem::take(&mut self.numbers);
        let to = self.seen_boards(account).and_then(|(seen, own, desk)| {
            let open = seen.boards.board(id)?;
            let filter = desk.looking.get(id).map(|looking| looking.filter.clone());
            let rows = open.rows(column, &filter.unwrap_or_default());
            let names = rows.iter().map(|row| numbers.of(own, row_name(&row.key)));
            let names: Vec<i64> = names.collect();
            let mut found = below
                .iter()
                .filter_map(|id| names.iter().position(|own| own == id));
            let before = dropped(&rows, card, found.next().unwrap_or(rows.len()))?;
            Some(Slot {
                column: column.to_owned(),
                before,
            })
        });
        self.numbers = numbers;
        let Some(to) = to else {
            return vec![];
        };
        self.now = now;
        let mut out = self.with_boards(account, now, |boards, now| boards.go(card, to, now));
        self.settled(&mut out, now);
        out
    }
}
