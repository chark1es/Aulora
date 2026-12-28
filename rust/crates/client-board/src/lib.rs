//! What every client decides in the same way about boards and cards, without
//! network, storage, views or a clock. See the README for how it fits together.
pub mod edit;
pub mod filter;
pub mod live;
pub mod rights;

pub use edit::{Field, again};
pub use filter::Filter;
pub use live::{Live, Slot, Step};
pub use rights::{Refusal, Rights};

use aulora_api::board::{BoardChange, BoardSummary, Column, Timer};

/// Takes an event of the stream `boards` into the list from its snapshot.
pub fn received(boards: &mut Vec<BoardSummary>, change: BoardChange) {
    let at = boards.iter().position(|board| board.id == change.id);
    match (at, change.board) {
        (Some(at), Some(board)) => boards[at] = board,
        (Some(at), None) => {
            boards.remove(at);
        }
        (None, Some(board)) => boards.push(board),
        (None, None) => {}
    }
}

/// The columns with one of them in front of another, or at the end. `None` if
/// that changes nothing.
pub fn reordered(columns: &[Column], moved: &str, before: Option<&str>) -> Option<Vec<Column>> {
    let mut next = columns.to_vec();
    let own = next.remove(next.iter().position(|column| column.id == moved)?);
    let at = match before {
        Some(before) => next.iter().position(|column| column.id == before)?,
        None => next.len(),
    };
    next.insert(at, own);
    (next != columns).then_some(next)
}

/// All the time on a card until `now`, which is the server's.
pub fn tracked_ms(timer: &Timer, now: i64) -> i64 {
    let running = timer.running.as_ref();
    timer.tracked_ms + running.map_or(0, |running| (now - running.since).max(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{Id, board::Running};

    fn columns(ids: &[&str]) -> Vec<Column> {
        let column = |id: &&str| Column {
            id: (*id).into(),
            name: id.to_uppercase(),
            wip_limit: None,
        };
        ids.iter().map(column).collect()
    }

    #[test]
    fn a_column_moves_in_front_of_another_or_to_the_end() {
        let own = columns(&["a", "b", "c"]);
        assert_eq!(
            reordered(&own, "c", Some("a")),
            Some(columns(&["c", "a", "b"]))
        );
        assert_eq!(reordered(&own, "a", None), Some(columns(&["b", "c", "a"])));
        for (moved, before) in [
            ("a", Some("b")),
            ("c", None),
            ("a", Some("a")),
            ("x", None),
            ("a", Some("x")),
        ] {
            assert_eq!(reordered(&own, moved, before), None, "{moved} {before:?}");
        }
    }

    #[test]
    fn a_board_appears_changes_and_goes() {
        let id = Id::new("b1").unwrap();
        let summary = |name: &str| BoardSummary {
            id: id.clone(),
            name: name.into(),
            private: false,
            archived: false,
            updated_at: 1,
        };
        let change = |board| BoardChange {
            id: id.clone(),
            board,
        };
        let mut boards = vec![];
        received(&mut boards, change(None));
        assert!(boards.is_empty());
        received(&mut boards, change(Some(summary("Trail"))));
        received(&mut boards, change(Some(summary("Trails"))));
        assert_eq!(boards, [summary("Trails")]);
        received(&mut boards, change(None));
        assert!(boards.is_empty());
    }

    #[test]
    fn a_running_timer_counts_on() {
        let mut timer = Timer {
            tracked_ms: 1000,
            running: None,
        };
        assert_eq!(tracked_ms(&timer, 9000), 1000);
        timer.running = Some(Running {
            user: Id::new("u1").unwrap(),
            since: 5000,
        });
        assert_eq!(tracked_ms(&timer, 9000), 5000);
        // The clocks differ a little.
        assert_eq!(tracked_ms(&timer, 4000), 1000);
    }
}
