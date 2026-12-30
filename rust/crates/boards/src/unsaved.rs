//! What someone wrote on boards and the server doesn't have. An app asks for it before all of
//! an account leaves a device.

use std::{
    collections::BTreeSet,
    fmt::Debug,
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_api::Id;

use crate::{
    BoardSpot, Boards, Spot,
    cabinet::Words,
    forms::{Forms, Place},
    mail::Mail,
};

/// Where it is, and what it says.
type Text = (Id, String, String);

fn texts<S>(of: &Id, forms: &Forms<S>) -> Vec<Text>
where
    S: Place + Debug,
{
    let all = forms.unsaved();
    all.map(|(spot, text)| (of.clone(), format!("{spot:?}"), text.to_owned()))
        .collect()
}

/// The same for what the store has.
fn kept<S>(of: &Id, words: &str) -> Vec<Text>
where
    S: Place + Debug,
{
    let mut forms = Forms::<S>::default();
    forms.found(words.to_owned());
    texts(of, &forms)
}

impl Boards {
    /// Stands for everything that someone wrote here and that the server doesn't have, also on
    /// what no view shows. Another number after each change, and nothing if there is none.
    ///
    /// What the outbox has isn't in it: that counts with the messages. Until the store has said
    /// what an earlier start left, only [`has_unsaved`](crate::has_unsaved) knows of that.
    pub fn unsaved_mark(&self) -> Option<u64> {
        // A text is the same one in a field and in the store, so that nothing but writing
        // makes another number.
        let mut all: BTreeSet<Text> = BTreeSet::new();
        for (board, open) in &self.boards {
            all.extend(texts(board, &open.forms));
        }
        for (card, sheet) in &self.cards {
            all.extend(texts(card, &sheet.forms));
        }
        for (board, of, words) in self.left_words() {
            match of {
                // Its fields have them, and here they can be older.
                Words::Board if self.boards.get(board).is_some_and(|open| open.loaded) => {}
                Words::Card(card) if self.has_fields(card) => {}
                // The mail itself is below.
                Words::Mail => {}
                Words::Board => all.extend(kept::<BoardSpot>(board, words)),
                Words::Card(card) => all.extend(kept::<Spot>(card, words)),
            }
        }
        let loose = self.mail.iter().filter_map(Mail::loose);
        all.extend(loose.map(|(id, text)| (id.clone(), String::new(), text.to_owned())));
        if all.is_empty() {
            return None;
        }
        let mut mark = DefaultHasher::new();
        all.hash(&mut mark);
        Some(mark.finish())
    }

    /// The same for what only the memory has: the store hasn't confirmed it, or wasn't given it,
    /// because nobody knows yet what is there. Ask after [`Boards::pause`], once the store has
    /// answered.
    pub fn unwritten_mark(&self) -> Option<u64> {
        let mut all: BTreeSet<Text> = BTreeSet::new();
        for (place, words) in &self.left {
            if self.unkept.contains_key(place) {
                all.insert((place.0.clone(), format!("{:?}", place.1), words.clone()));
            }
        }
        all.extend(self.unread_texts());
        if all.is_empty() {
            return None;
        }
        let mut mark = DefaultHasher::new();
        all.hash(&mut mark);
        Some(mark.finish())
    }

    /// What somebody has typed where nobody knows yet what the store has.
    fn unread_texts(&self) -> BTreeSet<Text> {
        let mut all = BTreeSet::new();
        let boards = self.boards.iter();
        for (board, open) in boards.filter(|(_, own)| !own.loaded && !own.fresh.is_gone()) {
            all.extend(texts(board, &open.forms));
        }
        let cards = self.cards.iter();
        for (card, sheet) in cards.filter(|(_, own)| !own.loaded && !own.fresh.is_gone()) {
            all.extend(texts(card, &sheet.forms));
        }
        all
    }

    /// The words that [`Boards::unwritten_mark`] stands for, for copying.
    pub fn unwritten_words(&self) -> Vec<String> {
        let mut all = self.unread_texts();
        for (place, words) in &self.left {
            if !self.unkept.contains_key(place) {
                continue;
            }
            match &place.1 {
                Words::Board => all.extend(kept::<BoardSpot>(&place.0, words)),
                Words::Card(card) => all.extend(kept::<Spot>(card, words)),
                Words::Mail => {
                    let loose = self.mail.iter().filter_map(Mail::loose);
                    all.extend(
                        loose.map(|(id, text)| (id.clone(), String::new(), text.to_owned())),
                    );
                }
            }
        }
        let words = all.into_iter().map(|(.., text)| text);
        words.filter(|text| !text.trim().is_empty()).collect()
    }
}
