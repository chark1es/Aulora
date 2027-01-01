//! New texts for something that was sent already, on their way to the server. The view that one was
//! written in can be closed, and another one of the same place opened before the answer. So the
//! shell remembers them, and not the view.

/// What became of the new texts for one place.
struct Own {
    stream: String,
    slot: String,
    /// What has no answer yet, in order.
    going: Vec<Going>,
    /// What the server took last.
    saved: Option<Going>,
}

struct Going {
    number: u32,
    /// What it takes the place of.
    before: String,
    text: String,
}

#[derive(Default)]
pub(crate) struct Rewrites {
    all: Vec<Own>,
    last: u32,
}

/// How a view of such a place begins.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Begun {
    /// What the server has, as far as this page knows.
    pub before: String,
    pub text: String,
    /// What it will have in a moment.
    pub going: Option<String>,
    /// The text is from an earlier view.
    pub is_restored: bool,
}

impl Rewrites {
    fn of(&self, stream: &str, slot: &str) -> Option<&Own> {
        let mut all = self.all.iter();
        all.find(|own| own.stream == stream && own.slot == slot)
    }

    /// The last one without an answer.
    pub fn going(&self, stream: &str, slot: &str) -> Option<String> {
        let last = self.of(stream, slot)?.going.last()?;
        Some(last.text.clone())
    }

    /// `draft` is what is stored for that place, and `now` what it says on the page.
    pub fn begin(&mut self, stream: &str, slot: &str, draft: &str, now: &str) -> Begun {
        let going = self.going(stream, slot);
        // Once the page has heard of it, what it says counts.
        for own in &mut self.all {
            if own.stream == stream && own.slot == slot {
                own.saved.take_if(|saved| saved.before != now);
            }
        }
        // The server has taken a text, and the page hasn't heard it yet. Only a draft tells that
        // from somebody who has gone back to the old text since.
        let saved = self.of(stream, slot).and_then(|own| own.saved.as_ref());
        let saved = saved.filter(|own| !draft.is_empty() && own.before == now);
        let before = saved.map_or(now, |own| &own.text).to_owned();
        let is_change = |own: &String| own != draft;
        let is_restored =
            !draft.is_empty() && (draft != before || going.as_ref().is_some_and(is_change));
        let text = if draft.is_empty() {
            going.as_ref().unwrap_or(&before).clone()
        } else {
            draft.to_owned()
        };
        Begun {
            before,
            text,
            going,
            is_restored,
        }
    }

    /// Returns its number.
    pub fn leaves(&mut self, stream: &str, slot: &str, before: String, text: String) -> u32 {
        self.last = self.last.wrapping_add(1);
        let going = Going {
            number: self.last,
            before,
            text,
        };
        let mut all = self.all.iter_mut();
        match all.find(|own| own.stream == stream && own.slot == slot) {
            Some(own) => own.going.push(going),
            None => self.all.push(Own {
                stream: stream.to_owned(),
                slot: slot.to_owned(),
                going: vec![going],
                saved: None,
            }),
        }
        self.last
    }

    /// It has its answer. False if nobody waits for that any more.
    pub fn ends(&mut self, number: u32, is_saved: bool) -> bool {
        for own in &mut self.all {
            if let Some(at) = own.going.iter().position(|one| one.number == number) {
                let ended = own.going.remove(at);
                if is_saved {
                    own.saved = Some(ended);
                }
                return true;
            }
        }
        false
    }

    /// They belong to whoever has signed out.
    #[cfg(target_family = "wasm")]
    pub fn clear(&mut self) {
        self.all.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: (&str, &str) = ("board:b", "k/edit:c");

    fn begin(all: &mut Rewrites, draft: &str, now: &str) -> (String, String, Option<String>, bool) {
        let begun = all.begin(AT.0, AT.1, draft, now);
        (begun.before, begun.text, begun.going, begun.is_restored)
    }

    fn own(
        before: &str,
        text: &str,
        going: Option<&str>,
        is_restored: bool,
    ) -> (String, String, Option<String>, bool) {
        (
            before.into(),
            text.into(),
            going.map(str::to_owned),
            is_restored,
        )
    }

    #[test]
    fn going_back_to_the_old_text_is_a_change_while_another_one_is_on_its_way() {
        let mut all = Rewrites::default();
        // They save B, type A again, close the editor and open it.
        let number = all.leaves(AT.0, AT.1, "A".into(), "B".into());
        assert_eq!(begin(&mut all, "A", "A"), own("A", "A", Some("B"), true));
        // The page can hear of B before the answer, and after it.
        assert_eq!(begin(&mut all, "A", "B"), own("B", "A", Some("B"), true));
        assert!(all.ends(number, true));
        assert_eq!(begin(&mut all, "A", "A"), own("B", "A", None, true));
        assert_eq!(begin(&mut all, "A", "B"), own("B", "A", None, true));
        // By now somebody else has gone back to A, and that is what there is.
        assert_eq!(begin(&mut all, "C", "A"), own("A", "C", None, true));
        assert_eq!(begin(&mut all, "", "A"), own("A", "A", None, false));
        assert!(!all.ends(number, true));
    }

    #[test]
    fn a_text_that_is_on_its_way_stands_in_the_next_editor() {
        let mut all = Rewrites::default();
        let number = all.leaves(AT.0, AT.1, "A".into(), "B".into());
        assert_eq!(begin(&mut all, "B", "A"), own("A", "B", Some("B"), true));
        assert_eq!(begin(&mut all, "", "A"), own("A", "B", Some("B"), false));
        // Another place has nothing to do with it.
        let other = all.begin(AT.0, "k/edit:d", "", "A");
        assert_eq!((other.text.as_str(), other.going), ("A", None));
        // The server didn't take it, so it is a change of A, and A is none.
        assert!(all.ends(number, false));
        assert_eq!(begin(&mut all, "B", "A"), own("A", "B", None, true));
        assert_eq!(begin(&mut all, "A", "A"), own("A", "A", None, false));
    }

    #[test]
    fn of_several_the_last_one_counts() {
        let mut all = Rewrites::default();
        let first = all.leaves(AT.0, AT.1, "A".into(), "B".into());
        let second = all.leaves(AT.0, AT.1, "A".into(), "C".into());
        assert!(all.ends(first, true));
        assert_eq!(all.going(AT.0, AT.1).as_deref(), Some("C"));
        assert!(all.ends(second, true));
        assert_eq!(all.going(AT.0, AT.1), None);
        assert_eq!(begin(&mut all, "B", "A"), own("C", "B", None, true));
    }
}
