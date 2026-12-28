//! Writing in a note while others may do the same. Nothing that was typed is
//! lost: it is a draft until the server has it.
use aulora_api::{
    Id,
    notes::{Note, UpdateNote},
};
use serde::{Deserialize, Serialize};

/// Save after nothing was typed for this long.
pub const PAUSE_MS: u64 = 1500;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub title: String,
    pub body: String,
}

impl Text {
    pub fn of(note: &Note) -> Self {
        Self {
            title: note.summary.title.clone(),
            body: note.body.clone(),
        }
    }
}

/// A note that someone writes in, with the text that they began from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Editing {
    pub base: Text,
    pub text: Text,
}

/// What to do about it now.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Send(Box<UpdateNote>),
    /// The note is that way already.
    Nothing,
    /// The title can't be empty.
    Unnamed,
    /// Somebody else changed the same part to something else. Show theirs
    /// beside what was typed, and let the person decide.
    Contested,
}

/// The server takes the spaces around a title away. That is no change.
fn same_title(one: &str, other: &str) -> bool {
    one.trim() == other.trim()
}

fn same_body(one: &str, other: &str) -> bool {
    one == other
}

type Same = fn(&str, &str) -> bool;

/// Whether somebody else has changed this part, and to something else.
fn contested(same: Same, base: &str, mine: &str, now: &str) -> bool {
    !same(mine, base) && !same(now, base) && !same(now, mine)
}

impl Editing {
    pub fn new(note: &Note) -> Self {
        let text = Text::of(note);
        Self {
            base: text.clone(),
            text,
        }
    }

    pub fn is_changed(&self) -> bool {
        !same_title(&self.text.title, &self.base.title) || self.text.body != self.base.body
    }

    /// For the draft in the store. Empty if there is nothing to keep.
    pub fn stored(&self) -> String {
        if !self.is_changed() {
            return String::new();
        }
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn restored(draft: &str) -> Option<Self> {
        // Through a value, as everything else is read. A second way to read
        // costs the web client room.
        let value: serde_json::Value = serde_json::from_str(draft).ok()?;
        Self::deserialize(&value).ok()
    }

    pub fn is_contested(&self, now: &Note) -> bool {
        let (base, mine) = (&self.base, &self.text);
        contested(same_title, &base.title, &mine.title, &now.summary.title)
            || contested(same_body, &base.body, &mine.body, &now.body)
    }

    /// Takes over what others changed in the parts that this person hasn't
    /// touched. True if the text is another one now.
    pub fn follow(&mut self, now: &Note) -> bool {
        let before = self.text.clone();
        let part = |same: Same, base: &mut String, mine: &mut String, now: &str| {
            if same(base, now) {
                return;
            }
            if same(mine, base) {
                now.clone_into(mine);
                now.clone_into(base);
            } else if same(mine, now) {
                base.clone_from(mine);
            }
        };
        let (base, mine) = (&mut self.base, &mut self.text);
        let title = &now.summary.title;
        part(same_title, &mut base.title, &mut mine.title, title);
        part(same_body, &mut base.body, &mut mine.body, &now.body);
        self.text != before
    }

    /// Goes on over what is there now. Saving then replaces it.
    pub fn accept(&mut self, now: &Note) {
        self.base = Text::of(now);
    }

    /// The command that saves this over the note as it is `now`.
    pub fn next(&self, now: &Note) -> Next {
        if self.is_contested(now) {
            return Next::Contested;
        }
        let part = |same: Same, base: &str, mine: &str, now: &str| {
            (!same(mine, base) && !same(mine, now)).then(|| mine.to_owned())
        };
        let (base, mine) = (&self.base, &self.text);
        let mut next = UpdateNote::new(now.summary.id.clone(), now.summary.revision);
        next.title = part(same_title, &base.title, &mine.title, &now.summary.title);
        next.body = part(same_body, &base.body, &mine.body, &now.body);
        if next
            .title
            .as_ref()
            .is_some_and(|title| title.trim().is_empty())
        {
            return Next::Unnamed;
        }
        if next.title.is_none() && next.body.is_none() {
            return Next::Nothing;
        }
        Next::Send(Box::new(next))
    }

    /// The server has this text. More can have been typed since it was sent.
    pub fn saved(&mut self, sent: &UpdateNote) {
        if let Some(title) = &sent.title {
            self.base.title.clone_from(title);
        }
        if let Some(body) = &sent.body {
            self.base.body.clone_from(body);
        }
    }
}

/// The note once the server has carried this out and made this revision.
pub fn applied(note: &Note, change: &UpdateNote, revision: i64) -> Note {
    let mut next = note.clone();
    let UpdateNote {
        title,
        body,
        folder,
        tags,
        ..
    } = change.clone();
    let summary = &mut next.summary;
    summary.title = title.unwrap_or(std::mem::take(&mut summary.title));
    summary.folder = folder.unwrap_or(summary.folder.take());
    summary.tags = tags.unwrap_or(std::mem::take(&mut summary.tags));
    summary.revision = revision;
    next.body = body.unwrap_or(std::mem::take(&mut next.body));
    next
}

/// The name of the draft of a note in the store, in the stream `notes`.
pub fn draft_slot(note: &Id) -> String {
    format!("note/{note}")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::library::tests::summary;

    pub fn note(title: &str, body: &str, revision: i64) -> Note {
        let mut summary = summary("n1", None, 5);
        summary.title = title.into();
        summary.revision = revision;
        Note {
            summary,
            body: body.into(),
        }
    }

    fn sent(next: Next) -> UpdateNote {
        match next {
            Next::Send(command) => *command,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_change_goes_over_what_others_did_to_the_other_part() {
        let before = note("Trip", "Bring a map", 1);
        let mut own = Editing::new(&before);
        assert_eq!(own.next(&before), Next::Nothing);
        own.text.body = "Bring two maps".into();
        let now = note("Autumn trip", "Bring a map", 2);
        let command = sent(own.next(&now));
        assert_eq!((command.revision, &command.title), (2, &None));
        assert_eq!(command.body.as_deref(), Some("Bring two maps"));
        // The field with the title follows, because nobody typed in it.
        assert!(own.follow(&now));
        assert_eq!(own.text.title, "Autumn trip");
        assert_eq!(own.text.body, "Bring two maps");
        assert!(!own.follow(&now));
    }

    #[test]
    fn the_same_part_has_to_be_decided() {
        let before = note("Trip", "Bring a map", 1);
        let mut own = Editing::new(&before);
        own.text.body = "Bring two maps".into();
        let now = note("Trip", "Bring no map", 2);
        assert!(own.is_contested(&now) && !own.follow(&now));
        assert_eq!(own.next(&now), Next::Contested);
        assert_eq!(own.text.body, "Bring two maps");
        own.accept(&now);
        assert_eq!(sent(own.next(&now)).body.as_deref(), Some("Bring two maps"));
        // Both wrote the same.
        let same = note("Trip", "Bring two maps", 3);
        let mut own = Editing::new(&before);
        own.text.body = "Bring two maps".into();
        assert_eq!(own.next(&same), Next::Nothing);
        own.follow(&same);
        assert!(!own.is_changed());
    }

    #[test]
    fn what_is_typed_during_a_save_is_saved_next() {
        let before = note("Trip", "a", 1);
        let mut own = Editing::new(&before);
        own.text.body = "ab".into();
        let command = sent(own.next(&before));
        own.text.body = "abc".into();
        own.saved(&command);
        let now = applied(&before, &command, 2);
        assert!(!own.is_contested(&now) && own.is_changed());
        let next = sent(own.next(&now));
        assert_eq!((next.revision, next.body.as_deref()), (2, Some("abc")));
    }

    #[test]
    fn a_note_needs_a_title() {
        let before = note("Trip", "a", 1);
        let mut own = Editing::new(&before);
        own.text.title = "  ".into();
        assert_eq!(own.next(&before), Next::Unnamed);
        own.text.title = " Autumn ".into();
        let command = sent(own.next(&before));
        own.saved(&command);
        // The server keeps it without the spaces. Nobody has to decide that,
        // and a space at the end stays for the next word.
        own.text.title = " Autumn w".into();
        let now = note("Autumn", "a", 2);
        assert!(!own.is_contested(&now) && !own.follow(&now));
        assert_eq!(sent(own.next(&now)).title.as_deref(), Some(" Autumn w"));
        own.text.title = " Autumn ".into();
        assert!(!own.is_changed());
    }

    #[test]
    fn a_draft_remembers_what_it_began_from() {
        let mut own = Editing::new(&note("Trip", "a", 1));
        assert_eq!(own.stored(), "");
        own.text.body = "\"b\"\n".into();
        assert_eq!(Editing::restored(&own.stored()), Some(own));
        assert_eq!(Editing::restored(""), None);
    }

    #[test]
    fn folder_and_tags_are_applied_too() {
        let mut change = UpdateNote::new(Id::new("n1").unwrap(), 1);
        change.folder = Some(Id::new("f1"));
        change.tags = Some(vec![Id::new("t1").unwrap()]);
        let next = applied(&note("Trip", "a", 1), &change, 2);
        assert_eq!(next.summary.folder, Id::new("f1"));
        assert_eq!(next.summary.tags.len(), 1);
        assert_eq!(
            (next.summary.title.as_str(), next.body.as_str()),
            ("Trip", "a")
        );
        change.folder = Some(None);
        assert_eq!(applied(&next, &change, 3).summary.folder, None);
    }
}
