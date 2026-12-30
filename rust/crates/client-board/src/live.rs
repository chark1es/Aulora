//! One open board: what the server said, and the moves that it hasn't answered.
//!
//! A card moves at once for the person who moves it. The move is only laid over
//! the server's order, so a refusal takes it back, and what others do meanwhile
//! shows through.
use aulora_api::{
    Id,
    board::{
        Board, BoardSnapshot, CardChange, CardSummary, Column, ColumnOrder, DeleteBoard, MoveCard,
        UpdateBoard,
    },
};
use std::collections::BTreeMap;

/// In front of a card of that column, or at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub column: String,
    pub before: Option<Id>,
}

/// A move with keys or from a menu. It does what dragging does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    Top,
    Bottom,
    /// To the end of the column before or after this one.
    Left,
    Right,
}

#[derive(Clone, Debug)]
struct Move {
    card: Id,
    to: Slot,
    /// The server has carried it out, after this event of the board. Every order of its column
    /// with a later number has it.
    done: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Live {
    board: Board,
    cards: BTreeMap<Id, CardSummary>,
    /// From top to bottom, as the server has it.
    order: BTreeMap<String, Vec<Id>>,
    /// Those that aren't in that order yet, as they were made. Each goes over what the ones
    /// before it left, as on the server. A card can be in it more than once.
    moves: Vec<Move>,
    /// The event that the last snapshot has everything up to.
    head: i64,
    /// The event with the last order of a column, if one came since.
    heads: BTreeMap<String, i64>,
}

impl Live {
    /// The snapshot has everything up to the event `head`.
    pub fn new(snapshot: BoardSnapshot, head: i64) -> Self {
        let mut live = Self {
            board: snapshot.board,
            cards: BTreeMap::new(),
            order: BTreeMap::new(),
            moves: vec![],
            head,
            heads: BTreeMap::new(),
        };
        live.fill(snapshot.cards);
        live
    }

    fn fill(&mut self, cards: Vec<CardSummary>) {
        self.cards.clear();
        self.order.clear();
        for card in cards {
            if !card.archived {
                let column = self.order.entry(card.column.clone()).or_default();
                column.push(card.id.clone());
            }
            self.cards.insert(card.id.clone(), card);
        }
    }

    /// After a reconnect. Moves without an answer stay.
    pub fn replace(&mut self, snapshot: BoardSnapshot, head: i64) {
        self.board = snapshot.board;
        self.fill(snapshot.cards);
        self.head = head;
        self.heads.clear();
        self.forget_heard();
        self.forget_gone();
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    pub fn card(&self, id: &Id) -> Option<&CardSummary> {
        self.cards.get(id)
    }

    /// Deletes the board with no more on it than is here now. Take it when the question about that
    /// appears, and not when it is answered.
    pub fn deletion(&self) -> DeleteBoard {
        DeleteBoard::seen(&self.board, self.cards.values())
    }

    pub fn board_changed(&mut self, board: Board) {
        // An event can come after the answer to a later change.
        if board.revision >= self.board.revision {
            self.board = board;
        }
    }

    /// The server carried out this change of the settings and made this
    /// revision. Its event can come later, and the next change goes over this.
    pub fn board_saved(&mut self, change: &UpdateBoard, revision: i64) {
        if self.board.revision != change.revision {
            return;
        }
        let change = change.clone();
        let board = &mut self.board;
        board.name = change.name.unwrap_or(std::mem::take(&mut board.name));
        board.description = change
            .description
            .unwrap_or(std::mem::take(&mut board.description));
        board.columns = change.columns.unwrap_or(std::mem::take(&mut board.columns));
        board.labels = change.labels.unwrap_or(std::mem::take(&mut board.labels));
        board.revision = revision;
    }

    pub fn card_changed(&mut self, change: CardChange) {
        match change.card {
            Some(card) => {
                self.cards.insert(change.id, card);
            }
            None => {
                self.cards.remove(&change.id);
            }
        }
        self.forget_gone();
    }

    /// The order of a column as of the event `seq`, or later: the server leaves out an order if
    /// another one of the same column follows at once.
    pub fn column_changed(&mut self, order: ColumnOrder, seq: i64) {
        // An order can be here before the answers to the moves that made it. It shows the last of
        // them, and what came before that is in it too.
        if let Some(last) = self.moves.iter().position(|own| self.has(&order, own)) {
            let card = self.moves[last].card.clone();
            let mut at = 0;
            self.moves.retain(|own| {
                at += 1;
                at > last + 1 || (own.to.column != order.column && own.card != card)
            });
        }
        self.heads.insert(order.column.clone(), seq);
        self.order.insert(order.column, order.cards);
        self.forget_heard();
    }

    /// Whether the order of this column has everything up to the event after `head`.
    fn has_heard(&self, column: &str, head: i64) -> bool {
        self.heads.get(column).copied().unwrap_or(self.head) > head
    }

    /// What the server has carried out and told of is in its order.
    fn forget_heard(&mut self) {
        let mut moves = std::mem::take(&mut self.moves);
        moves.retain(|own| {
            own.done
                .is_none_or(|head| !self.has_heard(&own.to.column, head))
        });
        self.moves = moves;
    }

    /// Whether this order is the one that the move made.
    fn has(&self, order: &ColumnOrder, own: &Move) -> bool {
        let card = self.cards.get(&own.card);
        let at = order.cards.iter().position(|card| *card == own.card);
        let next = at.map(|at| order.cards.get(at + 1));
        // The end of one column looks like the end of another.
        own.to.column == order.column
            && card.is_some_and(|card| card.column == order.column)
            && next == Some(own.to.before.as_ref())
    }

    /// A card that is deleted or archived doesn't move any more.
    fn forget_gone(&mut self) {
        let cards = &self.cards;
        self.moves
            .retain(|own| cards.get(&own.card).is_some_and(|card| !card.archived));
    }

    /// Where a card is on screen.
    fn place<'a>(&'a self, card: &'a CardSummary) -> &'a str {
        // The last one counts.
        let own = self.moves.iter().rfind(|own| own.card == card.id);
        own.map_or(&card.column, |own| &own.to.column)
    }

    /// The cards of a column from top to bottom, as they are on screen.
    pub fn column(&self, column: &str) -> Vec<&CardSummary> {
        let known = self.order.get(column).map_or(&[][..], Vec::as_slice);
        let here = |card: &&CardSummary| !card.archived && card.column == column;
        let mut found: Vec<&CardSummary> = known
            .iter()
            .filter_map(|id| self.cards.get(id))
            .filter(here)
            .collect();
        // One whose place hasn't arrived yet.
        let late = self.cards.values().filter(here);
        found.extend(late.filter(|card| !known.contains(&card.id)));
        for own in &self.moves {
            found.retain(|card| card.id != own.card);
            let card = self.cards.get(&own.card);
            let Some(card) = card.filter(|_| own.to.column == column) else {
                continue;
            };
            let before = own.to.before.as_ref();
            let at = before.and_then(|before| found.iter().position(|card| card.id == *before));
            found.insert(at.unwrap_or(found.len()), card);
        }
        found
    }

    /// The archived ones, last changed first.
    pub fn archived(&self) -> Vec<&CardSummary> {
        let mut found: Vec<_> = self.cards.values().filter(|card| card.archived).collect();
        found.sort_by_key(|card| std::cmp::Reverse(card.updated_at));
        found
    }

    /// Whether a column takes no other card. One that is in it already can
    /// always move there.
    pub fn is_full(&self, column: &Column, card: Option<&Id>) -> bool {
        let Some(limit) = column.wip_limit else {
            return false;
        };
        let held = self.column(&column.id);
        let inside = card.is_some_and(|id| held.iter().any(|card| card.id == *id));
        !inside && held.len() >= limit as usize
    }

    /// Where a step leads. `None` at an edge, and into a full column.
    pub fn step(&self, card: &Id, step: Step) -> Option<Slot> {
        let column = self.place(self.cards.get(card).filter(|card| !card.archived)?);
        let held = self.column(column);
        let at = held.iter().position(|held| held.id == *card)?;
        let within = |before: Option<&&CardSummary>| Slot {
            column: column.to_owned(),
            before: before.map(|card| card.id.clone()),
        };
        let last = at + 1 == held.len();
        match step {
            Step::Up | Step::Top if at == 0 => None,
            Step::Down | Step::Bottom if last => None,
            Step::Up => Some(within(held.get(at - 1))),
            Step::Top => Some(within(held.first())),
            Step::Down => Some(within(held.get(at + 2))),
            Step::Bottom => Some(within(None)),
            Step::Left | Step::Right => {
                let columns = &self.board.columns;
                let from = columns.iter().position(|own| own.id == column)?;
                let to = match step {
                    Step::Left => from.checked_sub(1)?,
                    _ => from + 1,
                };
                let to = columns.get(to).filter(|to| !self.is_full(to, None))?;
                Some(Slot {
                    column: to.id.clone(),
                    before: None,
                })
            }
        }
    }

    /// Moves a card on screen. Send the command, then call [`Live::answered`].
    /// `None` if it is there already or can't go there, so nothing is to send.
    pub fn go(&mut self, card: &Id, to: Slot) -> Option<MoveCard> {
        let from = self.place(self.cards.get(card).filter(|card| !card.archived)?);
        let column = self.board.columns.iter().find(|own| own.id == to.column)?;
        if to.before.as_ref() == Some(card) || self.is_full(column, Some(card)) {
            return None;
        }
        let held = self.column(&to.column);
        if let Some(before) = &to.before {
            held.iter().find(|held| held.id == *before)?;
        }
        if from == to.column {
            let at = held.iter().position(|held| held.id == *card)?;
            if held.get(at + 1).map(|next| &next.id) == to.before.as_ref() {
                return None;
            }
        }
        self.moves.push(Move {
            card: card.clone(),
            to: to.clone(),
            done: None,
        });
        Some(MoveCard {
            card: card.clone(),
            column: to.column,
            before: to.before,
        })
    }

    /// The server's answer to this move: the number that [`MoveCard`] gives. Without one it was
    /// refused, and goes back.
    pub fn answered(&mut self, sent: &MoveCard, done: Option<i64>) {
        let at = self.moves.iter().position(|own| {
            let to = (&own.to.column, &own.to.before);
            own.done.is_none() && own.card == sent.card && to == (&sent.column, &sent.before)
        });
        // Nothing if the order that came with it was here first.
        let Some(at) = at else { return };
        self.moves[at].done = done;
        if done.is_none() {
            self.moves.remove(at);
        }
        self.forget_heard();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aulora_api::board::{Priority, Timer};

    pub fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    pub fn summary(name: &str, column: &str) -> CardSummary {
        CardSummary {
            id: id(name),
            column: column.into(),
            title: format!("Card {name}"),
            priority: Priority::None,
            labels: vec![],
            assignees: vec![],
            start_at: None,
            due_at: None,
            estimate_minutes: None,
            has_notes: false,
            checklist_done: 0,
            checklist_total: 0,
            links: 0,
            files: 0,
            timer: Timer {
                tracked_ms: 0,
                running: None,
            },
            archived: false,
            creator: id("mira"),
            created_at: 1,
            updated_at: 1,
            revision: 1,
            changes: 0,
            damaged: false,
        }
    }

    pub fn board() -> Board {
        let column = |id: &str, wip_limit| Column {
            id: id.into(),
            name: id.into(),
            wip_limit,
        };
        Board {
            id: id("b"),
            name: "Trail".into(),
            description: String::new(),
            columns: vec![
                column("todo", None),
                column("doing", Some(2)),
                column("done", None),
            ],
            labels: vec![],
            private: false,
            members: vec![],
            creator: id("mira"),
            archived: false,
            created_at: 1,
            updated_at: 1,
            revision: 1,
            damaged: false,
        }
    }

    fn snapshot(cards: &[(&str, &str)]) -> BoardSnapshot {
        BoardSnapshot {
            board: board(),
            cards: cards.iter().map(|(name, at)| summary(name, at)).collect(),
        }
    }

    fn live() -> Live {
        Live::new(
            snapshot(&[("a", "todo"), ("b", "todo"), ("c", "todo"), ("d", "doing")]),
            1,
        )
    }

    fn on(live: &Live, column: &str) -> String {
        let names: Vec<&str> = live.column(column).iter().map(|c| c.id.as_str()).collect();
        names.concat()
    }

    fn slot(column: &str, before: Option<&str>) -> Slot {
        Slot {
            column: column.into(),
            before: before.map(id),
        }
    }

    fn order(column: &str, cards: &[&str]) -> ColumnOrder {
        ColumnOrder {
            column: column.into(),
            cards: cards.iter().map(|card| id(card)).collect(),
        }
    }

    /// What the server tells everyone about a move, one event after the other, from 2 on.
    fn told(live: &mut Live, card: &str, to: (&str, &[&str]), from: (&str, &[&str])) {
        live.card_changed(CardChange {
            id: id(card),
            card: Some(summary(card, to.0)),
        });
        live.column_changed(order(to.0, to.1), 3);
        live.column_changed(order(from.0, from.1), 4);
    }

    #[test]
    fn a_move_shows_at_once_and_never_jumps_back_when_it_works() {
        for answer_first in [true, false] {
            let mut live = live();
            let sent = live.go(&id("a"), slot("doing", Some("d"))).unwrap();
            assert_eq!(
                (sent.column.as_str(), sent.before.as_ref()),
                ("doing", Some(&id("d")))
            );
            let there = |live: &Live| {
                assert_eq!(
                    (on(live, "todo"), on(live, "doing")),
                    ("bc".into(), "ad".into())
                );
            };
            there(&live);
            if answer_first {
                live.answered(&sent, Some(1));
                there(&live);
            }
            told(
                &mut live,
                "a",
                ("doing", &["a", "d"]),
                ("todo", &["b", "c"]),
            );
            there(&live);
            if !answer_first {
                live.answered(&sent, Some(1));
                there(&live);
            }
            // From here on only the server's order counts.
            live.column_changed(order("doing", &["d", "a"]), 5);
            assert_eq!(on(&live, "doing"), "da");
        }
    }

    /// The card is last in its old column and goes to the end of another one. Then somebody sorts the
    /// old one, and that isn't the answer.
    #[test]
    fn the_end_of_another_column_is_no_place_of_a_move() {
        let mut live = live();
        live.go(&id("c"), slot("done", None)).unwrap();
        live.column_changed(order("todo", &["b", "a", "c"]), 2);
        assert_eq!(
            (on(&live, "todo"), on(&live, "done")),
            ("ba".into(), "c".into())
        );
    }

    #[test]
    fn a_refused_move_goes_back() {
        let mut live = live();
        let sent = live.go(&id("c"), slot("todo", Some("a"))).unwrap();
        assert_eq!(on(&live, "todo"), "cab");
        live.answered(&sent, None);
        assert_eq!(on(&live, "todo"), "abc");
    }

    #[test]
    fn what_others_do_shows_through_a_move() {
        let mut live = live();
        let sent = live.go(&id("a"), slot("todo", Some("c"))).unwrap();
        assert_eq!(on(&live, "todo"), "bac");
        // Someone takes the card away that it goes in front of.
        told(&mut live, "c", ("done", &["c"]), ("todo", &["a", "b"]));
        assert_eq!(
            (on(&live, "todo"), on(&live, "done")),
            ("ba".into(), "c".into())
        );
        live.answered(&sent, None);
        assert_eq!(on(&live, "todo"), "ab");
        // Or moves the same card, and then deletes it.
        live.go(&id("a"), slot("done", None)).unwrap();
        live.card_changed(CardChange {
            id: id("a"),
            card: None,
        });
        assert_eq!(
            (on(&live, "todo"), on(&live, "done")),
            ("b".into(), "c".into())
        );
    }

    #[test]
    fn the_last_of_several_moves_counts() {
        let mut live = live();
        let first = live.go(&id("a"), slot("doing", None)).unwrap();
        let second = live.go(&id("a"), slot("done", None)).unwrap();
        live.answered(&first, Some(1));
        told(
            &mut live,
            "a",
            ("doing", &["d", "a"]),
            ("todo", &["b", "c"]),
        );
        assert_eq!(
            (on(&live, "doing"), on(&live, "done")),
            ("d".into(), "a".into())
        );
        live.answered(&second, None);
        assert_eq!(
            (on(&live, "doing"), on(&live, "done")),
            ("da".into(), String::new())
        );
    }

    #[test]
    fn moves_that_wait_go_one_over_the_other() {
        // For each: whether the answer is there before the order.
        for answers in [[true, true], [true, false], [false, true], [false, false]] {
            let mut live = Live::new(
                snapshot(&[("a", "todo"), ("b", "todo"), ("c", "todo"), ("e", "todo")]),
                1,
            );
            let first = live.go(&id("a"), slot("todo", Some("c"))).unwrap();
            assert_eq!(on(&live, "todo"), "bace");
            let second = live.go(&id("c"), slot("todo", Some("b"))).unwrap();
            assert_eq!(on(&live, "todo"), "cbae");
            for (sent, order_after, answer_first, seq) in [
                (first, ["b", "a", "c", "e"], answers[0], 2),
                (second, ["c", "b", "a", "e"], answers[1], 3),
            ] {
                if answer_first {
                    live.answered(&sent, Some(seq - 1));
                    assert_eq!(on(&live, "todo"), "cbae", "{answers:?}");
                }
                live.column_changed(order("todo", &order_after), seq);
                assert_eq!(on(&live, "todo"), "cbae", "{answers:?}");
                if !answer_first {
                    live.answered(&sent, Some(seq - 1));
                    assert_eq!(on(&live, "todo"), "cbae", "{answers:?}");
                }
            }
            // Nothing is left over the server's order.
            live.column_changed(order("todo", &["a", "b", "c", "e"]), 4);
            assert_eq!(on(&live, "todo"), "abce", "{answers:?}");
        }
    }

    #[test]
    fn both_answers_can_come_before_or_after_both_orders() {
        for answers_first in [true, false] {
            let mut live = live();
            let first = live.go(&id("a"), slot("todo", None)).unwrap();
            let second = live.go(&id("b"), slot("todo", Some("a"))).unwrap();
            let third = live.go(&id("a"), slot("todo", Some("c"))).unwrap();
            let there = |live: &Live| assert_eq!(on(live, "todo"), "acb", "{answers_first}");
            there(&live);
            let answers = |live: &mut Live| {
                for (sent, head) in [(&first, 1), (&second, 2), (&third, 3)] {
                    live.answered(sent, Some(head));
                    there(live);
                }
            };
            if answers_first {
                answers(&mut live);
            }
            for (now, seq) in [
                (["b", "c", "a"], 2),
                (["c", "b", "a"], 3),
                (["a", "c", "b"], 4),
            ] {
                live.column_changed(order("todo", &now), seq);
                there(&live);
            }
            if !answers_first {
                answers(&mut live);
            }
            // The first of them is refused, and the others go over the rest.
            let first = live.go(&id("b"), slot("done", None)).unwrap();
            live.go(&id("c"), slot("todo", Some("a"))).unwrap();
            live.answered(&first, None);
            assert_eq!(on(&live, "todo"), "cab");
        }
    }

    /// The server tells only the last order if several follow each other at once.
    #[test]
    fn one_order_can_be_that_of_several_moves() {
        // The last one alone, or with a card that somebody else has put there too.
        for now in [&["a", "c", "b"][..], &["a", "x", "c", "b"]] {
            for answers_first in [true, false] {
                let mut live = live();
                live.card_changed(CardChange {
                    id: id("x"),
                    card: Some(summary("x", "done")),
                });
                let moves = [("a", None), ("b", Some("a")), ("a", Some("c"))];
                let sent =
                    moves.map(|(card, before)| live.go(&id(card), slot("todo", before)).unwrap());
                let answers = |live: &mut Live| {
                    for (sent, head) in sent.iter().zip([1, 3, 5]) {
                        live.answered(sent, Some(head));
                    }
                };
                if answers_first {
                    answers(&mut live);
                }
                if now.len() > 3 {
                    live.card_changed(CardChange {
                        id: id("x"),
                        card: Some(summary("x", "todo")),
                    });
                }
                live.column_changed(order("todo", now), 8);
                if !answers_first {
                    answers(&mut live);
                }
                assert_eq!(on(&live, "todo"), now.concat(), "{answers_first}");
                // And one more goes over that, until its own order is here.
                let last = live.go(&id("b"), slot("todo", Some("a"))).unwrap();
                live.answered(&last, Some(8));
                assert!(on(&live, "todo").starts_with("ba"));
                live.column_changed(order("todo", &["b", "a", "c"]), 10);
                assert!(on(&live, "todo").starts_with("bac"));
            }
        }
    }

    #[test]
    fn nothing_is_sent_for_a_place_that_changes_nothing() {
        let mut live = live();
        for (card, to) in [
            ("a", slot("todo", Some("b"))),
            ("a", slot("todo", Some("a"))),
            ("c", slot("todo", None)),
            ("a", slot("gone", None)),
            ("a", slot("done", Some("d"))),
            ("x", slot("done", None)),
        ] {
            assert_eq!(
                live.go(&id(card), to.clone()).map(|sent| sent.column),
                None,
                "{to:?}"
            );
        }
    }

    #[test]
    fn a_full_column_takes_no_other_card() {
        let mut live = live();
        live.go(&id("a"), slot("doing", None)).unwrap();
        let doing = live.board().columns[1].clone();
        assert!(live.is_full(&doing, None) && live.is_full(&doing, Some(&id("b"))));
        assert!(live.go(&id("b"), slot("doing", None)).is_none());
        assert_eq!(live.step(&id("b"), Step::Right), None);
        // Inside it, everything can still move.
        assert!(!live.is_full(&doing, Some(&id("d"))));
        assert!(live.go(&id("d"), slot("doing", None)).is_some());
    }

    #[test]
    fn steps_do_what_dragging_does() {
        let live = live();
        let step = |card: &str, step| live.step(&id(card), step);
        assert_eq!(step("a", Step::Up), None);
        assert_eq!(step("a", Step::Down), Some(slot("todo", Some("c"))));
        assert_eq!(step("b", Step::Down), Some(slot("todo", None)));
        assert_eq!(step("c", Step::Down), None);
        assert_eq!(step("c", Step::Up), Some(slot("todo", Some("b"))));
        assert_eq!(step("c", Step::Top), Some(slot("todo", Some("a"))));
        assert_eq!(step("a", Step::Bottom), Some(slot("todo", None)));
        assert_eq!(step("a", Step::Right), Some(slot("doing", None)));
        assert_eq!(step("a", Step::Left), None);
        assert_eq!(step("x", Step::Up), None);
        // Each of them moves something.
        for (card, direction) in [("b", Step::Down), ("c", Step::Up), ("a", Step::Bottom)] {
            let mut live = live.clone();
            let to = live.step(&id(card), direction).unwrap();
            assert!(live.go(&id(card), to).is_some(), "{card} {direction:?}");
            assert_ne!(on(&live, "todo"), "abc");
        }
    }

    #[test]
    fn an_archived_card_leaves_its_column() {
        let mut live = live();
        let mut card = summary("b", "todo");
        card.archived = true;
        live.go(&id("b"), slot("done", None)).unwrap();
        live.card_changed(CardChange {
            id: id("b"),
            card: Some(card),
        });
        assert_eq!(
            (on(&live, "todo"), on(&live, "done")),
            ("ac".into(), String::new())
        );
        assert_eq!(live.archived()[0].id, id("b"));
        assert!(live.go(&id("b"), slot("done", None)).is_none());
    }

    #[test]
    fn a_new_snapshot_keeps_what_has_no_answer() {
        let mut live = live();
        let done = live.go(&id("a"), slot("done", None)).unwrap();
        live.answered(&done, Some(1));
        live.go(&id("b"), slot("done", None)).unwrap();
        live.replace(
            snapshot(&[("b", "todo"), ("c", "todo"), ("d", "doing"), ("a", "done")]),
            5,
        );
        assert_eq!(
            (on(&live, "todo"), on(&live, "done")),
            ("c".into(), "ab".into())
        );
    }

    #[test]
    fn two_changes_of_the_settings_follow_each_other() {
        let mut live = Live::new(
            BoardSnapshot {
                board: board(),
                cards: vec![],
            },
            1,
        );
        let before = live.board().clone();
        let mut change = UpdateBoard {
            board: before.id.clone(),
            revision: before.revision,
            name: Some("Winter trails".into()),
            description: None,
            columns: None,
            labels: None,
        };
        live.board_saved(&change, before.revision + 1);
        assert_eq!(live.board().name, "Winter trails");
        assert_eq!(live.board().columns, before.columns);
        assert_eq!(live.board().revision, before.revision + 1);
        // The answer to an older one, and an older event.
        change.name = Some("Late".into());
        live.board_saved(&change, before.revision + 1);
        live.board_changed(before);
        assert_eq!(live.board().name, "Winter trails");
    }
}
