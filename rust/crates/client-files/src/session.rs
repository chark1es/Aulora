//! An open editor: what was typed and isn't saved, what is on its way, and what to do when
//! somebody else was faster. For files, and for Google documents.
//!
//! Every step counts places as the one before it left them. So steps leave in order, one
//! batch at a time, and as soon as others' changes are in the document the client has to say
//! where its own steps are now. **Nothing typed is dropped here:** [`Session::unsaved`] has
//! all of it until the server says that it is saved.
use crate::trouble::{Trouble, again};
use aulora_api::{
    Failure, Id,
    documents::{Edits, SheetEdit},
    files::{Edit, EditGoogle, Edited, EditedGoogle, GoogleChange, Once, Review},
};
use serde::{Deserialize, Serialize};

/// The server takes no more at once.
const STEPS: usize = 100;

macro_rules! steps {
    ($edits:expr, $steps:ident => $do:expr) => {
        match $edits {
            Edits::Word($steps) => $do,
            Edits::Workbook($steps) => $do,
            Edits::Deck($steps) => $do,
            Edits::Pdf($steps) => $do,
            Edits::Picture($steps) => $do,
            Edits::Text($steps) => $do,
            Edits::Grid($steps) => $do,
        }
    };
}

fn count(edits: &Edits) -> usize {
    steps!(edits, steps => steps.len())
}

/// A cell and the format that its number is meant in, whichever comes first. `20` alone would be
/// another amount: dollars where somebody has typed euros.
fn belong(one: &SheetEdit, next: &SheetEdit) -> bool {
    match (one, next) {
        (
            SheetEdit::Set { sheet, cell, .. },
            SheetEdit::FormatCells {
                sheet: other,
                range,
                format,
            },
        )
        | (
            SheetEdit::FormatCells {
                sheet: other,
                range,
                format,
            },
            SheetEdit::Set { sheet, cell, .. },
        ) => format.number.is_some() && sheet == other && cell == range,
        _ => false,
    }
}

/// How many steps leave together: as many as the server takes, but nothing that only means
/// something with the next one goes without it.
fn batch(edits: &Edits) -> usize {
    let most = count(edits).min(STEPS);
    let Edits::Workbook(steps) = edits else {
        return most;
    };
    let is_whole = |at: &usize| match steps.get(*at) {
        Some(next) => !belong(&steps[at - 1], next),
        None => true,
    };
    // Somebody who goes back and forth in one cell for so long gives each amount its format after it.
    let after = |at: &usize| matches!(steps[at - 1], SheetEdit::FormatCells { .. });
    let mut cuts = (1..=most).rev();
    let found = cuts.clone().find(is_whole).or_else(|| cuts.find(after));
    found.unwrap_or(most)
}

/// Takes the first steps away, as many as one batch may have.
fn first(edits: &mut Edits) -> Edits {
    let most = batch(edits);
    macro_rules! cut {
        ($($kind:ident),*) => {
            match edits {
                $(Edits::$kind(steps) => {
                    let rest = steps.split_off(most);
                    Edits::$kind(std::mem::replace(steps, rest))
                })*
            }
        };
    }
    cut!(Word, Workbook, Deck, Pdf, Picture, Text, Grid)
}

/// A version of this person's own is saved beside the current one, and there is more of it. That goes
/// into the same version. It isn't given up with the answer to the question which of the two stays.
fn follow_beside(draft: &mut Draft) {
    if matches!(draft.stop, Some(Stop::Conflict(_))) {
        (draft.stop, draft.beside) = (None, true);
    }
}

/// Puts `next` behind. False if it is of something else.
fn append(all: &mut Edits, next: Edits) -> bool {
    macro_rules! join {
        ($($kind:ident),*) => {
            match (all, next) {
                $((Edits::$kind(all), Edits::$kind(next)) => all.extend(next),)*
                _ => return false,
            }
        };
    }
    join!(Word, Workbook, Deck, Pdf, Picture, Text, Grid);
    true
}

/// What is edited, and the version that the first unsaved step counts places in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    File {
        file: Id,
        base: i64,
    },
    Google {
        google: Id,
        revision: String,
        /// Of a Google Doc.
        tab: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Batch {
    save: Id,
    /// Taken over from the connection as it leaves.
    epoch: Option<i64>,
    edits: Edits,
    beside: bool,
}

/// All that a client keeps to go on after a restart. It holds what was typed, so it belongs
/// into the sealed store and nowhere else.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Draft {
    target: Target,
    /// It can be saved already.
    sent: Option<Batch>,
    waiting: Option<Edits>,
    /// Why nothing leaves. Without it, a restart would send what somebody has to look at first.
    #[serde(default)]
    stop: Option<Stop>,
    /// The next batch is saved over the version that it was made for.
    #[serde(default)]
    beside: bool,
    /// See [`Session::whole`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whole: Option<String>,
}

impl Draft {
    pub fn target(&self) -> &Target {
        &self.target
    }
}

#[derive(Clone, Debug)]
pub enum Request {
    File(Edit),
    Google(EditGoogle),
}

/// The word for the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Saved,
    Unsaved,
    Saving,
    /// No connection, or the server can't right now. It goes on at this time.
    Waiting(u64),
    SignIn,
    /// It needs the client or the person. See [`Session::stop`].
    Stopped,
}

/// Why nothing leaves until [`Session::resume`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Stop {
    /// It is saved, and others' changes are in the document too. Read it at
    /// [`Session::target`] again, and say where the unsaved steps are now. `review` lists what
    /// reads differently than it should: show it with what the person wanted.
    Read { review: Vec<Review> },
    /// Nothing was saved: others have changed the same thing. Show the document as it is now
    /// beside what was typed. For a file, `head` is its version now, and
    /// [`Session::beside`] saves over the old one.
    Moved { head: Option<i64>, why: String },
    /// It is saved beside the current version, and somebody has to decide between the two.
    Conflict(i64),
    /// Google never said whether it has the last batch. Show the document beside what was
    /// typed, and let the person decide.
    Unsure,
    /// It can't be done, and why. What was typed is still there.
    Refused(String),
    /// They can't use the file any more. Close it, and offer to copy what they typed.
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Keep the draft. If nothing is left in it, delete it.
    Saved {
        /// Charts in the file show old numbers until Excel opens it.
        stale_charts: bool,
    },
    Later(u64),
    SignIn,
    Stopped,
}

#[derive(Clone, Debug)]
pub struct Session {
    draft: Draft,
    away: bool,
    held: bool,
    tries: u32,
    not_before: u64,
}

impl Session {
    pub fn new(target: Target) -> Self {
        Self::restore(Draft {
            target,
            sent: None,
            waiting: None,
            stop: None,
            beside: false,
            whole: None,
        })
    }

    /// Goes on after a restart. What had left before is sent again under the same ID, and what
    /// had stopped still waits for somebody.
    pub fn restore(mut draft: Draft) -> Self {
        if draft.waiting.is_some() {
            follow_beside(&mut draft);
        }
        Self {
            draft,
            away: false,
            held: false,
            tries: 0,
            not_before: 0,
        }
    }

    pub fn target(&self) -> &Target {
        &self.draft.target
    }

    /// Write it down after each [`push`](Self::push), before each request leaves, and after
    /// each answer. `None` if there is nothing unsaved, and nothing that somebody has to see.
    pub fn draft(&self) -> Option<&Draft> {
        let seen = !matches!(&self.draft.stop, Some(Stop::Read { review }) if !review.is_empty());
        let empty = self.draft.sent.is_none() && self.draft.waiting.is_none() && seen;
        (!empty).then_some(&self.draft)
    }

    pub fn stop(&self) -> Option<&Stop> {
        self.draft.stop.as_ref()
    }

    /// All of the person's text as they wrote it, with every step in it, saved or not. It is kept
    /// with the draft and by itself: the steps alone say nothing once somebody else's version is
    /// on screen. It stays until everything is saved, or until [`resume`](Self::resume) gives it
    /// up. Only whoever has the text can know it, so nothing if nobody has said it.
    pub fn whole(&self) -> Option<&str> {
        self.draft.whole.as_deref()
    }

    /// Say it after each [`push`](Self::push) and [`resume`](Self::resume).
    pub fn set_whole(&mut self, whole: Option<String>) {
        self.draft.whole = whole;
    }

    pub fn state(&self) -> State {
        if self.draft.stop.is_some() {
            State::Stopped
        } else if self.away {
            State::Saving
        } else if self.draft().is_none() {
            State::Saved
        } else if self.held {
            State::SignIn
        } else if self.not_before > 0 {
            State::Waiting(self.not_before)
        } else {
            State::Unsaved
        }
    }

    /// Everything typed that isn't known to be saved, in order.
    pub fn unsaved(&self) -> Option<Edits> {
        let mut all = self.draft.sent.as_ref().map(|batch| batch.edits.clone());
        if let Some(waiting) = self.draft.waiting.clone() {
            match &mut all {
                Some(all) => {
                    append(all, waiting);
                }
                None => all = Some(waiting),
            }
        }
        all
    }

    /// What has left and isn't answered, or leaves again as it is.
    pub fn sent(&self) -> Option<&Edits> {
        self.draft.sent.as_ref().map(|batch| &batch.edits)
    }

    /// A Google document reads in this version as it did, but for what was saved from here. So what
    /// waits belongs to it from now on, also after a [`Stop::Read`] or a [`Stop::Moved`]. False if
    /// something has left already: that has to stay the same.
    pub fn belongs_to(&mut self, version: String) -> bool {
        let may = match &self.draft.stop {
            None | Some(Stop::Moved { .. }) => true,
            Some(Stop::Read { review }) => review.is_empty(),
            Some(_) => false,
        };
        let Target::Google { revision, .. } = &mut self.draft.target else {
            return false;
        };
        if !may || self.draft.sent.is_some() {
            return false;
        }
        *revision = version;
        self.draft.stop = None;
        (self.tries, self.not_before) = (0, 0);
        true
    }

    /// What waits can't go out before somebody has looked at it, and why.
    pub fn ask(&mut self, why: String) {
        if self.draft.stop.is_none() && self.draft.sent.is_none() {
            self.draft.stop = Some(Stop::Moved { head: None, why });
        }
    }

    /// Somebody typed. False if these are steps for another kind of file, which is a mistake
    /// of the client's.
    pub fn push(&mut self, edits: Edits) -> bool {
        if count(&edits) == 0 {
            return true;
        }
        let kind = |own: &Edits| std::mem::discriminant(own) == std::mem::discriminant(&edits);
        if !self
            .draft
            .sent
            .as_ref()
            .is_none_or(|batch| kind(&batch.edits))
        {
            return false;
        }
        let fits = match &mut self.draft.waiting {
            Some(all) => append(all, edits),
            None => {
                self.draft.waiting = Some(edits);
                true
            }
        };
        if fits {
            follow_beside(&mut self.draft);
        }
        fits
    }

    fn waits(&self, now: u64) -> bool {
        self.draft.stop.is_some() || self.away || self.held || now < self.not_before
    }

    /// Fixes what will leave: `new` makes an ID for a new batch, and `epoch` is that of the
    /// connection. True if the draft is another now. **Write it down then, and call
    /// [`leave`](Self::leave) only once that is on the disk.** Otherwise nobody knows after a
    /// restart what the server may have already.
    pub fn begin(&mut self, new: impl FnOnce() -> Id, epoch: i64, now: u64) -> bool {
        if self.waits(now) {
            return false;
        }
        if self.draft.sent.is_none() {
            let Some(waiting) = &mut self.draft.waiting else {
                return false;
            };
            let edits = first(waiting);
            if count(waiting) == 0 {
                self.draft.waiting = None;
            }
            self.draft.sent = Some(Batch {
                save: new(),
                epoch: None,
                edits,
                beside: std::mem::take(&mut self.draft.beside),
            });
        }
        let Some(batch) = &mut self.draft.sent else {
            return false;
        };
        let new = batch.epoch.is_none();
        batch.epoch.get_or_insert(epoch);
        new
    }

    /// Both at once, for a client that keeps nothing.
    pub fn next(&mut self, new: impl FnOnce() -> Id, epoch: i64, now: u64) -> Option<Request> {
        self.begin(new, epoch, now);
        self.leave(now)
    }

    /// The request, if one leaves now.
    pub fn leave(&mut self, now: u64) -> Option<Request> {
        if self.waits(now) {
            return None;
        }
        let batch = self.draft.sent.as_ref()?;
        let once = Once {
            save: batch.save.clone(),
            epoch: batch.epoch?,
        };
        let edits = batch.edits.clone();
        self.away = true;
        Some(match &self.draft.target {
            Target::File { file, base } => Request::File(Edit {
                file: file.clone(),
                once,
                base: *base,
                edits,
                beside: batch.beside,
            }),
            Target::Google {
                google,
                revision,
                tab,
            } => Request::Google(EditGoogle {
                google: google.clone(),
                once,
                revision: Some(revision.clone()),
                change: GoogleChange::Edit {
                    tab: tab.clone(),
                    edits,
                },
            }),
        })
    }

    /// The batch is saved. What follows it counts places from there.
    fn landed(&mut self) {
        self.draft.sent = None;
        (self.away, self.tries, self.not_before) = (false, 0, 0);
    }

    fn stopped(&mut self, stop: Stop) -> Effect {
        self.away = false;
        self.draft.stop = Some(stop);
        Effect::Stopped
    }

    /// Nothing of the batch was done: it is as if it had never left.
    fn back(&mut self) {
        if let Some(mut batch) = self.draft.sent.take() {
            if let Some(waiting) = self.draft.waiting.take() {
                append(&mut batch.edits, waiting);
            }
            self.draft.waiting = Some(batch.edits);
        }
    }

    /// The answer to a [`Request::File`], or `Err(None)` if there was none.
    pub fn answered(&mut self, answer: Result<Edited, Option<&Failure>>, now: u64) -> Effect {
        match answer {
            Ok(Edited::Saved {
                saved,
                merged,
                stale_charts,
            }) => {
                self.landed();
                if let Target::File { base, .. } = &mut self.draft.target {
                    *base = saved.revision;
                }
                match saved.conflict {
                    // Only the first part of it is there. The rest belongs into the same version,
                    // and nobody has to decide before all of it is.
                    Some(_) if self.draft.waiting.is_some() => {
                        self.draft.beside = true;
                        Effect::Later(now)
                    }
                    Some(conflict) => self.stopped(Stop::Conflict(conflict)),
                    None if merged => self.stopped(Stop::Read { review: Vec::new() }),
                    None => Effect::Saved { stale_charts },
                }
            }
            Ok(Edited::Moved { head, why }) => {
                self.back();
                let head = Some(head);
                self.stopped(Stop::Moved { head, why })
            }
            Err(failure) => self.failed(Trouble::of(failure), now),
        }
    }

    /// The answer to a [`Request::Google`].
    pub fn answered_google(
        &mut self,
        answer: Result<EditedGoogle, Option<&Failure>>,
        now: u64,
    ) -> Effect {
        match answer {
            Ok(EditedGoogle::Saved {
                revision: known,
                merged,
                review,
                checked,
            }) => {
                self.landed();
                // Without a revision nobody knows what the next step would count places in. Nor does
                // anybody if nobody has compared what stands there now.
                let read = merged || !checked || known.is_none() || !review.is_empty();
                if let (Target::Google { revision, .. }, Some(known)) =
                    (&mut self.draft.target, known)
                {
                    *revision = known;
                }
                if read {
                    self.stopped(Stop::Read { review })
                } else {
                    Effect::Saved {
                        stale_charts: false,
                    }
                }
            }
            Ok(EditedGoogle::Moved { why, .. }) => {
                self.back();
                self.stopped(Stop::Moved { head: None, why })
            }
            Ok(EditedGoogle::Unsure { .. }) => {
                // It isn't sent again by itself, and what was typed stays to be looked at. The
                // batch keeps its ID: it can be in the document.
                self.stopped(Stop::Unsure)
            }
            Err(failure) => self.failed(Trouble::of(failure), now),
        }
    }

    fn failed(&mut self, trouble: Trouble, now: u64) -> Effect {
        self.away = false;
        match trouble {
            Trouble::Later(said) => {
                self.tries += 1;
                self.not_before = again(self.tries, said, now);
                Effect::Later(self.not_before)
            }
            Trouble::Epoch => {
                if let Some(batch) = &mut self.draft.sent {
                    batch.epoch = None;
                }
                Effect::Later(now)
            }
            Trouble::SignIn => {
                self.held = true;
                Effect::SignIn
            }
            Trouble::Gone => self.stopped(Stop::Gone),
            Trouble::Moved(why) | Trouble::Refused(why) => {
                self.back();
                self.stopped(Stop::Refused(why))
            }
        }
    }

    /// After a [`Stop`]: the version that was read, and the unsaved steps with the places that
    /// they have in it. `None` gives them up, which only the person may say. A file that is
    /// gone stays so.
    pub fn resume(&mut self, target: Target, unsaved: Option<Edits>) {
        if self.draft.stop == Some(Stop::Gone) {
            return;
        }
        self.draft = Draft {
            target,
            sent: None,
            waiting: unsaved.filter(|edits| count(edits) > 0),
            stop: None,
            beside: false,
            whole: None,
        };
        (self.tries, self.not_before) = (0, 0);
    }

    /// After [`Stop::Moved`] of a file: saves over the version that the steps were made for.
    /// Both versions then wait for a decision. False if that isn't possible now.
    pub fn beside(&mut self) -> bool {
        let moved = matches!(self.draft.stop, Some(Stop::Moved { .. }));
        if !moved || !matches!(self.draft.target, Target::File { .. }) {
            return false;
        }
        (self.draft.stop, self.draft.beside) = (None, true);
        true
    }

    /// After [`Stop::Gone`], if it turns out that they can still read the file. Then only
    /// changing it has ended, and what they typed stays.
    pub fn is_there(&mut self, why: String) {
        if self.draft.stop == Some(Stop::Gone) {
            self.back();
            self.draft.stop = Some(Stop::Refused(why));
        }
    }

    /// After signing in, and as soon as there is a connection again.
    pub fn go_on(&mut self) {
        (self.held, self.not_before) = (false, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trouble::failure;
    use aulora_api::{
        Code,
        documents::{CellContent, CellFormat, TextEdit},
        files::Saved,
    };

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn typed(words: &[&str]) -> Edits {
        let step = |new: &&str| TextEdit {
            start: 0,
            end: 0,
            seen: String::new(),
            new: (*new).into(),
        };
        Edits::Text(words.iter().map(step).collect())
    }

    fn words(edits: Option<Edits>) -> Vec<String> {
        match edits {
            Some(Edits::Text(steps)) => steps.into_iter().map(|step| step.new).collect(),
            None => Vec::new(),
            other => panic!("{other:?}"),
        }
    }

    fn file(base: i64) -> Target {
        Target::File {
            file: id("f"),
            base,
        }
    }

    fn session(words: &[&str]) -> Session {
        let mut session = Session::new(file(1));
        assert!(session.push(typed(words)));
        session
    }

    #[test]
    fn what_waits_goes_on_from_a_version_that_reads_the_same() {
        let google = |revision: &str| Target::Google {
            google: id("g"),
            revision: revision.into(),
            tab: None,
        };
        let mut session = Session::new(google("r1"));
        assert!(session.push(typed(&["a"])));
        assert!(session.sent().is_none() && session.belongs_to("r2".into()));
        // What has left stays as it is, whatever is read meanwhile.
        assert!(session.next(|| id("s1"), 1, 0).is_some());
        assert!(session.push(typed(&["b"])) && !session.belongs_to("r3".into()));
        assert_eq!(session.target(), &google("r2"));
        let moved = EditedGoogle::Moved {
            revision: None,
            why: "why".into(),
        };
        session.answered_google(Ok(moved), 0);
        assert!(session.stop().is_some() && session.belongs_to("r3".into()));
        assert_eq!(session.state(), State::Unsaved);
        assert_eq!(session.target(), &google("r3"));
        assert_eq!(words(session.unsaved()), ["a", "b"]);
        // Somebody has to look, and nothing leaves before that.
        session.ask("why".into());
        assert_eq!(session.state(), State::Stopped);
        assert!(session.next(|| id("s2"), 1, 0).is_none());
        assert_eq!(words(session.unsaved()), ["a", "b"]);
    }

    /// What leaves: ID, epoch, base, words, and whether it goes beside.
    type Left = (String, i64, i64, Vec<String>, bool);

    fn left(session: &mut Session, save: &str, epoch: i64, now: u64) -> Option<Left> {
        match session.next(|| id(save), epoch, now)? {
            Request::File(edit) => Some((
                edit.once.save.to_string(),
                edit.once.epoch,
                edit.base,
                words(Some(edit.edits)),
                edit.beside,
            )),
            other => panic!("{other:?}"),
        }
    }

    fn saved(revision: i64, merged: bool, conflict: Option<i64>) -> Edited {
        Edited::Saved {
            saved: Saved {
                revision,
                head: revision,
                conflict,
                fork: None,
            },
            merged,
            stale_charts: false,
        }
    }

    const FINE: Effect = Effect::Saved {
        stale_charts: false,
    };

    #[test]
    fn what_is_typed_during_a_save_leaves_after_it() {
        let mut session = session(&["a"]);
        assert_eq!(session.state(), State::Unsaved);
        let first = left(&mut session, "s1", 5, 0).unwrap();
        assert_eq!(first, ("s1".into(), 5, 1, vec!["a".into()], false));
        session.push(typed(&["b"]));
        assert_eq!(session.state(), State::Saving);
        assert!(left(&mut session, "s2", 5, 0).is_none(), "one at a time");
        assert_eq!(words(session.unsaved()), ["a", "b"]);
        assert_eq!(session.answered(Ok(saved(2, false, None)), 0), FINE);
        let second = left(&mut session, "s2", 5, 0).unwrap();
        assert_eq!(second, ("s2".into(), 5, 2, vec!["b".into()], false));
        session.answered(Ok(saved(3, false, None)), 0);
        assert_eq!(
            (session.state(), session.target()),
            (State::Saved, &file(3))
        );
        assert!(session.draft().is_none() && session.unsaved().is_none());
    }

    #[test]
    fn a_lost_answer_costs_nothing_that_was_typed_and_doubles_nothing() {
        let mut old = session(&["a"]);
        left(&mut old, "s1", 5, 0);
        old.push(typed(&["b"]));
        assert_eq!(old.answered(Err(None), 0), Effect::Later(1000));
        assert_eq!(old.state(), State::Waiting(1000));
        assert!(left(&mut old, "s2", 6, 999).is_none());
        // The same batch under the same ID, also after a restart, and "b" isn't in it.
        let text = serde_json::to_string(old.draft().unwrap()).unwrap();
        let mut new = Session::restore(serde_json::from_str(&text).unwrap());
        for session in [&mut old, &mut new] {
            let again = left(session, "s2", 6, 1000).unwrap();
            assert_eq!(again, ("s1".into(), 5, 1, vec!["a".into()], false));
            assert_eq!(words(session.unsaved()), ["a", "b"]);
        }
        // An epoch that has ended says that it never got there.
        let ended = failure(Code::Expired);
        assert_eq!(new.answered(Err(Some(&ended)), 9), Effect::Later(9));
        assert_eq!(left(&mut new, "s2", 7, 1000).unwrap().1, 7);
    }

    #[test]
    fn many_steps_leave_in_batches_that_the_server_takes() {
        let many: Vec<String> = (0..250).map(|n| n.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut session = session(&many);
        let mut all = Vec::new();
        for (save, count) in [("s1", 100), ("s2", 100), ("s3", 50)] {
            let batch = left(&mut session, save, 1, 0).unwrap();
            assert_eq!(batch.3.len(), count);
            all.extend(batch.3);
            session.answered(Ok(saved(2, false, None)), 0);
        }
        assert_eq!(all, many);
        assert_eq!(session.state(), State::Saved);
    }

    /// `20` for a cell that shows dollars, and the euros that it was typed in. The server takes 100
    /// steps, and between two batches somebody else can be faster, or the app ends.
    #[test]
    fn an_amount_never_leaves_without_its_currency() {
        let set = |cell: &str| SheetEdit::Set {
            sheet: "Costs".into(),
            cell: cell.into(),
            seen: CellContent::Empty,
            content: CellContent::Number(20.),
            number: None,
        };
        let euros = |cell: &str| SheetEdit::FormatCells {
            sheet: "Costs".into(),
            range: cell.into(),
            format: CellFormat {
                number: Some("\"€\"0".into()),
                ..CellFormat::default()
            },
        };
        for pair in [[set("B1"), euros("B1")], [euros("B1"), set("B1")]] {
            for (before, expected) in [(98, [100, 1]), (99, [99, 3]), (100, [100, 3])] {
                let mut steps: Vec<_> =
                    (0..before).map(|at| set(&format!("A{}", at + 1))).collect();
                steps.extend(pair.clone());
                steps.push(set("C1"));
                let mut session = Session::new(file(1));
                assert!(session.push(Edits::Workbook(steps.clone())));
                let mut all = Vec::new();
                for (save, count) in [("s1", expected[0]), ("s2", expected[1])] {
                    let Some(Request::File(edit)) = session.next(|| id(save), 1, 0) else {
                        panic!("nothing leaves");
                    };
                    let Edits::Workbook(batch) = edit.edits else {
                        panic!("another kind");
                    };
                    assert_eq!(batch.len(), count, "{before}");
                    all.extend(batch);
                    session.answered(Ok(saved(2, false, None)), 0);
                }
                assert_eq!((all, session.state()), (steps, State::Saved));
            }
        }
        // More than one batch of one cell is still sent, each amount with its format.
        let steps = |first: Vec<SheetEdit>| {
            let more = (0..90).flat_map(|_| [set("B1"), euros("B1")]);
            Edits::Workbook(first.into_iter().chain(more).collect())
        };
        assert_eq!(batch(&steps(Vec::new())), 100);
        assert_eq!(batch(&steps(vec![euros("B1")])), 99);
    }

    #[test]
    fn after_a_merge_the_client_says_where_its_steps_are() {
        let mut session = session(&["a"]);
        left(&mut session, "s1", 1, 0);
        session.push(typed(&["b"]));
        let effect = session.answered(Ok(saved(4, true, None)), 0);
        assert_eq!((effect, session.state()), (Effect::Stopped, State::Stopped));
        assert_eq!(session.stop(), Some(&Stop::Read { review: vec![] }));
        assert!(left(&mut session, "s2", 1, 0).is_none());
        // Typing goes on meanwhile.
        session.push(typed(&["c"]));
        assert_eq!(words(session.unsaved()), ["b", "c"]);
        assert_eq!(session.target(), &file(4));
        session.resume(file(4), Some(typed(&["b, moved", "c"])));
        let next = left(&mut session, "s2", 1, 0).unwrap();
        assert_eq!((next.2, next.3), (4, vec!["b, moved".into(), "c".into()]));
    }

    #[test]
    fn whoever_was_too_late_chooses() {
        let moved = || Edited::Moved {
            head: 9,
            why: "it changed".into(),
        };
        let mut session = session(&["a"]);
        assert!(!session.beside(), "nothing has moved yet");
        left(&mut session, "s1", 1, 0);
        session.push(typed(&["b"]));
        session.answered(Ok(moved()), 0);
        let stop = Stop::Moved {
            head: Some(9),
            why: "it changed".into(),
        };
        assert_eq!(session.stop(), Some(&stop));
        assert_eq!(words(session.unsaved()), ["a", "b"]);
        // Over the old version, under a new ID.
        assert!(session.beside());
        let next = left(&mut session, "s2", 1, 0).unwrap();
        assert_eq!(
            next,
            ("s2".into(), 1, 1, vec!["a".into(), "b".into()], true)
        );
        session.answered(Ok(saved(10, false, Some(3))), 0);
        assert_eq!(session.stop(), Some(&Stop::Conflict(3)));
        assert!(session.unsaved().is_none());
        // Or in the new one.
        session.resume(file(9), Some(typed(&["a"])));
        assert!(!left(&mut session, "s3", 1, 0).unwrap().4);
    }

    #[test]
    fn what_is_typed_after_a_save_beside_goes_into_the_same_version() {
        let moved = || Edited::Moved {
            head: 9,
            why: "it changed".into(),
        };
        // More than one batch, and some that is typed while the first one is on its way.
        let many: Vec<String> = (0..150).map(|n| n.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut session = session(&many);
        left(&mut session, "s1", 1, 0);
        session.answered(Ok(moved()), 0);
        assert!(session.beside());
        let first = left(&mut session, "s2", 1, 0).unwrap();
        assert_eq!((first.2, first.3.len(), first.4), (1, 100, true));
        session.push(typed(&["later"]));
        let effect = session.answered(Ok(saved(10, false, Some(3))), 7);
        assert_eq!((effect, session.stop()), (Effect::Later(7), None));
        // Also if the app ends right here.
        let mut session = restarted(&session);
        assert_eq!(words(session.unsaved()).len(), 51);
        let second = left(&mut session, "s3", 1, 7).unwrap();
        assert_eq!((second.2, second.3.len(), second.4), (10, 51, true));
        assert_eq!(second.3.last().unwrap(), "later");
        session.answered(Ok(saved(11, false, Some(3))), 7);
        assert_eq!(session.stop(), Some(&Stop::Conflict(3)));
        assert!(session.unsaved().is_none());

        // Somebody goes on typing in it before they have seen that.
        session.push(typed(&["last"]));
        assert_eq!((session.stop(), session.state()), (None, State::Unsaved));
        let third = left(&mut session, "s4", 1, 7).unwrap();
        assert_eq!(third.2, 11);
        assert_eq!((third.3, third.4), (vec!["last".to_owned()], true));
        session.answered(Ok(saved(12, false, Some(3))), 7);
        assert_eq!(session.stop(), Some(&Stop::Conflict(3)));
    }

    #[test]
    fn the_whole_text_stays_with_the_draft_until_it_is_given_up() {
        let mut session = session(&["a"]);
        session.set_whole(Some("all of it".into()));
        left(&mut session, "s1", 1, 0);
        session.push(typed(&["b"]));
        session.answered(Ok(saved(2, false, None)), 0);
        assert_eq!(session.whole(), Some("all of it"));
        assert_eq!(restarted(&session).whole(), Some("all of it"));
        session.resume(file(3), None);
        assert_eq!(session.whole(), None);
    }

    #[test]
    fn a_refusal_keeps_what_was_typed_and_lost_access_ends_it() {
        let mut session = session(&["a"]);
        left(&mut session, "s1", 1, 0);
        session.answered(Err(Some(&failure(Code::Invalid))), 0);
        assert_eq!(session.stop(), Some(&Stop::Refused("why".into())));
        assert_eq!(words(session.unsaved()), ["a"]);
        session.resume(file(1), Some(typed(&["b"])));
        left(&mut session, "s2", 1, 0);
        session.answered(Err(Some(&failure(Code::NotFound))), 0);
        assert_eq!(session.stop(), Some(&Stop::Gone));
        // To be copied, and never to be sent.
        assert_eq!(words(session.unsaved()), ["b"]);
        session.resume(file(1), Some(typed(&["b"])));
        assert!(left(&mut session, "s3", 1, 0).is_none());
    }

    #[test]
    fn a_session_waits_for_a_sign_in() {
        let mut session = session(&["a"]);
        left(&mut session, "s1", 1, 0);
        let out = failure(Code::SignInRequired);
        assert_eq!(session.answered(Err(Some(&out)), 0), Effect::SignIn);
        assert_eq!(session.state(), State::SignIn);
        session.go_on();
        assert_eq!(left(&mut session, "s2", 1, 0).unwrap().0, "s1");
    }

    #[test]
    fn steps_of_another_kind_are_a_mistake() {
        let mut session = session(&["a"]);
        assert!(!session.push(Edits::Grid(vec![
            aulora_api::documents::GridEdit::RemoveRow { row: 0 }
        ])));
        assert!(
            session.push(Edits::Grid(Vec::new())),
            "nothing at all is fine"
        );
        assert_eq!(words(session.unsaved()), ["a"]);
    }

    #[test]
    fn a_google_document_is_read_again_when_others_wrote() {
        let google = |revision: &str| Target::Google {
            google: id("g"),
            revision: revision.into(),
            tab: Some("t.0".into()),
        };
        let done = |revision: Option<&str>, merged| EditedGoogle::Saved {
            revision: revision.map(str::to_owned),
            merged,
            checked: revision != Some("unseen"),
            review: Vec::new(),
        };
        let mut session = Session::new(google("r1"));
        let send = |session: &mut Session, save: &str| {
            session.push(typed(&["a"]));
            match session.next(|| id(save), 1, 0) {
                Some(Request::Google(edit)) => edit.revision.unwrap(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(send(&mut session, "s1"), "r1");
        assert_eq!(
            session.answered_google(Ok(done(Some("r2"), false)), 0),
            FINE
        );
        assert_eq!(send(&mut session, "s2"), "r2");
        let effect = session.answered_google(Ok(done(Some("r3"), true)), 0);
        assert_eq!((effect, session.target()), (Effect::Stopped, &google("r3")));
        session.resume(google("r3"), None);
        // Saved, and nobody could read what it came to.
        send(&mut session, "s3");
        let effect = session.answered_google(Ok(done(None, false)), 0);
        assert_eq!(effect, Effect::Stopped);
        session.resume(google("r4"), None);
        // Nor could anybody compare it.
        send(&mut session, "s3b");
        let effect = session.answered_google(Ok(done(Some("unseen"), false)), 0);
        assert_eq!(effect, Effect::Stopped);
        session.resume(google("r4"), None);
        // Nobody knows. It isn't sent again, and it isn't forgotten.
        send(&mut session, "s4");
        let unsure = EditedGoogle::Unsure {
            revision: "r5".into(),
        };
        session.answered_google(Ok(unsure), 0);
        assert_eq!(session.stop(), Some(&Stop::Unsure));
        assert_eq!(words(session.unsaved()), ["a"]);
        assert!(session.next(|| id("s5"), 1, 0).is_none());
        assert!(
            !session.beside(),
            "only a file has versions beside each other"
        );
    }

    fn restarted(old: &Session) -> Session {
        let text = serde_json::to_string(old.draft().unwrap()).unwrap();
        Session::restore(serde_json::from_str(&text).unwrap())
    }

    /// A Google Doc with one step that is on its way.
    fn google(word: &str) -> Session {
        let mut session = Session::new(Target::Google {
            google: id("g"),
            revision: "r1".into(),
            tab: None,
        });
        session.push(typed(&[word]));
        session.next(|| id("s1"), 1, 0).unwrap();
        session
    }

    #[test]
    fn nothing_leaves_before_its_id_could_be_written_down() {
        let mut session = session(&["a"]);
        assert!(session.leave(0).is_none(), "it has no ID yet");
        assert!(session.begin(|| id("s1"), 5, 0));
        assert!(!session.begin(|| id("s2"), 6, 0), "it is fixed now");
        // The app ends right here. The same ID leaves after it.
        let mut new = restarted(&session);
        let first = left(&mut new, "s3", 7, 0).unwrap();
        assert_eq!((first.0.as_str(), first.1), ("s1", 5));
    }

    #[test]
    fn what_nobody_knows_is_not_sent_again_after_a_restart() {
        let mut old = google("a");
        let unsure = EditedGoogle::Unsure {
            revision: "r2".into(),
        };
        old.answered_google(Ok(unsure), 0);
        let mut new = restarted(&old);
        assert_eq!(new.stop(), Some(&Stop::Unsure));
        assert!(new.next(|| id("s2"), 2, 0).is_none());
        assert_eq!(words(new.unsaved()), ["a"]);
        assert_eq!(new.draft.sent.as_ref().map(|it| &it.save), Some(&id("s1")));
    }

    #[test]
    fn what_others_wrote_over_it_stays_until_somebody_has_seen_it() {
        let mut old = google("a");
        let review = vec![Review {
            yours: "a".into(),
            at: None,
            now: Some("b".into()),
            cell: None,
        }];
        let saved = EditedGoogle::Saved {
            revision: Some("r2".into()),
            merged: true,
            checked: true,
            review: review.clone(),
        };
        old.answered_google(Ok(saved), 0);
        assert!(old.unsaved().is_none());
        let mut new = restarted(&old);
        assert_eq!(new.stop(), Some(&Stop::Read { review }));
        let target = new.target().clone();
        new.resume(target, None);
        assert!(new.draft().is_none());
    }

    #[test]
    fn whoever_only_lost_the_right_to_change_keeps_what_they_typed() {
        let mut session = session(&["a"]);
        left(&mut session, "s1", 1, 0);
        session.answered(Err(Some(&failure(Code::NotFound))), 0);
        session.is_there("read only".into());
        assert_eq!(session.stop(), Some(&Stop::Refused("read only".into())));
        assert_eq!(words(restarted(&session).unsaved()), ["a"]);
    }
}
