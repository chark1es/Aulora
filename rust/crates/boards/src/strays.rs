//! What didn't get in: words that someone wrote on a board and that have no place there, or that
//! the server didn't take. They stay on this device until the person has moved them, sent them
//! again or thrown them away. This only finds them. They are where they always were: in the
//! outbox, or among the texts that nobody has saved.

use std::collections::BTreeSet;

use aulora_api::Id;
use aulora_client_chat::seen::{self, Seen};
use serde::{Deserialize, Serialize};

use crate::{
    BoardSpot, Boards, Fresh, Now, Out, Say, Spot,
    cabinet::Words,
    forms::Forms,
    mail::{Mail, What},
    words,
};

/// Names one of them until the app ends.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StrayKey {
    /// A new card or a comment that was sent, by its number.
    Mail(u64),
    /// A text on the board that nobody has saved.
    Board(BoardSpot),
    /// The same on a card.
    Card(Id, Spot),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stray {
    pub key: StrayKey,
    /// What it was going to be.
    pub what: String,
    pub text: String,
    /// Why it isn't there.
    pub why: String,
    /// It is a new card, so [`Boards::put_stray`] can put it into another column.
    pub is_card: bool,
    /// [`Boards::send_again`] takes this number.
    pub again: Option<u64>,
}

impl Boards {
    /// Everything of this open board that didn't get in. Show it on the board, for as long as
    /// there is something. A refused card whose column is there stands in that column.
    pub fn strays(&self, board: &Id) -> Vec<Stray> {
        let Some(open) = self.boards.get(board) else {
            return vec![];
        };
        let Some(live) = open.live() else {
            return vec![];
        };
        let mail = self.mail.iter().filter(|mail| mail.board() == board);
        let mail = mail.filter_map(|mail| self.stray_mail(mail));
        let own = open.forms.unsaved().filter(|(spot, _)| open.is_stray(spot));
        let own = own.map(|(spot, text)| Stray {
            key: StrayKey::Board(spot.clone()),
            what: words::of_board(spot, open.board()),
            text: text.to_owned(),
            why: match spot {
                BoardSpot::Label(_) => words::LABEL_GONE,
                _ => words::COLUMN_GONE,
            }
            .to_owned(),
            is_card: matches!(spot, BoardSpot::NewCard(_)),
            again: None,
        });
        let on_card = |card: &Id, title: Option<&str>, spot: &Spot, text: String| Stray {
            key: StrayKey::Card(card.clone(), spot.clone()),
            what: words::of_card(spot, title),
            text,
            why: match (title, spot) {
                (None, _) => words::CARD_GONE,
                (_, Spot::EditComment(_)) => words::COMMENT_GONE,
                _ => words::LINE_GONE,
            }
            .to_owned(),
            is_card: false,
            again: None,
        };
        let mut found: Vec<Stray> = mail.chain(own).collect();
        for (own, of, kept) in self.left_words() {
            // Whether something of a card that is there has its place, only its fields know.
            if let Words::Card(card) = of
                && own == board
                && live.card(card).is_none()
                && !self.has_fields(card)
            {
                let mut texts = Forms::<Spot>::kept_words(kept.to_owned());
                // Of two in one place, the second one follows once the first is gone.
                texts.dedup_by_key(|(spot, _)| spot.clone());
                found.extend(
                    texts
                        .into_iter()
                        .map(|(spot, text)| on_card(card, None, &spot, text)),
                );
            }
        }
        let sheets = self.cards.values();
        let sheets = sheets.filter(|sheet| sheet.board() == Some(board));
        for sheet in sheets.filter(|sheet| self.has_fields(sheet.id())) {
            let title = live.card(sheet.id()).map(|card| card.title.as_str());
            let texts = sheet.forms.unsaved();
            let texts = texts.filter(|(spot, _)| title.is_none() || sheet.is_stray(spot));
            found.extend(
                texts.map(|(spot, text)| on_card(sheet.id(), title, spot, text.to_owned())),
            );
        }
        found.retain(|stray| !stray.text.trim().is_empty());
        found
    }

    fn stray_mail(&self, mail: &Mail) -> Option<Stray> {
        if self.is_replaced(mail) {
            return None;
        }
        let why = mail.problem()?.to_owned();
        let open = self.boards.get(mail.board())?;
        let board = open.board()?;
        let (is_card, again) = match mail.what() {
            What::Card(card) => {
                if board.columns.iter().any(|own| own.id == card.column) {
                    return None;
                }
                (true, None)
            }
            What::Comment(comment) => {
                let there = open.card(&comment.card).is_some();
                (false, there.then(|| mail.number()))
            }
        };
        let words = self.described(mail);
        Some(Stray {
            key: StrayKey::Mail(mail.number()),
            what: words.what,
            text: words.text,
            why,
            is_card,
            again,
        })
    }

    /// Throws one of them away. Nothing brings it back. `seen` stands for its text when somebody
    /// chose that: they can have written on since, or another text of the same place has followed.
    pub fn drop_stray(&mut self, board: &Id, key: &StrayKey, seen: Seen, now: Now) -> Out {
        // What was sent stays as it is.
        if !matches!(key, StrayKey::Mail(_)) {
            let there = self.strays(board).into_iter().find(|own| own.key == *key);
            if !there.is_some_and(|there| seen.is(&there.text)) {
                self.out.tell(seen::CHANGED);
                return self.finish(now);
            }
        }
        match key {
            StrayKey::Mail(number) => self.give_up(*number, now),
            StrayKey::Board(spot) => self.discard_board(board, spot, now),
            StrayKey::Card(card, spot) => {
                if self.has_fields(card) {
                    return self.discard(card, spot, now);
                }
                let of = Words::Card(card.clone());
                let mut forms = Forms::<Spot>::default();
                forms.found(self.left_of(board, &of).to_owned());
                forms.remove(spot, now.ticks);
                self.keep_words(board.clone(), of, forms.text());
                self.out.say(Say::Board(board.clone()));
                self.finish(now)
            }
        }
    }

    /// Makes the card in this column after all. If that can't be, [`Say::Tell`] has the reason,
    /// and it stays where it is.
    pub fn put_stray(&mut self, board: &Id, key: &StrayKey, column: &str, now: Now) -> Out {
        let found = self.strays(board).into_iter();
        let mut found = found.filter(|stray| stray.is_card && stray.key == *key);
        if let Some(stray) = found.next() {
            let done = self.may_add(board, column, now).and_then(|()| {
                let old = match key {
                    // It goes only once the outbox has the new one.
                    StrayKey::Mail(number) => Some(*number),
                    _ => None,
                };
                self.post_card(board, column, stray.text.trim(), old)
            });
            match (done, key) {
                (Err(why), _) => self.out.tell(why),
                (Ok(()), StrayKey::Board(spot)) => {
                    if let Some(open) = self.boards.get_mut(board) {
                        open.forms.remove(spot, now.ticks);
                    }
                }
                _ => {}
            }
            self.out.say(Say::Board(board.clone()));
        }
        self.finish(now)
    }

    /// Says it once if something has lost its place just now.
    pub(crate) fn look_for_strays(&mut self) {
        let boards: Vec<Id> = self.boards.keys().cloned().collect();
        for board in boards {
            // Whatever can be sent again says its reason by itself.
            let now = self.strays(&board).into_iter();
            let now = now.filter(|stray| stray.again.is_none());
            let now: BTreeSet<StrayKey> = now.map(|stray| stray.key).collect();
            let Some(open) = self.boards.get_mut(&board) else {
                continue;
            };
            if open.strays == now {
                continue;
            }
            let is_new = now.iter().any(|key| !open.strays.contains(key));
            open.strays = now;
            if is_new && open.fresh == Fresh::Now {
                self.out.tell(words::STRAYED);
            }
            self.out.say(Say::Board(board));
        }
    }
}
