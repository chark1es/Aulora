//! Names that are offered while someone types `@` or `#`, and emojis after a `:`.

use aulora_account::{Do, Now};
use aulora_client_chat::{
    mentions,
    text::{from_utf16, to_utf16},
};
use aulora_conversation::{Slot, codes, nameable};

use crate::{Client, chat::Room};

/// How many emojis are offered for a code.
const CODES: usize = 8;

/// What someone hasn't finished typing.
enum Token {
    Name(mentions::Token),
    Code(codes::Token),
}

/// One name or emoji that fits what was typed so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// A name with its mark, or an emoji with its code.
    pub name: String,
    /// What it is, for a screen reader.
    pub kind: String,
    /// What will stand in the text.
    text: String,
}

impl Offer {
    /// A person or a role, behind this mark.
    pub(crate) fn named(mark: char, one: mentions::Offer) -> Self {
        Self {
            name: format!("{mark}{}", one.name),
            kind: one.kind,
            text: one.name,
        }
    }
}

/// Where a colon stands that is all that is new, in bytes.
fn typed_colon(before: &str, text: &str) -> Option<usize> {
    if text.len() != before.len() + 1 {
        return None;
    }
    let same = before.bytes().zip(text.bytes());
    let at = same.take_while(|(old, new)| old == new).count();
    let is_colon = text.as_bytes().get(at) == Some(&b':');
    (is_colon && text.as_bytes()[at + 1..] == before.as_bytes()[at..]).then_some(at)
}

impl Client {
    /// The text of a field, the caret in it, and what begins before that.
    fn unfinished(&self, room: &Room) -> Option<(&str, usize, Token)> {
        let text = self.talk(room)?.draft(&self.slot(room));
        let caret = from_utf16(text, *self.carets.get(room)?);
        let name = mentions::token(text, caret);
        let code = codes::token(text, caret);
        // Both can begin before the same caret, and the later one is meant.
        let token = match (name, code) {
            (Some(name), Some(code)) if code.start > name.start => Token::Code(code),
            (Some(name), _) => Token::Name(name),
            (None, code) => Token::Code(code?),
        };
        Some((text, caret, token))
    }

    /// The names that fit, the best first. Nothing unless someone is typing one.
    pub(crate) fn offers(&self, room: &Room, now: Now) -> Vec<Offer> {
        let Some((_, _, token)) = self.unfinished(room) else {
            return vec![];
        };
        let token = match token {
            Token::Name(token) => token,
            Token::Code(token) => return self.codes(room, &token),
        };
        let (Some(lists), Some(talk)) = (self.lists(room), self.talk(room)) else {
            return vec![];
        };
        // Until it is known who can read this, a name could be somebody's who can't.
        let readers = Some(talk.readers().unwrap_or_default());
        let names = nameable(lists, readers, self.may_call_everyone(room, now));
        let offers = mentions::offers(&names, &token).into_iter();
        offers.map(|one| Offer::named(token.mark, one)).collect()
    }

    fn codes(&self, room: &Room, token: &codes::Token) -> Vec<Offer> {
        let talks = self.rooms.talks(room.account);
        let tone = talks.and_then(|talks| talks.recent().tone);
        let offers = codes::offers(token, self.emojis.support(), tone, CODES).into_iter();
        let offers = offers.map(|one| Offer {
            name: format!("{} {}", one.sign, one.code),
            kind: one.name,
            text: one.sign,
        });
        offers.collect()
    }

    /// The text with an emoji, if someone has just typed the second colon of its code.
    pub(crate) fn with_emoji(&mut self, room: &Room, slot: &Slot, text: &str) -> Option<String> {
        let before = self.talk(room)?.draft(slot);
        let colon = typed_colon(before, text)?;
        let talks = self.rooms.talks(room.account);
        let tone = talks.and_then(|talks| talks.recent().tone);
        let (text, caret) = codes::closed(text, colon + 1, tone)?;
        self.carets.insert(room.clone(), to_utf16(&text, caret));
        Some(text)
    }

    /// Where the caret is in the field now, in UTF-16 units, or nothing if the field has
    /// lost it or something is selected.
    pub fn caret(&mut self, room: &Room, caret: Option<usize>, now: Now) -> Vec<Do> {
        match caret {
            Some(caret) => self.carets.insert(room.clone(), caret),
            None => self.carets.remove(room),
        };
        let asks = self
            .unfinished(room)
            .is_some_and(|(_, _, token)| matches!(token, Token::Name(token) if token.mark == '@'));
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
            let Some(talk) = self.talk(&room) else {
                continue;
            };
            let readers = talk.readers().map(<[_]>::to_vec);
            // They are on their way, or somebody new is.
            let waits = talk.awaits_readers() || readers.is_none();
            if let Some(readers) = readers {
                out.extend(self.accounts.ask_names(room.account, readers));
            }
            if waits {
                self.naming.insert(room);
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
        let is_emoji = matches!(token, Token::Code(_));
        let (text, caret) = match token {
            Token::Name(token) => mentions::complete(text, caret, &token, &offer.text),
            Token::Code(token) => codes::complete(text, caret, &token, &offer.text),
        };
        self.carets.insert(room.clone(), to_utf16(&text, caret));
        let slot = self.slot(room);
        let mut out = self.with(room, now, |talk, now| talk.typed(slot, text, now));
        if is_emoji {
            out.extend(self.used_emoji(room.account, &offer.text, now));
        }
        out
    }
}
