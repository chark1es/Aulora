//! Another text for a message, and what it goes over. Nothing here needs a browser.
use aulora_api::{Id, chat::Message};
use aulora_client_chat::text::trimmed;

/// What a message says, and since which revision.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub revision: i64,
    pub body: String,
}

impl Text {
    /// Nothing of a message that is deleted.
    pub fn of(message: &Message) -> Option<Self> {
        message.deleted_at.is_none().then(|| Self {
            revision: message.revision(),
            body: message.body.clone().unwrap_or_default(),
        })
    }
}

/// A text that left for the server. It is known to the whole page, because the editor can be closed
/// and opened again before the answer is here.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub message: Id,
    /// The revision that it goes over.
    pub over: i64,
    pub body: String,
    /// The server has it. The message itself can still be on its way.
    pub is_saved: bool,
}

/// The blanks at the end aren't sent.
fn same(one: &str, other: &str) -> bool {
    one == other || trimmed(one) == trimmed(other)
}

/// What one editor goes over.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    /// The message as the person saw it last.
    seen: Text,
    /// What they sent for it themselves. Nobody has to ask them about that.
    own: Vec<String>,
}

impl Base {
    pub fn new(seen: Text) -> Self {
        Self { seen, own: vec![] }
    }

    /// The text that a change is a change of.
    pub fn words<'a>(&'a self, sent: Option<&'a Sent>) -> &'a str {
        match sent {
            Some(sent) if sent.is_saved && self.seen.revision <= sent.over => &sent.body,
            _ => &self.seen.body,
        }
    }

    /// Whether this is another text than the server has, or than it will have in a moment.
    pub fn is_changed(&self, sent: Option<&Sent>, text: &str) -> bool {
        let is_other = |sent: &Sent| !sent.is_saved && !same(&sent.body, text);
        !same(self.words(sent), text) || sent.is_some_and(is_other)
    }

    /// Takes in what the message says by now, if that is from here or nothing new. Returns whether
    /// this changed.
    pub fn hears(&mut self, now: Option<&Text>, sent: Option<&Sent>) -> bool {
        let before = self.clone();
        if let Some(sent) = sent.filter(|sent| !self.own.contains(&sent.body)) {
            self.own.push(sent.body.clone());
        }
        if let Some(now) = now.filter(|now| now.revision > self.seen.revision)
            && (now.body == self.seen.body || self.own.contains(&now.body))
        {
            self.seen = now.clone();
        }
        *self != before
    }

    /// What somebody else wrote since, on whatever device, if `text` isn't just that.
    pub fn theirs(&self, now: Option<&Text>, sent: Option<&Sent>, text: &str) -> Option<String> {
        let mut heard = self.clone();
        heard.hears(now, sent);
        let now = now.filter(|now| now.revision > heard.seen.revision)?;
        (!same(&now.body, text)).then(|| now.body.clone())
    }

    /// The person has seen it, and goes on from there.
    pub fn accepts(&mut self, now: Text) {
        self.seen = now;
    }

    /// The revision that the next text goes over, once nothing is [`theirs`](Self::theirs).
    pub fn over(&self, now: Option<&Text>) -> i64 {
        let now = now.map_or(0, |now| now.revision);
        now.max(self.seen.revision)
    }
}
