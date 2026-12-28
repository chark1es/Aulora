//! An open board on a phone: one column at a time, and the names of all of them above it.

use aulora_api::Id;
use aulora_boards::{Key, Open, Row};
use aulora_client_board::Filter;

use super::words::many;

/// The name of a column above the board. A tap brings the column into view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub column: String,
    pub name: String,
    /// How many cards it has: `3`, `3/5` with a limit, or `1 of 3` with a filter.
    pub count: String,
    pub is_full: bool,
    /// All of it in words.
    pub spoken: String,
}

/// What someone looks at on one board. It belongs to this phone alone.
#[derive(Clone, Debug, Default)]
pub struct Looking {
    /// The column in view. Nothing means the first one.
    pub column: Option<String>,
    pub filter: Filter,
}

impl Looking {
    /// Which column is in view. Somebody can have removed it, and then the first one is.
    pub fn at(&self, open: &Open) -> usize {
        let columns = open.board().map(|board| board.columns.iter());
        let found = columns.and_then(|mut columns| {
            let own = self.column.as_ref()?;
            columns.position(|column| column.id == *own)
        });
        found.unwrap_or_default()
    }
}

pub fn heads(open: &Open, filter: &Filter) -> Vec<Head> {
    let Some((board, live)) = open.board().zip(open.live()) else {
        return vec![];
    };
    let columns = board.columns.iter().map(|column| {
        let (all, shown) = open.count(&column.id, filter);
        let is_full = live.is_full(column, None);
        let filtered = !filter.is_empty();
        let count = match column.wip_limit {
            _ if filtered => format!("{shown} of {all}"),
            Some(limit) => format!("{all}/{limit}"),
            None => all.to_string(),
        };
        let mut spoken = format!("{}, ", column.name);
        if filtered {
            spoken += &format!("{shown} of {}", many(all, "card", "cards"));
        } else {
            spoken += &many(all, "card", "cards");
        }
        if let Some(limit) = column.wip_limit {
            spoken += &format!(", at most {limit}");
        }
        if is_full {
            spoken += ", full";
        }
        Head {
            column: column.id.clone(),
            name: column.name.clone(),
            count,
            is_full,
            spoken,
        }
    });
    columns.collect()
}

/// What a row is called, for its number.
pub fn row_name(key: &Key) -> String {
    match key {
        Key::Card(card) => format!("wall {card}"),
        Key::New(number) => format!("wall new {number}"),
    }
}

/// Where a card goes that someone let go in front of the row `before`, or below all of them.
/// The rows that are only being made take no card, and neither does a place behind them.
/// `None` if it stays where it was.
pub fn dropped(rows: &[Row], card: &Id, before: usize) -> Option<Option<Id>> {
    let own = Key::Card(card.clone());
    if let Some(at) = rows.iter().position(|row| row.key == own)
        && (before == at || before == at + 1)
    {
        return None;
    }
    Some(rows.get(before).and_then(|row| match &row.key {
        Key::Card(id) => Some(id.clone()),
        Key::New(_) => None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: Key) -> Row {
        Row { key, revision: 0 }
    }
    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    #[test]
    fn a_card_lands_in_front_of_the_one_below_it() {
        let rows = [
            row(Key::Card(id("a"))),
            row(Key::Card(id("b"))),
            row(Key::New(1)),
        ];
        assert_eq!(dropped(&rows, &id("b"), 0), Some(Some(id("a"))));
        // On its own place, whichever edge the finger was at.
        assert_eq!(dropped(&rows, &id("a"), 0), None);
        assert_eq!(dropped(&rows, &id("a"), 1), None);
        // Below all cards, and also below what is only being made.
        assert_eq!(dropped(&rows, &id("a"), 2), Some(None));
        assert_eq!(dropped(&rows, &id("a"), 3), Some(None));
        // From another column.
        assert_eq!(dropped(&rows, &id("c"), 1), Some(Some(id("b"))));
    }
}
