//! Texts that someone writes over something that others can change meanwhile. What was typed
//! stays until the server has it, or the person throws it away.

use std::collections::BTreeMap;

use aulora_client_board::Writing;
use aulora_client_chat::merge::{both, joined};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{BoardSpot, Spot};

/// How long someone has to stop typing before it is written down.
const PAUSE: u64 = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormState {
    /// Nobody has it but this device.
    Writing,
    /// It is on its way. More can be typed.
    Saving,
    /// Somebody else has changed the same text meanwhile. Show theirs beside it, and offer
    /// `replace` and `discard`.
    Contested,
    /// An earlier start left another text here, and the two exclude each other. Show the first of
    /// [`Form::earlier`] beside it. `replace` saves this one instead, and `discard` goes on with the
    /// earlier one. Nothing is sent before that.
    Earlier,
    /// It wasn't saved, for this reason.
    Refused(String),
    /// The app ended while it was on its way, so nobody knows. Say so, and offer to send it.
    Unsure,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub writing: Writing,
    pub state: FormState,
    /// What earlier starts left here and nobody has decided about.
    pub earlier: Vec<Writing>,
}

impl Form {
    /// Whether it can't be sent now: it is on its way, or somebody has to decide first.
    pub(crate) fn waits(&self) -> bool {
        use FormState::{Contested, Earlier, Saving};
        matches!(self.state, Saving | Contested | Earlier)
    }

    /// Its state while nothing is wrong with the text itself.
    fn standing(&self) -> FormState {
        if self.earlier.is_empty() {
            FormState::Writing
        } else {
            FormState::Earlier
        }
    }
}

/// Where a text belongs.
pub(crate) trait Place: Ord + Clone + Serialize + DeserializeOwned {
    /// Whether each text makes something new here, such as a comment. Then two of them don't
    /// exclude each other.
    fn adds(&self) -> bool;

    /// Whether this device gives what it makes its ID. What goes through the outbox gets one there.
    fn is_named(&self) -> bool;
}

impl Place for Spot {
    fn adds(&self) -> bool {
        matches!(self, Self::Comment | Self::NewItem)
    }

    fn is_named(&self) -> bool {
        *self == Self::NewItem
    }
}

impl Place for BoardSpot {
    fn adds(&self) -> bool {
        matches!(self, Self::NewCard(_) | Self::NewColumn | Self::NewLabel)
    }

    fn is_named(&self) -> bool {
        matches!(self, Self::NewColumn | Self::NewLabel)
    }
}

/// All that someone writes in one place, such as on a card.
#[derive(Debug)]
pub(crate) struct Forms<S> {
    all: BTreeMap<S, Form>,
    /// What is on its way to take the place of a text, while nobody knows whether the server has
    /// it. Then the text from before is a change, too.
    going: BTreeMap<S, String>,
    /// For a text that makes something new, such as a line of a checklist: the ID that this gets,
    /// and what was sent with it. Whoever sends the same again sends the same ID, or there would be
    /// two of them.
    tried: BTreeMap<S, (String, String)>,
    /// The ID that the text in such a place gets when it is sent, unless it was tried with another
    /// one. It is written down with the first letter. So if this device can't keep any more that the
    /// text was sent, the next start still knows what became of the older one that it has.
    next: BTreeMap<S, String>,
    /// The texts with an ID in `next` as an earlier start left them, until the server has said
    /// what it has.
    left: BTreeMap<S, String>,
    /// As it was handed to the store last. [`Boards`](crate::Boards) sees to it that the store
    /// takes it.
    kept: String,
    /// When to write it down.
    due: Option<u64>,
}

impl<S> Default for Forms<S> {
    fn default() -> Self {
        Self {
            all: BTreeMap::new(),
            going: BTreeMap::new(),
            tried: BTreeMap::new(),
            next: BTreeMap::new(),
            left: BTreeMap::new(),
            kept: String::new(),
            due: None,
        }
    }
}

/// How the store keeps one.
#[derive(Serialize, Deserialize)]
struct Line<S> {
    spot: S,
    writing: Writing,
    #[serde(default)]
    sent: bool,
    /// What was on its way, if something else was typed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    going: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tried: Option<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    earlier: Vec<Writing>,
}

impl<S: Place> Forms<S> {
    /// What is on its way, if it is another text than this.
    fn other(&self, spot: &S, text: &str) -> Option<&String> {
        self.going.get(spot).filter(|going| *going != text)
    }

    /// An earlier start sent something else than this text, and nobody knows what became of it.
    pub(crate) fn is_open(&self, spot: &S) -> bool {
        let is_saving = |form: &Form| form.state == FormState::Saving;
        self.going.contains_key(spot) && !self.all.get(spot).is_some_and(is_saving)
    }

    /// Whether there is something in it to lose.
    fn is_worth(&self, spot: &S, form: &Form) -> bool {
        let writing = &form.writing;
        writing.text != writing.base
            || self.other(spot, &writing.text).is_some()
            || !form.earlier.is_empty()
    }

    pub(crate) fn get(&self, spot: &S) -> Option<&Form> {
        self.all.get(spot)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&S, &Form)> {
        self.all.iter()
    }

    /// Someone typed. `base` is what the text is without them.
    pub(crate) fn write(&mut self, spot: S, base: &str, text: String, now: u64) {
        let form = self.all.entry(spot.clone()).or_insert_with(|| Form {
            writing: Writing::new(base),
            state: FormState::Writing,
            earlier: vec![],
        });
        form.writing.text = text;
        // A reason is about what was there before.
        if !matches!(form.state, FormState::Saving | FormState::Contested) {
            form.state = form.standing();
            // As it was. Then there is nothing to save, and nothing to lose.
            let is_same = form.writing.text == form.writing.base && form.earlier.is_empty();
            if is_same && !self.going.contains_key(&spot) {
                self.all.remove(&spot);
                self.tried.remove(&spot);
            }
        }
        self.touch(now);
    }

    /// The texts that are others than what everybody has.
    pub(crate) fn unsaved(&self) -> impl Iterator<Item = (&S, &str)> {
        let all = self.all.iter();
        all.filter(move |(spot, form)| self.is_worth(spot, form))
            .map(|(spot, form)| (spot, form.writing.text.as_str()))
    }

    fn touch(&mut self, now: u64) {
        self.due.get_or_insert(now + PAUSE);
    }

    /// It is on its way, and takes the place of the text from before.
    pub(crate) fn sends(&mut self, spot: &S, now: u64) {
        self.set(spot, FormState::Saving, now);
        if let Some(form) = self.all.get(spot) {
            self.going.insert(spot.clone(), form.writing.text.clone());
        }
    }

    /// The ID that this text was sent with before, or the one that it has for the first time.
    pub(crate) fn tried(&self, spot: &S, text: &str) -> Option<String> {
        let tried = self.tried.get(spot).filter(|(_, sent)| sent == text);
        let id = tried.map(|(id, _)| id).or_else(|| self.next.get(spot));
        id.cloned()
    }

    /// Whether what is written here needs an ID.
    pub(crate) fn lacks_id(&self, spot: &S) -> bool {
        let text = self
            .all
            .get(spot)
            .map_or("", |form| form.writing.text.trim());
        spot.is_named() && !text.is_empty() && self.tried(spot, text).is_none()
    }

    pub(crate) fn names(&mut self, spot: &S, id: String) {
        self.next.insert(spot.clone(), id);
        // With the text, if that waits to be written down.
        self.due.get_or_insert(0);
    }

    /// Whether an earlier start left this, and nobody knows yet whether it was sent after all.
    pub(crate) fn is_left(&self, spot: &S) -> bool {
        self.left.contains_key(spot)
    }

    /// It is on its way once the store has it, and makes something new with this ID.
    pub(crate) fn tries(&mut self, spot: &S, id: &str, text: &str, now: u64) {
        self.set(spot, FormState::Saving, now);
        let tried = (id.to_owned(), text.to_owned());
        self.tried.insert(spot.clone(), tried);
        // Whatever is typed from now on is another one.
        self.next
            .retain(|own, next| own != spot || next.as_str() != id);
        self.left.remove(spot);
        // If the app ends before the answer, the next start has to know which one it is.
        self.due = Some(now);
    }

    /// Something new that is on its way or waits for the store: its ID, what goes with it, and the
    /// text as it stands in the field, if nothing else was typed since.
    pub(crate) fn on_its_way(&self, spot: &S) -> Option<(String, String, String)> {
        let form = self.all.get(spot)?;
        let (id, sent) = self.tried.get(spot)?;
        let typed = &form.writing.text;
        let typed = if typed.trim() == sent { typed } else { sent };
        (form.state == FormState::Saving).then(|| (id.clone(), sent.clone(), typed.clone()))
    }

    /// The server has what this text once made, by the ID of that. So an earlier start got that
    /// far, or an answer was lost. `is_there` knows the IDs that the server has, and `is_fresh` says
    /// that it is as of now. True if a view looks different for it.
    pub(crate) fn meet_new(
        &mut self,
        spot: &S,
        is_there: impl Fn(&str) -> bool,
        is_fresh: bool,
        now: u64,
    ) -> bool {
        if self.next.get(spot).is_some_and(|id| is_there(id)) {
            // It was sent, and this device couldn't keep that. What it had is from before then. If
            // somebody has typed on since, that is another one.
            self.next.remove(spot);
            let left = self.left.remove(spot);
            let form = self.all.get(spot);
            let is_same = form.is_some_and(|form| Some(&form.writing.text) == left.as_ref());
            if is_same {
                self.remove(spot, now);
            }
            return is_same;
        }
        if is_fresh {
            self.left.remove(spot);
        }
        let Some((_, sent)) = self.tried.get(spot).filter(|(id, _)| is_there(id)) else {
            return false;
        };
        let Some(form) = self.all.get(spot) else {
            return false;
        };
        // Its answer says more.
        if form.state == FormState::Saving {
            return false;
        }
        if form.writing.text.trim() == sent {
            self.remove(spot, now);
        } else {
            // Something else was typed since, and that makes another one.
            self.tried.remove(spot);
            self.set(spot, FormState::Writing, now);
        }
        true
    }

    pub(crate) fn set(&mut self, spot: &S, state: FormState, now: u64) {
        self.going.remove(spot);
        if let Some(form) = self.all.get_mut(spot) {
            form.state = state;
            self.touch(now);
        }
    }

    /// This text is done with: it is saved, or nobody wants it. If an earlier start left another
    /// one, that is the text now.
    pub(crate) fn remove(&mut self, spot: &S, now: u64) {
        self.going.remove(spot);
        self.tried.remove(spot);
        let Some(form) = self.all.get_mut(spot) else {
            return;
        };
        if form.earlier.is_empty() {
            self.all.remove(spot);
        } else {
            form.writing = form.earlier.remove(0);
            form.state = form.standing();
        }
        self.touch(now);
    }

    /// The person has chosen this text over the one that an earlier start left. False if there was
    /// none to choose from.
    pub(crate) fn chooses(&mut self, spot: &S, now: u64) -> bool {
        let form = self.all.get_mut(spot);
        let Some(form) = form.filter(|form| form.state == FormState::Earlier) else {
            return false;
        };
        form.earlier.remove(0);
        form.state = form.standing();
        self.touch(now);
        true
    }

    /// Goes on over what is there now.
    pub(crate) fn accept(&mut self, spot: &S, theirs: &str, now: u64) {
        self.going.remove(spot);
        if let Some(form) = self.all.get_mut(spot) {
            form.writing.accept(theirs);
            form.state = form.standing();
            self.touch(now);
        }
    }

    /// The server has this text now. Someone can have written on.
    pub(crate) fn saved(&mut self, spot: &S, text: &str, now: u64) {
        self.going.remove(spot);
        let Some(form) = self.all.get_mut(spot) else {
            return;
        };
        if form.writing.text == text {
            return self.remove(spot, now);
        }
        form.writing.accept(text);
        form.state = form.standing();
        self.touch(now);
    }

    /// The server has this text, and the next one begins empty, as with comments.
    pub(crate) fn sent(&mut self, spot: &S, text: &str, now: u64) {
        self.tried.remove(spot);
        let Some(form) = self.all.get_mut(spot) else {
            return;
        };
        if form.writing.text == text {
            self.all.remove(spot);
        } else {
            form.state = FormState::Writing;
        }
        self.touch(now);
    }

    /// An earlier start sent something, and something else was typed after that. Nothing if this
    /// says no more about it.
    fn meet_own(&mut self, spot: &S, theirs: &str, is_fresh: bool, now: u64) -> Option<bool> {
        let form = self.all.get(spot)?;
        let going = self.going.get(spot)?;
        if form.state == FormState::Saving {
            return None;
        }
        let got_there = going == theirs;
        if !got_there && !is_fresh {
            // What this device has can be from before.
            return Some(false);
        }
        if form.writing.text == theirs {
            self.remove(spot, now);
        } else if got_there || form.writing.base == theirs {
            self.accept(spot, theirs, now);
        } else {
            self.going.remove(spot);
            return None;
        }
        Some(true)
    }

    /// The text that others see is this now. True if a view looks different for it. `is_fresh`
    /// says that it is from the server, and not what this device had last.
    pub(crate) fn meet(&mut self, spot: &S, theirs: &str, is_fresh: bool, now: u64) -> bool {
        if let Some(is_other) = self.meet_own(spot, theirs, is_fresh, now) {
            return is_other;
        }
        let Some(form) = self.all.get_mut(spot) else {
            return false;
        };
        let contested = form.writing.is_contested(theirs);
        let next = match (&form.state, contested) {
            // Its answer says more, or the person does first.
            (FormState::Saving | FormState::Earlier, _) => return false,
            (FormState::Contested, false) => form.standing(),
            (FormState::Contested, true) => return false,
            (_, true) => FormState::Contested,
            // It got there before the app ended.
            (FormState::Unsure, false) if form.writing.text == theirs => {
                self.remove(spot, now);
                return true;
            }
            _ => return false,
        };
        form.state = next;
        self.touch(now);
        true
    }

    /// Words from the store. What is being typed already goes together with them if it can, and
    /// else the person chooses.
    pub(crate) fn found(&mut self, kept: String) {
        let lines: Vec<serde_json::Value> = serde_json::from_str(&kept).unwrap_or_default();
        // One that this version can't read doesn't cost the others.
        let lines = lines
            .into_iter()
            .filter_map(|line| serde_json::from_value::<Line<S>>(line).ok());
        for line in lines {
            let writing = line.writing;
            if let Some(form) = self.all.get_mut(&line.spot) {
                let (base, own) = (&form.writing.base, &form.writing.text);
                let one = if line.spot.adds() {
                    Some(both(base, own, &writing.text))
                } else if [&writing.base, base, own].contains(&&writing.text) {
                    // It changes nothing, or this person has begun from it or written the same.
                    Some(own.clone())
                } else if writing.base == *base {
                    joined(base, own, &writing.text)
                } else {
                    // The two go over different texts, and nobody guesses what becomes of them.
                    None
                };
                match one {
                    Some(text) => form.writing.text = text,
                    None => form.earlier.push(writing),
                }
                form.earlier.extend(line.earlier);
                if !form.earlier.is_empty() && form.state != FormState::Saving {
                    form.state = FormState::Earlier;
                }
                self.due = Some(0);
                continue;
            }
            if let Some(going) = line.going {
                self.going.insert(line.spot.clone(), going);
            }
            if let Some(tried) = line.tried {
                self.tried.insert(line.spot.clone(), tried);
            }
            if let Some(next) = line.next {
                self.next.insert(line.spot.clone(), next);
                self.left.insert(line.spot.clone(), writing.text.clone());
            }
            let state = match (line.earlier.is_empty(), line.sent) {
                (false, _) => FormState::Earlier,
                (true, true) => FormState::Unsure,
                (true, false) => FormState::Writing,
            };
            let form = Form {
                writing,
                state,
                earlier: line.earlier,
            };
            self.all.insert(line.spot, form);
        }
        self.kept = kept;
    }

    /// The same for words that couldn't be read when this was opened.
    pub(crate) fn join(&mut self, kept: String) {
        self.found(kept);
        self.due = Some(0);
    }

    /// Two of what [`Self::keep`] gives as one: what is known, and what was there before.
    pub(crate) fn joined(known: String, left: String) -> String {
        let mut forms = Self::default();
        forms.found(known);
        forms.found(left);
        forms.text()
    }

    /// What someone would miss of a text that [`Self::keep`] once gave.
    pub(crate) fn kept_words(kept: String) -> Vec<(S, String)> {
        let mut forms = Self::default();
        forms.found(kept);
        forms.rescue()
    }

    /// Whether anything here is another text than the one that everybody has.
    pub(crate) fn has_unsaved(&self) -> bool {
        self.unsaved().next().is_some()
    }

    pub(crate) fn text(&self) -> String {
        let lines = self.all.iter();
        let lines = lines.filter(|(spot, form)| self.is_worth(spot, form));
        let lines: Vec<Line<S>> = lines
            .map(|(spot, form)| Line {
                spot: spot.clone(),
                writing: form.writing.clone(),
                sent: matches!(form.state, FormState::Saving | FormState::Unsure),
                going: self.other(spot, &form.writing.text).cloned(),
                tried: self.tried.get(spot).cloned(),
                next: self.next.get(spot).cloned(),
                earlier: form.earlier.clone(),
            })
            .collect();
        if lines.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&lines).unwrap_or_default()
        }
    }

    /// What to write down now, if anything is different. At once if someone stops here.
    pub(crate) fn keep(&mut self, now: u64, at_once: bool) -> Option<String> {
        if !at_once && self.due.is_none_or(|due| due > now) {
            return None;
        }
        self.due = None;
        let text = self.text();
        if text == self.kept {
            return None;
        }
        self.kept.clone_from(&text);
        Some(text)
    }

    pub(crate) fn wake(&self) -> Option<u64> {
        self.due
    }

    /// Whether anything here is on its way.
    pub(crate) fn is_saving(&self) -> bool {
        self.all
            .values()
            .any(|form| form.state == FormState::Saving)
    }

    /// Everything that someone would miss. Nothing is left here.
    pub(crate) fn rescue(&mut self) -> Vec<(S, String)> {
        self.due = None;
        self.kept.clear();
        self.going.clear();
        self.tried.clear();
        self.next.clear();
        self.left.clear();
        std::mem::take(&mut self.all)
            .into_iter()
            .flat_map(|(spot, form)| {
                let texts = std::iter::once(form.writing).chain(form.earlier);
                texts.map(move |writing| (spot.clone(), writing))
            })
            .filter(|(_, own)| own.text != own.base && !own.text.trim().is_empty())
            .map(|(spot, own)| (spot, own.text))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Place for String {
        fn adds(&self) -> bool {
            self == "new"
        }

        fn is_named(&self) -> bool {
            self.adds()
        }
    }

    fn forms() -> Forms<String> {
        Forms::default()
    }

    fn spot() -> String {
        "notes".to_owned()
    }

    #[test]
    fn what_is_typed_is_written_down_after_a_pause_and_only_once() {
        let mut forms = forms();
        forms.write(spot(), "old", "n".into(), 100);
        forms.write(spot(), "old", "new".into(), 300);
        assert_eq!(forms.wake(), Some(600));
        assert_eq!(forms.keep(599, false), None);
        let kept = forms.keep(600, false).unwrap();
        assert_eq!(forms.wake(), None);
        assert_eq!(forms.keep(700, true), None);

        let mut again = self::forms();
        again.found(kept);
        assert_eq!(again.get(&spot()), forms.get(&spot()));
        // Back to what it was: nothing is left to keep.
        forms.write(spot(), "old", "old".into(), 800);
        assert_eq!(forms.keep(800, true), Some(String::new()));
    }

    #[test]
    fn someone_who_writes_on_keeps_the_rest() {
        let mut forms = forms();
        forms.write(spot(), "old", "new".into(), 0);
        forms.set(&spot(), FormState::Saving, 0);
        forms.write(spot(), "old", "newer".into(), 1);
        forms.saved(&spot(), "new", 2);
        let form = forms.get(&spot()).unwrap();
        assert_eq!(form.state, FormState::Writing);
        assert_eq!(form.writing.base, "new");
        assert_eq!(form.writing.text, "newer");
        forms.saved(&spot(), "newer", 3);
        assert_eq!(forms.get(&spot()), None);
    }

    #[test]
    fn a_text_of_somebody_else_is_never_written_over_unseen() {
        let mut forms = forms();
        forms.write(spot(), "old", "mine".into(), 0);
        assert!(!forms.meet(&spot(), "old", true, 0));
        assert!(forms.meet(&spot(), "theirs", true, 0));
        assert_eq!(forms.get(&spot()).unwrap().state, FormState::Contested);
        // Typing doesn't make that go away.
        forms.write(spot(), "theirs", "mine too".into(), 0);
        assert_eq!(forms.get(&spot()).unwrap().state, FormState::Contested);
        forms.accept(&spot(), "theirs", 0);
        assert!(!forms.meet(&spot(), "theirs", true, 0));
        assert_eq!(forms.get(&spot()).unwrap().state, FormState::Writing);
    }

    #[test]
    fn one_that_was_on_its_way_when_the_app_ended_is_unsure() {
        let mut forms = forms();
        forms.write(spot(), "old", "mine".into(), 0);
        forms.set(&spot(), FormState::Saving, 0);
        let kept = forms.keep(0, true).unwrap();
        let mut again = self::forms();
        again.found(kept.clone());
        assert_eq!(again.get(&spot()).unwrap().state, FormState::Unsure);
        assert!(again.meet(&spot(), "mine", true, 0), "the server has it");
        assert_eq!(again.get(&spot()), None);
        assert_eq!(again.keep(0, true), Some(String::new()));
        // Otherwise it can be sent again.
        let mut other = self::forms();
        other.found(kept);
        assert!(!other.meet(&spot(), "old", true, 0));
        assert_eq!(other.get(&spot()).unwrap().state, FormState::Unsure);
    }

    #[test]
    fn a_change_that_is_undone_during_its_save_is_still_one() {
        for typed in ["old", "newer"] {
            let mut forms = forms();
            forms.write(spot(), "old", "new".into(), 0);
            forms.sends(&spot(), 0);
            forms.write(spot(), "old", typed.into(), 1);
            assert!(forms.has_unsaved());
            let kept = forms.keep(1, true).unwrap();
            // The answer says that the server has the other text.
            forms.saved(&spot(), "new", 2);
            let form = forms.get(&spot()).unwrap();
            assert_eq!(form.writing.base, "new");
            assert_eq!(form.writing.text, typed);

            // The app ended before the answer. This device still has the text from before.
            let again = || {
                let mut again = self::forms();
                again.found(kept.clone());
                assert!(!again.meet(&spot(), "old", false, 0));
                assert!(again.has_unsaved());
                again
            };
            let mut there = again();
            assert!(there.meet(&spot(), "new", true, 0));
            let form = there.get(&spot()).unwrap();
            assert_eq!(form.state, FormState::Writing);
            assert_eq!(form.writing.base, "new");
            assert_eq!(form.writing.text, typed);
            // Or it never got there.
            let mut lost = again();
            assert!(lost.meet(&spot(), "old", true, 0));
            assert_eq!(lost.has_unsaved(), typed == "newer");
            // Or somebody else was faster.
            let mut beaten = again();
            assert!(beaten.meet(&spot(), "theirs", true, 0));
            let state = &beaten.get(&spot()).unwrap().state;
            assert_eq!(*state, FormState::Contested);
        }
    }

    /// An empty field after a new line or column was sent is only ready for the next one.
    #[test]
    fn what_is_added_cannot_be_undone_in_its_field() {
        let mut forms = forms();
        forms.write(spot(), "", "new".into(), 0);
        forms.set(&spot(), FormState::Saving, 0);
        forms.write(spot(), "", String::new(), 1);
        assert!(!forms.has_unsaved());
    }

    #[test]
    fn what_was_added_before_the_app_ended_is_not_added_again() {
        let mut forms = forms();
        forms.write(spot(), "", " Ladder".into(), 0);
        forms.tries(&spot(), "i1", "Ladder", 1);
        assert!(
            !forms.meet_new(&spot(), |_| true, true, 1),
            "its answer says it"
        );
        // It is written down at once, because the app can end here.
        let kept = forms.keep(1, false).unwrap();
        let again = || {
            let mut again = self::forms();
            again.found(kept.clone());
            assert_eq!(again.get(&spot()).unwrap().state, FormState::Unsure);
            again
        };
        let mut there = again();
        assert!(there.meet_new(&spot(), |id| id == "i1", true, 2));
        assert_eq!(there.get(&spot()), None);
        // It never got there, and goes with the same ID. Another text is something else.
        let mut lost = again();
        assert!(!lost.meet_new(&spot(), |id| id == "i2", true, 2));
        assert_eq!(lost.tried(&spot(), "Ladder").as_deref(), Some("i1"));
        assert_eq!(lost.tried(&spot(), "Long ladder"), None);
        // Something else was typed over it, and the first one got there.
        let mut more = again();
        more.write(spot(), "", "Rope".into(), 2);
        assert!(more.meet_new(&spot(), |id| id == "i1", true, 2));
        let form = more.get(&spot()).unwrap();
        assert_eq!(form.writing.text, "Rope");
        assert_eq!(form.state, FormState::Writing);
        assert_eq!(more.tried(&spot(), "Ladder"), None);
    }

    /// The device was full when the text was sent. So it has the text, and not that it was sent.
    #[test]
    fn a_text_is_known_by_the_id_that_it_had_from_the_first_letter() {
        let mut forms = forms();
        forms.write(spot(), "", "Ladder".into(), 0);
        assert!(!forms.lacks_id(&spot()), "the outbox names it");
        let new = || "new".to_owned();
        forms.write(new(), "", "Lad".into(), 0);
        assert!(forms.lacks_id(&new()));
        forms.names(&new(), "i1".into());
        assert_eq!(forms.keep(499, false), None, "it waits for a pause");
        let kept = forms.keep(500, false).unwrap();
        forms.write(new(), "", "Ladder".into(), 600);
        assert_eq!(forms.tried(&new(), "Ladder").as_deref(), Some("i1"));
        forms.tries(&new(), "i1", "Ladder", 600);
        // The next one is something else.
        assert!(!forms.lacks_id(&new()));
        forms.write(new(), "", "Rope".into(), 601);
        assert!(forms.lacks_id(&new()));

        let again = || {
            let mut again = self::forms();
            again.found(kept.clone());
            assert!(again.is_left(&new()));
            again
        };
        let mut there = again();
        assert!(!there.meet_new(&new(), |_| false, false, 2));
        assert!(there.is_left(&new()), "that can be an old copy");
        assert!(there.meet_new(&new(), |id| id == "i1", true, 2));
        assert_eq!(there.get(&new()), None);
        // It was never sent.
        let mut lost = again();
        assert!(!lost.meet_new(&new(), |_| false, true, 2));
        assert!(!lost.is_left(&new()));
        assert_eq!(lost.tried(&new(), "Ladder").as_deref(), Some("i1"));
        // Somebody has typed on before anyone knew, and doesn't lose that.
        let mut more = again();
        more.write(new(), "", "Lad and rope".into(), 2);
        assert!(!more.meet_new(&new(), |id| id == "i1", true, 2));
        assert_eq!(more.get(&new()).unwrap().writing.text, "Lad and rope");
        assert!(more.lacks_id(&new()));
    }

    /// What an earlier start left in this place.
    fn left(spot: &str, base: &str, text: &str) -> String {
        let mut earlier = forms();
        earlier.write(spot.into(), base, text.into(), 0);
        earlier.keep(0, true).unwrap()
    }

    #[test]
    fn two_texts_that_exclude_each_other_wait_for_a_choice() {
        for (base, earlier, own) in [
            // Another word for the same one, and more at the same place.
            ("Room 10", "Room 12", "Room 13"),
            ("Room 1", "Room 12", "Room 13"),
            ("", "Bring nails", "Bring tar"),
            // One took everything out.
            ("Bring nails", "", "Bring tar"),
        ] {
            let asks = |forms: &Forms<String>| {
                let form = forms.get(&spot()).unwrap();
                assert_eq!(form.state, FormState::Earlier);
                assert_eq!(form.writing.text, own);
                assert_eq!(form.earlier.len(), 1);
                assert_eq!(form.earlier[0].text, earlier);
                assert!(forms.has_unsaved());
            };
            let mut forms = forms();
            forms.write(spot(), base, own.into(), 0);
            forms.join(left("notes", base, earlier));
            asks(&forms);
            // Neither what others write nor another start decides it.
            assert!(!forms.meet(&spot(), "theirs", true, 0));
            let kept = forms.keep(0, true).unwrap();
            let mut again = self::forms();
            again.found(kept.clone());
            asks(&again);
            // Whoever loses the place gets both back.
            let words = Forms::<String>::kept_words(kept);
            let all = [own, earlier].into_iter().filter(|text| !text.is_empty());
            let all: Vec<_> = all.map(|text| (spot(), text.to_owned())).collect();
            assert_eq!(words, all);

            // One of them goes, and nothing is asked twice.
            assert!(forms.chooses(&spot(), 1) && !forms.chooses(&spot(), 1));
            again.remove(&spot(), 1);
            for (forms, text) in [(&forms, own), (&again, earlier)] {
                let form = forms.get(&spot()).unwrap();
                assert_eq!(form.state, FormState::Writing);
                assert_eq!((form.writing.text.as_str(), form.earlier.len()), (text, 0));
                assert_eq!(form.writing.base, base);
            }
        }
    }

    /// Somebody else has done the same as the earlier start, and this person has just undone it.
    #[test]
    fn drafts_that_go_over_different_texts_keep_what_they_go_over() {
        let mut forms = forms();
        forms.write(spot(), "Room 12", "Room 10".into(), 0);
        forms.join(left("notes", "Room 10", "Room 12"));
        let kept = forms.keep(0, true).unwrap();
        let mut again = self::forms();
        again.found(kept);
        for forms in [&forms, &again] {
            let form = forms.get(&spot()).unwrap();
            assert_eq!(form.state, FormState::Writing);
            assert_eq!(form.writing.base, "Room 12");
            assert_eq!(form.writing.text, "Room 10");
        }
        // Whatever else the earlier one says, somebody has to choose.
        forms.join(left("notes", "Room 10", "Room 10\nand the hall"));
        assert_eq!(forms.get(&spot()).unwrap().state, FormState::Earlier);
    }

    #[test]
    fn two_texts_that_go_together_are_one() {
        let mut forms = forms();
        forms.write(spot(), "nails\nrope", "nails\nlong rope".into(), 0);
        forms.join(left("notes", "nails\nrope", "10 nails\nrope"));
        // Two comments don't exclude each other, and somebody sends them.
        forms.write("new".into(), "", "Bring tar".into(), 0);
        forms.join(left("new", "", "Bring nails"));
        for (spot, text) in [
            ("notes", "10 nails\nlong rope"),
            ("new", "Bring nails Bring tar"),
        ] {
            let form = forms.get(&spot.to_owned()).unwrap();
            assert_eq!(form.writing.text, text);
            assert_eq!(form.state, FormState::Writing);
            assert!(form.earlier.is_empty());
        }
    }

    #[test]
    fn a_text_on_its_way_does_not_take_the_earlier_one_with_it() {
        let mut forms = forms();
        forms.write(spot(), "Room 10", "Room 13".into(), 0);
        forms.sends(&spot(), 0);
        forms.join(left("notes", "Room 10", "Room 12"));
        assert_eq!(forms.get(&spot()).unwrap().state, FormState::Saving);
        forms.saved(&spot(), "Room 13", 1);
        assert_eq!(forms.get(&spot()).unwrap().writing.text, "Room 12");
        // It began from something else, so nobody saves it without a look.
        assert!(forms.meet(&spot(), "Room 13", true, 1));
        assert_eq!(forms.get(&spot()).unwrap().state, FormState::Contested);
    }

    #[test]
    fn a_newer_kind_of_text_does_not_cost_the_others() {
        let mut forms = Forms::<crate::Spot>::default();
        let title = r#"{"spot":"Title","writing":{"base":"a","text":"b"}}"#;
        let other = r#"{"spot":{"Later":1},"writing":{"base":"","text":"c"}}"#;
        forms.found(format!("[{other},{title}]"));
        assert_eq!(forms.iter().count(), 1);
        assert_eq!(forms.rescue(), [(crate::Spot::Title, "b".to_owned())]);
    }
}
