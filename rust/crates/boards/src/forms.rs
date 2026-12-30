//! Texts that someone writes over something that others can change meanwhile. What was typed
//! stays until the server has it, or the person throws it away.

use std::collections::BTreeMap;

use aulora_client_board::Writing;
use aulora_client_chat::merge::both;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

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
    /// It wasn't saved, for this reason.
    Refused(String),
    /// The app ended while it was on its way, so nobody knows. Say so, and offer to send it.
    Unsure,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub writing: Writing,
    pub state: FormState,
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
}

impl<S: Ord + Clone + Serialize + DeserializeOwned> Forms<S> {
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
        writing.text != writing.base || self.other(spot, &writing.text).is_some()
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
        });
        form.writing.text = text;
        // A reason is about what was there before.
        if !matches!(form.state, FormState::Saving | FormState::Contested) {
            form.state = FormState::Writing;
            // As it was. Then there is nothing to save, and nothing to lose.
            if form.writing.text == form.writing.base && !self.going.contains_key(&spot) {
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

    /// The ID that this text was sent with before.
    pub(crate) fn tried(&self, spot: &S, text: &str) -> Option<String> {
        let (id, sent) = self.tried.get(spot)?;
        (sent == text).then(|| id.clone())
    }

    /// It is on its way, and makes something new with this ID.
    pub(crate) fn tries(&mut self, spot: &S, id: &str, text: &str, now: u64) {
        self.set(spot, FormState::Saving, now);
        let tried = (id.to_owned(), text.to_owned());
        self.tried.insert(spot.clone(), tried);
        // If the app ends before the answer, the next start has to know which one it is.
        self.due = Some(now);
    }

    /// The server has what this text once made, by the ID of that. So an earlier start got that
    /// far, or an answer was lost. `is_there` knows the IDs that the server has. True if a view
    /// looks different for it.
    pub(crate) fn meet_new(&mut self, spot: &S, is_there: impl Fn(&str) -> bool, now: u64) -> bool {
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

    pub(crate) fn remove(&mut self, spot: &S, now: u64) -> Option<Form> {
        self.going.remove(spot);
        self.tried.remove(spot);
        let gone = self.all.remove(spot);
        if gone.is_some() {
            self.touch(now);
        }
        gone
    }

    /// Goes on over what is there now.
    pub(crate) fn accept(&mut self, spot: &S, theirs: &str, now: u64) {
        self.going.remove(spot);
        if let Some(form) = self.all.get_mut(spot) {
            form.writing.accept(theirs);
            form.state = FormState::Writing;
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
            self.all.remove(spot);
        } else {
            form.writing.accept(text);
            form.state = FormState::Writing;
        }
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
            // Its answer says more.
            (FormState::Saving, _) => return false,
            (FormState::Contested, false) => FormState::Writing,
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

    /// Words from the store. What is being typed already stands beside them then.
    pub(crate) fn found(&mut self, kept: String) {
        let lines: Vec<serde_json::Value> = serde_json::from_str(&kept).unwrap_or_default();
        // One that this version can't read doesn't cost the others.
        let lines = lines
            .into_iter()
            .filter_map(|line| serde_json::from_value::<Line<S>>(line).ok());
        for line in lines {
            let state = if line.sent {
                FormState::Unsure
            } else {
                FormState::Writing
            };
            let writing = line.writing;
            if let Some(form) = self.all.get_mut(&line.spot) {
                let own = &form.writing;
                form.writing = Writing {
                    text: both(&own.base, &own.text, &writing.text),
                    // If that is something else by now, the person decides.
                    base: writing.base,
                };
                self.due = Some(0);
                continue;
            }
            if let Some(going) = line.going {
                self.going.insert(line.spot.clone(), going);
            }
            if let Some(tried) = line.tried {
                self.tried.insert(line.spot.clone(), tried);
            }
            self.all.insert(line.spot, Form { writing, state });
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
        std::mem::take(&mut self.all)
            .into_iter()
            .filter(|(_, form)| {
                form.writing.text != form.writing.base && !form.writing.text.trim().is_empty()
            })
            .map(|(spot, form)| (spot, form.writing.text))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!forms.meet_new(&spot(), |_| true, 1), "its answer says it");
        // It is written down at once, because the app can end here.
        let kept = forms.keep(1, false).unwrap();
        let again = || {
            let mut again = self::forms();
            again.found(kept.clone());
            assert_eq!(again.get(&spot()).unwrap().state, FormState::Unsure);
            again
        };
        let mut there = again();
        assert!(there.meet_new(&spot(), |id| id == "i1", 2));
        assert_eq!(there.get(&spot()), None);
        // It never got there, and goes with the same ID. Another text is something else.
        let mut lost = again();
        assert!(!lost.meet_new(&spot(), |id| id == "i2", 2));
        assert_eq!(lost.tried(&spot(), "Ladder").as_deref(), Some("i1"));
        assert_eq!(lost.tried(&spot(), "Long ladder"), None);
        // Something else was typed over it, and the first one got there.
        let mut more = again();
        more.write(spot(), "", "Rope".into(), 2);
        assert!(more.meet_new(&spot(), |id| id == "i1", 2));
        let form = more.get(&spot()).unwrap();
        assert_eq!(form.writing.text, "Rope");
        assert_eq!(form.state, FormState::Writing);
        assert_eq!(more.tried(&spot(), "Ladder"), None);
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
