//! Names that are offered while someone types `@` or `#`. Which ones there are is in
//! `aulora_conversation::naming`, for every client.

use aulora_account::{Do, Now};
use aulora_client_chat::{
    mentions::{Token, complete, suggest, token},
    text::{from_utf16, to_utf16},
};
use aulora_conversation::naming::{choices, nameable};

use crate::{Client, chat::Room};

/// More than fit on a phone beside each other. The best come first.
const OFFERED: usize = 8;

/// One name that fits what was typed so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// With its mark, as it will stand in the text.
    pub name: String,
    /// What it is, for a screen reader.
    pub kind: &'static str,
}

impl Client {
    /// The text of a field, the caret in it, and the name that begins before that.
    fn unfinished(&self, room: &Room) -> Option<(&str, usize, Token)> {
        let text = self.talk(room)?.draft(&self.slot(room));
        let caret = from_utf16(text, *self.carets.get(room)?);
        Some((text, caret, token(text, caret)?))
    }

    /// The names that fit, the best first. Nothing unless someone is typing one.
    pub(crate) fn offers(&self, room: &Room, now: Now) -> Vec<Offer> {
        let Some((_, _, token)) = self.unfinished(room) else {
            return vec![];
        };
        let (Some(lists), Some(talk)) = (self.lists(room), self.talk(room)) else {
            return vec![];
        };
        // Until it is known who can read this, a name could be somebody's who can't.
        let readers = Some(talk.readers().unwrap_or_default());
        let names = nameable(lists, readers, self.may_call_everyone(room, now));
        let all = choices(&names, token.mark);
        let best = suggest(&token.query, all.iter().map(|one| one.0), OFFERED);
        let offer = |at: usize| Offer {
            name: format!("{}{}", token.mark, all[at].0),
            kind: all[at].1,
        };
        best.into_iter().map(offer).collect()
    }

    /// Where the caret is in the field now, in UTF-16 units, or nothing if the field has
    /// lost it or something is selected.
    pub fn caret(&mut self, room: &Room, caret: Option<usize>, now: Now) -> Vec<Do> {
        match caret {
            Some(caret) => self.carets.insert(room.clone(), caret),
            None => self.carets.remove(room),
        };
        let asks = self.unfinished(room).is_some_and(|(_, _, t)| t.mark == '@');
        if !asks {
            return vec![];
        }
        self.naming.insert(room.clone());
        self.with(room, now, |talk, now| talk.ask_readers(now))
    }

    /// Finds out what those are called who can read the rooms where someone types a name.
    pub(crate) fn name_readers(&mut self) -> Vec<Do> {
        let mut out = vec![];
        for room in std::mem::take(&mut self.naming) {
            let readers = self.talk(&room).map(|talk| talk.readers());
            match readers {
                Some(Some(readers)) => {
                    let readers = readers.to_vec();
                    out.extend(self.accounts.ask_names(room.account, readers));
                }
                // They are on their way.
                Some(None) => {
                    self.naming.insert(room);
                }
                None => {}
            }
        }
        out
    }

    /// Puts one of the offered names into the text. The field gets it, and the caret, from
    /// [`Client::board`].
    pub fn complete(&mut self, room: &Room, at: usize, now: Now) -> Vec<Do> {
        let offers = self.offers(room, now);
        let (Some(offer), Some((text, caret, token))) = (offers.get(at), self.unfinished(room))
        else {
            return vec![];
        };
        let name = &offer.name[token.mark.len_utf8()..];
        let (text, caret) = complete(text, caret, &token, name);
        self.carets.insert(room.clone(), to_utf16(&text, caret));
        let slot = self.slot(room);
        self.with(room, now, |talk, now| talk.typed(slot, text, now))
    }
}
