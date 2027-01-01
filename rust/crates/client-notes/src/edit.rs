//! Writing in a note while others may do the same. Nothing that was typed is
//! lost: it is a draft until the server has it.
use crate::diff::added;
use aulora_api::{
    Id, decode,
    notes::{Note, UpdateNote},
};
use serde::{Deserialize, Serialize};

/// Save after nothing was typed for this long.
pub const PAUSE_MS: u64 = 1500;
/// The same in the middle of a word that the keyboard composes. Whoever writes Japanese or
/// Chinese stops there to choose, and nobody else should read half a word. It has an end, because
/// Android's keyboards compose every word, and don't end the last one by themselves.
pub const COMPOSING_MS: u64 = 30_000;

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

/// The parts that a save writes, while nobody knows yet whether the server has them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Sent {
    /// The one that it goes over. The server takes it over no other one.
    revision: i64,
    title: Option<String>,
    body: Option<String>,
}

/// A note that someone writes in, with the text that they began from.
///
/// Say when a save begins with [`Editing::sends`], and how it ended with [`Editing::saved`] or
/// [`Editing::refused`]. Until then the note can have the old text or the one that was sent, so
/// whoever goes back to the old one has changed something, too.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Editing {
    pub base: Text,
    pub text: Text,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sent: Option<Sent>,
    /// What an earlier start left of the same note, if it and this text exclude each other.
    /// Nothing is sent before the person has chosen one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    earlier: Option<Box<Editing>>,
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
    /// beside what was typed, and let the person decide. Or it is
    /// [`Editing::earlier`] that they have to decide about.
    Contested,
}

/// The server takes the spaces around a title away. That is no change.
fn same_title(one: &str, other: &str) -> bool {
    one.trim() == other.trim()
}

fn same_body(one: &str, other: &str) -> bool {
    one == other
}

/// A stored edit with the words that belong to its author: see [`Editing::stored_with_words`].
#[derive(Serialize)]
struct WithWords {
    #[serde(flatten)]
    edit: Editing,
    words: String,
}

/// A store takes no longer draft.
const LONGEST: usize = 1024 * 1024;

type Same = fn(&str, &str) -> bool;

/// One part of two texts that became one: what it goes over, what it says, and whether anything in
/// it is from the older one.
struct One {
    base: String,
    text: String,
    is_older: bool,
}

/// One part of a note: its title, or its text.
struct Part<'a> {
    same: Same,
    base: &'a str,
    mine: &'a str,
    /// What is on its way.
    sent: Option<&'a str>,
}

impl Part<'_> {
    /// This part, together with what an earlier start `left` of it. Nothing if somebody has to
    /// choose. The two can have begun from different versions of the note.
    fn with(
        &self,
        left: &Self,
        joined: impl Fn(&str, &str, &str) -> Option<String>,
    ) -> Option<One> {
        let same = self.same;
        let one = |base: &str, text: String, is_older| One {
            base: base.to_owned(),
            text,
            is_older,
        };
        // Nobody changed it there, or it is in what this person has seen since.
        if !left.is_changed() || same(left.mine, self.base) || same(left.mine, self.mine) {
            return Some(one(self.base, self.mine.to_owned(), false));
        }
        if same(left.base, self.base) {
            let both = joined(self.base, self.mine, left.mine)?;
            return Some(one(self.base, both, true));
        }
        // It keeps what it began from. If the note is another one by now, that is a question too.
        (!self.is_changed()).then(|| one(left.base, left.mine.to_owned(), true))
    }

    fn is_changed(&self) -> bool {
        let is_other = |sent: &str| !(self.same)(self.mine, sent);
        !(self.same)(self.mine, self.base) || self.sent.is_some_and(is_other)
    }

    /// Whether the note has it from this very editing.
    fn is_own(&self, now: &str) -> bool {
        self.sent.is_some_and(|sent| (self.same)(now, sent))
    }

    /// Whether somebody else has changed it, and to something else.
    fn is_contested(&self, now: &str) -> bool {
        let same = self.same;
        let both = !same(self.mine, self.base) && !same(now, self.base);
        both && !same(now, self.mine) && !self.is_own(now)
    }

    /// What to send over the note as it is `now`.
    fn next(&self, now: &str) -> Option<String> {
        let touched = !(self.same)(self.mine, self.base) || self.is_own(now);
        (touched && !(self.same)(self.mine, now)).then(|| self.mine.to_owned())
    }
}

impl Editing {
    pub fn new(note: &Note) -> Self {
        let text = Text::of(note);
        Self {
            base: text.clone(),
            text,
            sent: None,
            earlier: None,
        }
    }

    /// Somebody wrote `text` over `base`.
    pub fn over(base: Text, text: Text) -> Self {
        Self {
            base,
            text,
            sent: None,
            earlier: None,
        }
    }

    /// What is written here, together with what an earlier start `left` of the same note: one text
    /// if that can be, and else both, for the person to choose. `joined` gives one text for two that
    /// began from the same one, or nothing if they exclude each other.
    #[must_use]
    pub fn with(mut self, left: Self, joined: impl Fn(&str, &str, &str) -> Option<String>) -> Self {
        let title = self.title().with(&left.title(), &joined);
        let body = self.body().with(&left.body(), &joined);
        let (Some(title), Some(body), None) = (title, body, &self.earlier) else {
            self.keeps_beside(left);
            return self;
        };
        let sent = left.sent.filter(|_| title.is_older || body.is_older);
        Self {
            base: Text {
                title: title.base,
                body: body.base,
            },
            text: Text {
                title: title.text,
                body: body.text,
            },
            sent: self.sent.or(sent),
            earlier: left.earlier,
        }
    }

    /// An earlier start left this, and it can't be one text with what is written here.
    pub fn keeps_beside(&mut self, other: Self) {
        match &mut self.earlier {
            Some(earlier) => earlier.keeps_beside(other),
            None => self.earlier = Some(Box::new(other)),
        }
    }

    /// The same for what a store says late, which can have several texts behind each other. One that
    /// is here already isn't there twice, and whatever is behind it stays.
    pub fn finds(&mut self, left: Self) {
        let mut next = Some(left);
        while let Some(mut one) = next {
            next = one.earlier.take().map(|earlier| *earlier);
            if !self.has(&one.text) {
                self.keeps_beside(one);
            }
        }
    }

    fn has(&self, text: &Text) -> bool {
        let earlier = self.earlier.as_ref();
        self.text == *text || earlier.is_some_and(|earlier| earlier.has(text))
    }

    /// What to choose from beside this text, if there is something.
    pub fn earlier(&self) -> Option<&Text> {
        self.earlier.as_ref().map(|earlier| &earlier.text)
    }

    /// The person has seen both and keeps what is written here. True if there was something to
    /// choose. There can be yet another one after that.
    pub fn keep_this(&mut self) -> bool {
        let Some(earlier) = self.earlier.take() else {
            return false;
        };
        self.earlier = earlier.earlier;
        true
    }

    /// The same, and they go on with the earlier text. `now` is the note as it is here.
    pub fn take_earlier(&mut self, now: Option<&Note>) -> bool {
        let Some(earlier) = self.earlier.take() else {
            return false;
        };
        *self = *earlier;
        if let Some(now) = now {
            self.follow(now);
        }
        true
    }

    fn title(&self) -> Part<'_> {
        let sent = self.sent.as_ref();
        Part {
            same: same_title,
            base: &self.base.title,
            mine: &self.text.title,
            sent: sent.and_then(|sent| sent.title.as_deref()),
        }
    }

    fn body(&self) -> Part<'_> {
        let sent = self.sent.as_ref();
        Part {
            same: same_body,
            base: &self.base.body,
            mine: &self.text.body,
            sent: sent.and_then(|sent| sent.body.as_deref()),
        }
    }

    pub fn is_changed(&self) -> bool {
        self.title().is_changed() || self.body().is_changed() || self.earlier.is_some()
    }

    fn kept(&self) -> Self {
        let mut kept = self.clone();
        if !self.is_newer() {
            // The text says it already.
            kept.sent = None;
        }
        kept
    }

    /// For the draft in the store. Empty if there is nothing to keep.
    pub fn stored(&self) -> String {
        if !self.is_changed() {
            return String::new();
        }
        serde_json::to_string(&self.kept()).unwrap_or_default()
    }

    /// The same with [`Editing::own_words`] in the field `words`, for a client that gives them back
    /// from the draft alone once nobody may read the note any more.
    pub fn stored_with_words(&self) -> String {
        let stored = self.stored();
        if stored.is_empty() {
            return stored;
        }
        let whole = WithWords {
            edit: self.kept(),
            words: self.own_words(),
        };
        let whole = serde_json::to_string(&whole).unwrap_or_default();
        // The edit itself matters more.
        if whole.is_empty() || whole.len() > LONGEST {
            stored
        } else {
            whole
        }
    }

    /// Whether a draft from [`Editing::stored_with_words`] has the words too. One that is too long
    /// for that has only the edit, and then nobody can give them back from it.
    pub fn has_words(draft: &str) -> bool {
        #[derive(Deserialize)]
        struct Kept {
            words: Option<String>,
        }
        decode::<Kept>(draft.as_bytes()).is_some_and(|kept| kept.words.is_some())
    }

    /// The lines that this person wrote and that aren't saved, without anything that was there
    /// before. Empty if there are none.
    pub fn own_words(&self) -> String {
        let mut own = vec![];
        if !same_title(&self.text.title, &self.base.title) {
            own.push(self.text.title.trim());
        }
        own.extend(added(&self.base.body, &self.text.body));
        let own = own.join("\n").trim().to_owned();
        let earlier = self.earlier.as_ref().map(|earlier| earlier.own_words());
        let all = [own, earlier.unwrap_or_default()];
        let all = all.into_iter().filter(|words| !words.is_empty());
        all.collect::<Vec<_>>().join("\n")
    }

    pub fn restored(draft: &str) -> Option<Self> {
        decode(draft.as_bytes())
    }

    /// Whether somebody else has changed the same part since. [`Editing::earlier`] is another
    /// question.
    pub fn is_contested(&self, now: &Note) -> bool {
        self.title().is_contested(&now.summary.title) || self.body().is_contested(&now.body)
    }

    /// Someone typed. Whoever goes back to the text that they began from has changed nothing any
    /// more, so that part goes on with what others have made of it since. `now` is the note as
    /// it is here. True if a field has to show another text than the one that was typed.
    pub fn typed(&mut self, now: Option<&Note>, change: impl FnOnce(&mut Text)) -> bool {
        change(&mut self.text);
        now.is_some_and(|now| self.follow(now))
    }

    /// Takes over what others changed in the parts that this person hasn't
    /// touched. True if the text is another one now.
    pub fn follow(&mut self, now: &Note) -> bool {
        if let Some(earlier) = &mut self.earlier {
            earlier.follow(now);
        }
        let before = self.text.clone();
        let own = (
            self.title().is_own(&now.summary.title),
            self.body().is_own(&now.body),
        );
        // Whatever was sent is in there by now, or it is refused.
        let is_over = |sent: &Sent| now.summary.revision > sent.revision;
        if self.sent.as_ref().is_some_and(is_over) {
            self.sent = None;
        }
        let part = |same: Same, own: bool, base: &mut String, mine: &mut String, now: &str| {
            if own {
                // What was typed since goes over it, also if that is the text from before.
                return now.clone_into(base);
            }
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
        part(same_title, own.0, &mut base.title, &mut mine.title, title);
        part(same_body, own.1, &mut base.body, &mut mine.body, &now.body);
        self.text != before
    }

    /// Goes on over what is there now. Saving then replaces it.
    pub fn accept(&mut self, now: &Note) {
        self.base = Text::of(now);
        self.sent = None;
    }

    /// The command that saves this over the note as it is `now`.
    pub fn next(&self, now: &Note) -> Next {
        if self.earlier.is_some() || self.is_contested(now) {
            return Next::Contested;
        }
        let mut next = UpdateNote::new(now.summary.id.clone(), now.summary.revision);
        next.title = self.title().next(&now.summary.title);
        next.body = self.body().next(&now.body);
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

    /// This is on its way now.
    pub fn sends(&mut self, command: &UpdateNote) {
        self.sent = Some(Sent {
            revision: command.revision,
            title: command.title.clone(),
            body: command.body.clone(),
        });
    }

    /// Whether something else was typed since the save began that is on its way.
    pub fn is_newer(&self) -> bool {
        let differs = |part: Part<'_>| {
            let sent = part.sent;
            sent.is_some_and(|sent| !(part.same)(part.mine, sent))
        };
        differs(self.title()) || differs(self.body())
    }

    /// Whether a save has begun and nobody knows how it ended. Without one on its way, such as
    /// after a restart, only the note as the server has it now can say.
    pub fn is_unsure(&self) -> bool {
        self.sent.is_some()
    }

    /// The server didn't take it, and won't. If that isn't certain, [`Editing::follow`] the note
    /// as it is now before.
    pub fn refused(&mut self) {
        self.sent = None;
    }

    /// The server has this text. More can have been typed since it was sent.
    pub fn saved(&mut self, sent: &UpdateNote) {
        self.sent = None;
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
    fn a_draft_has_the_words_of_its_author_and_nobody_elses() {
        let mut own = Editing::new(&note("Trip", "Bring a map\nMeet at six", 1));
        assert_eq!(own.stored_with_words(), "");
        own.text.body = "Bring a map\nBring a rope\nMeet at six".into();
        assert_eq!(own.own_words(), "Bring a rope");
        let stored = own.stored_with_words();
        let whole: serde_json::Value = serde_json::from_str(&stored).unwrap();
        assert_eq!(whole["words"], "Bring a rope");
        assert_eq!(Editing::restored(&stored), Some(own.clone()));
        own.text.title = "Long trip".into();
        assert_eq!(own.own_words(), "Long trip\nBring a rope");
        assert!(Editing::has_words(&stored));
        // Without room for both, the edit is there and says that its words aren't.
        let mut long = Editing::new(&note("Trip", &"a".repeat(300_000), 1));
        long.text.body.push('\n');
        long.text.body.push_str(&"b".repeat(300_000));
        let stored = long.stored_with_words();
        assert!(!Editing::has_words(&stored) && !Editing::has_words(""));
        assert_eq!(Editing::restored(&stored), Some(long));
        // Whoever only took something out has nothing to copy.
        let mut less = Editing::new(&note("Trip", "one\ntwo", 1));
        less.text.body = "one".into();
        assert_eq!(less.own_words(), "");
        assert!(!less.stored_with_words().is_empty());
    }

    /// The first line and the last one, so that everything between them is in the change.
    #[test]
    fn in_a_long_note_only_the_lines_of_its_author_are_theirs() {
        let middle: String = (0..500).map(|n| format!("line {n}\n")).collect();
        let before = note("Trip", &format!("first\n{middle}last"), 1);
        let mut own = Editing::new(&before);
        own.text.body = format!("my first\n{middle}my last");
        assert_eq!(own.own_words(), "my first\nmy last");
        let whole: serde_json::Value = serde_json::from_str(&own.stored_with_words()).unwrap();
        assert_eq!(whole["words"], "my first\nmy last");
    }

    /// Somebody else has ticked the box that this person had ticked in an earlier start, and this
    /// person has just cleared it again.
    #[test]
    fn drafts_from_different_versions_of_a_note_keep_what_they_go_over() {
        let (open, done) = ("- [ ] Tent", "- [x] Tent");
        let write = |over: &Note, title: &str, body: &str| {
            let mut own = Editing::new(over);
            own.text.title = title.into();
            own.text.body = body.into();
            own
        };
        let (first, second) = (note("Trip", open, 1), note("Trip", done, 2));
        // Nobody joins what began from different texts.
        let never = |_: &str, _: &str, _: &str| -> Option<String> { panic!("different versions") };
        let own = write(&second, "Trip", open).with(write(&first, "Trip", done), never);
        assert!(own.is_changed() && !own.stored().is_empty());
        let command = sent(own.next(&second));
        assert_eq!((command.revision, command.body.as_deref()), (2, Some(open)));

        // Only the older one changed the text, over one that is gone. Somebody has to see that.
        let left = write(&first, "Trip", "- [ ] Two tents");
        let own = write(&second, "Long trip", done).with(left, never);
        assert_eq!(own.text.title, "Long trip");
        assert_eq!(own.text.body, "- [ ] Two tents");
        assert!(own.earlier().is_none() && own.is_contested(&second));
        // Both did, so both are there.
        let left = write(&first, "Trip", "- [ ] Two tents");
        let own = write(&second, "Trip", "- [x] Three tents").with(left, never);
        assert_eq!(own.text.body, "- [x] Three tents");
        assert_eq!(own.earlier().unwrap().body, "- [ ] Two tents");
        assert_eq!(own.next(&second), Next::Contested);
        // The same version: the two are put together.
        let left = write(&first, "Trip", done);
        let theirs = |_: &str, _: &str, left: &str| Some(left.to_owned());
        let own = write(&first, "Long trip", open).with(left, theirs);
        assert_eq!(
            (own.text.title.as_str(), own.text.body.as_str()),
            ("Long trip", done)
        );
    }

    #[test]
    fn an_earlier_text_waits_for_a_choice() {
        let before = note("Room 10", "Bring a map", 1);
        let write = |title: &str, body: &str| {
            let mut own = Editing::new(&before);
            own.text.title = title.into();
            own.text.body = body.into();
            own
        };
        let mut own = write("Room 13", "Bring a map");
        own.keeps_beside(write("Room 12", "Bring a map\nand a rope"));
        own.keeps_beside(write("Room 14", "Bring a map"));
        let title = |own: &Editing| own.earlier().map(|text| text.title.clone());
        assert_eq!(title(&own).as_deref(), Some("Room 12"));
        assert_eq!(own.next(&before), Next::Contested);
        assert_eq!(own.own_words(), "Room 13\nRoom 12\nand a rope\nRoom 14");
        // Also after another start, and if what is written here is what everybody has.
        own.text.title = "Room 10".into();
        assert!(own.is_changed());
        for draft in [own.stored(), own.stored_with_words()] {
            assert_eq!(Editing::restored(&draft).as_ref(), Some(&own));
        }

        let mut this = own.clone();
        assert!(this.keep_this());
        assert_eq!(
            (title(&this).as_deref(), this.next(&before)),
            (Some("Room 14"), Next::Contested)
        );
        assert!(this.keep_this() && !this.keep_this());
        assert!(!this.is_changed());
        // The part that nobody changed there is as others have it now.
        let now = note("Room 10", "Bring a tent", 2);
        let mut other = write("Room 13", "Bring a map");
        other.keeps_beside(write("Room 12", "Bring a map"));
        assert!(other.take_earlier(Some(&now)) && !other.take_earlier(Some(&now)));
        let command = sent(other.next(&now));
        assert_eq!((command.revision, command.body), (2, None));
        assert_eq!(command.title.as_deref(), Some("Room 12"));
        assert_eq!(other.text.body, "Bring a tent");
    }

    /// Two starts after each other couldn't read at first what was there, and the same was typed in
    /// both.
    #[test]
    fn the_same_text_found_again_costs_nothing_that_is_behind_it() {
        let before = note("Trip", "Bring a map", 1);
        let write = |body: &str| {
            let mut own = Editing::new(&before);
            own.text.body = body.into();
            own
        };
        let all = |own: &Editing| {
            let (mut own, mut all) = (own.clone(), vec![]);
            loop {
                all.push(own.text.body.clone());
                if !own.take_earlier(None) {
                    return all;
                }
            }
        };
        let mut left = write("rope");
        left.finds(write("tent"));
        left.finds(write("boots"));
        let left = Editing::restored(&left.stored()).unwrap();
        assert_eq!(all(&left), ["rope", "tent", "boots"]);

        let mut own = write("rope");
        own.finds(left.clone());
        assert_eq!(all(&own), ["rope", "tent", "boots"]);
        assert_eq!(own.next(&before), Next::Contested);
        // None of them is there twice, however often the store says it.
        own.finds(left.clone());
        assert_eq!(all(&own), ["rope", "tent", "boots"]);
        let mut own = write("water");
        own.finds(write("tent"));
        own.finds(left);
        assert_eq!(all(&own), ["water", "tent", "rope", "boots"]);
        // With nothing behind it there is nothing to choose.
        let mut own = write("rope");
        own.finds(write("rope"));
        assert!(own.earlier().is_none());
    }

    #[test]
    fn whoever_takes_their_change_back_sees_what_others_wrote() {
        let mut own = Editing::new(&note("Trip", "Bring a map", 1));
        let now = note("Trip", "Bring a tent", 2);
        let types = |own: &mut Editing, body: &str| own.typed(Some(&now), |t| t.body = body.into());
        own.text.body = "Bring two maps".into();
        assert!(!own.follow(&now), "both changed it");
        assert!(!types(&mut own, "Bring three maps"));
        assert!(own.is_contested(&now));
        // Undone. Nothing is unsaved, and so nothing old may stand there.
        assert!(types(&mut own, "Bring a map"));
        assert_eq!(own, Editing::new(&now));
        // The next letter goes over theirs.
        assert!(!types(&mut own, "Bring a tent and a map"));
        let command = sent(own.next(&now));
        assert_eq!(command.body.as_deref(), Some("Bring a tent and a map"));
        // While a save is on its way, going back is a change.
        own.sends(&command);
        assert!(!types(&mut own, "Bring a tent"));
        assert!(own.is_changed());
        // Without the note there is nothing to follow.
        assert!(!own.typed(None, |text| text.title = "Autumn".into()));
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
    fn a_change_that_is_undone_during_its_save_is_saved_too() {
        let before = note("Trip", "a", 1);
        let mut own = Editing::new(&before);
        own.text.body = "b".into();
        let command = sent(own.next(&before));
        own.sends(&command);
        assert!(own.is_changed() && !own.is_newer());
        own.text.body = "a".into();
        // It is as it was before, and the server will have the other one.
        assert!(own.is_changed() && own.is_newer());
        let after = applied(&before, &command, 2);
        let kept = Editing::restored(&own.stored()).unwrap();
        // The app can end here, or hear of its own change before the answer.
        let mut heard = own.clone();
        assert!(!heard.follow(&after));
        own.saved(&command);
        for mut own in [own, heard, kept.clone()] {
            assert!(own.is_changed() && !own.is_contested(&after));
            let next = sent(own.next(&after));
            assert_eq!((next.revision, next.body.as_deref()), (2, Some("a")));
            own.sends(&next);
            own.saved(&next);
            assert!(!own.is_changed());
        }
        // It never got there, so there is nothing to do.
        let mut kept = kept;
        assert!(kept.is_unsure() && !kept.follow(&before));
        assert_eq!(kept.next(&before), Next::Nothing);
        kept.refused();
        assert!(!kept.is_changed());
        assert_eq!(kept.stored(), "");
        let mut own = Editing::new(&before);
        own.sends(&command);
        own.refused();
        assert!(!own.is_changed());
    }

    #[test]
    fn nobody_is_asked_about_their_own_save() {
        let before = note("Trip", "a", 1);
        let mut own = Editing::new(&before);
        own.text.body = "b".into();
        let command = sent(own.next(&before));
        own.sends(&command);
        own.text.body = "c".into();
        let after = applied(&before, &command, 2);
        assert!(!own.is_contested(&after) && !own.follow(&after));
        assert_eq!(sent(own.next(&after)).body.as_deref(), Some("c"));
        // The same after a restart, whether or not it got there.
        for now in [&before, &after] {
            let mut kept = own.clone();
            kept.base.body = "a".into();
            kept.sends(&command);
            let mut kept = Editing::restored(&kept.stored()).unwrap();
            assert!(!kept.is_contested(now) && !kept.follow(now));
            kept.refused();
            assert_eq!(sent(kept.next(now)).body.as_deref(), Some("c"));
        }
        // Somebody else was faster than the save, so that one is refused.
        let mut own = Editing::new(&before);
        own.text.body = "b".into();
        own.sends(&command);
        let theirs = note("Trip", "theirs", 2);
        assert!(!own.follow(&theirs) && own.is_contested(&theirs));
        own.text.body = "a".into();
        assert!(own.follow(&theirs) && !own.is_changed());
        assert_eq!(own.text.body, "theirs");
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
