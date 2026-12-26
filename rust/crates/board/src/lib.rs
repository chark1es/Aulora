//! The offline Launch board for the native shells. It holds sample cards and
//! this session's changes, and saves nothing.

/// A stage of the work, in reading order.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Column {
    Todo,
    Doing,
    Done,
}

impl Column {
    pub const ALL: [Self; 3] = [Self::Todo, Self::Doing, Self::Done];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Todo => "To do",
            Self::Doing => "In progress",
            Self::Done => "Done",
        }
    }

    /// The next column when `forward`, otherwise the previous one.
    pub const fn beside(self, forward: bool) -> Option<Self> {
        match (self, forward) {
            (Self::Todo, true) | (Self::Done, false) => Some(Self::Doing),
            (Self::Doing, true) => Some(Self::Done),
            (Self::Doing, false) => Some(Self::Todo),
            (Self::Todo, false) | (Self::Done, true) => None,
        }
    }
}

/// Stays with a card as it moves. Unique within one board.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct CardId(pub usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: CardId,
    pub title: String,
    /// Cards added here have no owner.
    pub owner: Option<&'static str>,
    pub column: Column,
}

impl Card {
    /// Whether each word of `query` appears in the title or the owner's name.
    /// A blank query matches every card.
    pub fn matches(&self, query: &str) -> bool {
        let title = self.title.to_lowercase();
        let owner = self.owner.unwrap_or_default().to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| title.contains(word) || owner.contains(word))
    }
}

const SAMPLE: [(Column, &str, &str); 7] = [
    (
        Column::Todo,
        "Test offline maps on the July field trip",
        "Theo Park",
    ),
    (
        Column::Todo,
        "Confirm the test route with our trail guides",
        "Nina Vale",
    ),
    (Column::Todo, "Write the beta release notes", "Eli Rowan"),
    (
        Column::Doing,
        "Make the northern loop easier to read",
        "Theo Park",
    ),
    (
        Column::Doing,
        "Move the beta to July 12 on the roadmap",
        "Nina Vale",
    ),
    (Column::Done, "Publish the new field guide", "Mira Solen"),
    (
        Column::Done,
        "Match the maps to the cover palette",
        "Mira Solen",
    ),
];

/// Cards in display order. A new or moved card goes to the top of its column,
/// where the change is easy to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board(Vec<Card>);

impl Default for Board {
    fn default() -> Self {
        Self(
            SAMPLE
                .into_iter()
                .enumerate()
                .map(|(id, (column, title, owner))| Card {
                    id: CardId(id),
                    title: title.into(),
                    owner: Some(owner),
                    column,
                })
                .collect(),
        )
    }
}

impl Board {
    pub fn cards(&self) -> &[Card] {
        &self.0
    }

    pub fn card(&self, id: CardId) -> Option<&Card> {
        self.0.iter().find(|card| card.id == id)
    }

    /// Adds a card, unless the title is blank. Surrounding space is dropped.
    pub fn add(&mut self, column: Column, title: &str) -> Option<CardId> {
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        // Cards are never removed, so the count is always a free ID.
        let id = CardId(self.0.len());
        self.0.insert(
            0,
            Card {
                id,
                title: title.into(),
                owner: None,
                column,
            },
        );
        Some(id)
    }

    /// Returns false, and keeps the order, when nothing moved.
    pub fn move_to(&mut self, id: CardId, column: Column) -> bool {
        let Some(index) = self
            .0
            .iter()
            .position(|card| card.id == id && card.column != column)
        else {
            return false;
        };
        let mut card = self.0.remove(index);
        card.column = column;
        self.0.insert(0, card);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(board: &Board, column: Column) -> Vec<usize> {
        board
            .cards()
            .iter()
            .filter(|card| card.column == column)
            .map(|card| card.id.0)
            .collect()
    }

    #[test]
    fn a_new_card_tops_its_column_with_its_own_id() {
        let mut board = Board::default();
        let before = board.cards().len();
        let first = board.add(Column::Doing, "  Tester la carte 👩🏽‍💻 ").unwrap();
        let second = board.add(Column::Doing, "Pack batteries").unwrap();
        assert_eq!(board.cards().len(), before + 2);
        assert_eq!(ids(&board, Column::Doing)[..2], [second.0, first.0]);
        let card = board.card(first).unwrap();
        assert_eq!(card.title, "Tester la carte 👩🏽‍💻");
        assert_eq!(card.owner, None);
        let mut all: Vec<_> = board.cards().iter().map(|card| card.id.0).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), board.cards().len());
    }

    #[test]
    fn a_blank_title_adds_nothing() {
        let mut board = Board::default();
        for title in ["", "  ", "\t\u{2003}\n"] {
            assert_eq!(board.add(Column::Todo, title), None);
        }
        assert_eq!(board, Board::default());
    }

    #[test]
    fn a_moved_card_tops_its_new_column_and_keeps_its_content() {
        let mut board = Board::default();
        let card = board.cards()[1].clone();
        assert!(board.move_to(card.id, Column::Done));
        assert_eq!(ids(&board, Column::Todo), [0, 2]);
        assert_eq!(ids(&board, Column::Doing), [3, 4]);
        assert_eq!(ids(&board, Column::Done), [1, 5, 6]);
        let moved = board.card(card.id).unwrap();
        assert_eq!((&moved.title, moved.owner), (&card.title, card.owner));
    }

    #[test]
    fn moving_nowhere_or_an_unknown_card_changes_nothing() {
        let mut board = Board::default();
        assert!(!board.move_to(CardId(2), Column::Todo));
        assert!(!board.move_to(CardId(99), Column::Done));
        assert_eq!(board, Board::default());
    }

    #[test]
    fn the_filter_finds_every_word_in_the_title_or_owner_in_any_case() {
        let mut board = Board::default();
        board.add(Column::Todo, "Carte de MONTRÉAL").unwrap();
        let found = |query: &str| {
            let mut found: Vec<_> = board
                .cards()
                .iter()
                .filter(|card| card.matches(query))
                .map(|card| card.id.0)
                .collect();
            found.sort_unstable();
            found
        };
        assert_eq!(found(" \t").len(), board.cards().len());
        assert_eq!(found("THEO"), [0, 3]);
        assert_eq!(found("  maps  theo "), [0]);
        assert_eq!(found("maps"), [0, 6]);
        assert_eq!(found("montréal"), [7]);
        assert!(found("maps nina").is_empty());
    }
}
