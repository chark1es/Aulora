//! What didn't get in: words of this person that have no place on a board any more, or that the
//! server refused. The board says how many there are, and its menu leads to them.

use aulora_api::{Id, board::Board};
use aulora_boards::{Open, Stray, StrayKey};
use aulora_client_chat::seen;

use super::{Act, Ask, List, Pane, Seen, listed, words::many};
use crate::view::View;

/// The first line, for a row.
fn short(text: &str) -> &str {
    text.trim().lines().next().unwrap_or_default()
}

impl Seen<'_> {
    /// Above the columns of a board. Nothing if there is nothing.
    pub(super) fn strayed(&self, board: &Id) -> Option<String> {
        match self.boards.strays(board).len() {
            0 => None,
            1 => Some("Something that you wrote didn’t get in. It is under More.".into()),
            all => Some(format!(
                "{all} things that you wrote didn’t get in. They are under More."
            )),
        }
    }

    /// The way there, in the menu of a board.
    pub(super) fn to_strays(&self, list: &mut List<'_>, board: &Id) {
        let all = self.boards.strays(board).len();
        if all > 0 {
            let act = Act::Open(Pane::Strays(board.clone()));
            let detail = many(all, "text", "texts");
            list.tap("strays", "What didn’t get in", detail, act, "Open");
        }
    }

    pub(super) fn strays(&self, mut list: List<'_>, board: &Id) -> View {
        for (at, stray) in self.boards.strays(board).into_iter().enumerate() {
            let detail = format!("{}. {}", stray.what, stray.why);
            let act = Act::Open(Pane::Stray(board.clone(), stray.key));
            list.tap(
                &format!("stray {at}"),
                short(&stray.text),
                detail,
                act,
                "Choose",
            );
        }
        let none = list.all.rows.is_empty();
        let none = none.then(|| "Everything that you wrote is where it belongs.".into());
        listed("What didn’t get in", none, list.rows())
    }

    /// Those of one card, on the card itself.
    pub(super) fn strays_of(&self, list: &mut List<'_>, board: &Id, card: &Id) {
        let all = self.boards.strays(board).into_iter();
        let all = all.filter(|stray| matches!(&stray.key, StrayKey::Card(own, _) if own == card));
        let all: Vec<Stray> = all.collect();
        if all.is_empty() {
            return;
        }
        list.heading("What didn’t get in");
        for (at, stray) in all.into_iter().enumerate() {
            let act = Act::Open(Pane::Stray(board.clone(), stray.key));
            list.tap(
                &format!("stray {at}"),
                short(&stray.text),
                stray.why,
                act,
                "Choose",
            );
        }
    }

    /// What someone can do with a new card that stands in its column, because the server didn't take
    /// it.
    pub(super) fn unmade(&self, mut list: List<'_>, open: &Open, number: u64) -> View {
        let title = "New card";
        let new = open.new_card(number);
        let Some((new, why)) = new.and_then(|new| Some((new, new.problem.as_ref()?))) else {
            let gone = Some("This isn’t here any more.".into());
            return listed(title, gone, list.rows());
        };
        list.row("text", "What you wrote", new.title.as_str());
        list.tap("again", "Try again", "", Act::Retry(number), "Try again");
        list.tap("copy", "Copy", "", Act::Copy(new.title.clone()), "Copy");
        if let Some(board) = open.board() {
            let ask = Ask::Drop(
                board.id.clone(),
                StrayKey::Mail(number),
                seen::Seen::of(&new.title),
            );
            let act = Act::Open(Pane::Ask(ask));
            list.tap("drop", "Discard", "", act, "Discard").is_danger = true;
        }
        listed(title, Some(format!("Not saved: {why}")), list.rows())
    }

    /// What someone can do with one of them.
    pub(super) fn stray(&self, mut list: List<'_>, board: &Board, key: &StrayKey) -> View {
        let id = &board.id;
        let mut all = self.boards.strays(id).into_iter();
        let Some(stray) = all.find(|stray| stray.key == *key) else {
            let gone = Some("This isn’t here any more.".into());
            return listed("What didn’t get in", gone, list.rows());
        };
        list.row("text", stray.what, stray.text.as_str());
        if let Some(number) = stray.again {
            list.tap("again", "Try again", "", Act::Retry(number), "Try again");
        }
        if stray.is_card && self.may(id, |rights| rights.arrange()) {
            for column in &board.columns {
                let act = Act::PutStray(id.clone(), key.clone(), column.id.clone());
                let words = format!("Put into {}", column.name);
                list.tap(&format!("put {}", column.id), words, "", act, "Put");
            }
        }
        let saw = seen::Seen::of(&stray.text);
        list.tap("copy", "Copy", "", Act::Copy(stray.text), "Copy");
        let act = Act::Open(Pane::Ask(Ask::Drop(id.clone(), key.clone(), saw)));
        list.tap("drop", "Throw it away", "", act, "Throw it away")
            .is_danger = true;
        listed("What didn’t get in", Some(stray.why), list.rows())
    }
}
