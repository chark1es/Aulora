//! Going back and forth through one's own changes of an open file. Each step is a version, so
//! going back makes the one before current again. What somebody else has changed since is never
//! taken away by that.

/// So many steps are remembered.
const MOST: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Back,
    Forth,
}

/// One change that was saved: the version that it was made from, and the one that it made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    before: i64,
    after: i64,
    /// Somebody else's changes came into the file with it.
    joined: bool,
}

/// What to bring back, and over which version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Way {
    pub revision: i64,
    pub base: i64,
    /// Somebody else has changed the file meanwhile. **Ask first.** The old version then goes
    /// beside theirs, and people decide between the two.
    pub beside: bool,
}

/// One's own steps since the file was opened.
#[derive(Clone, Debug, Default)]
pub struct Steps {
    back: Vec<Step>,
    forth: Vec<Step>,
    /// The last version that was made from here, and the one whose content it has.
    head: i64,
    holds: i64,
}

impl Steps {
    /// A change was saved over `base`. `joined` says that others' changes are in it too.
    pub fn saved(&mut self, base: i64, revision: i64, joined: bool) {
        let before = if base == self.head { self.holds } else { base };
        self.back.push(Step {
            before,
            after: revision,
            joined,
        });
        if self.back.len() > MOST {
            self.back.remove(0);
        }
        self.forth.clear();
        (self.head, self.holds) = (revision, revision);
    }

    /// How to get there from the `current` version. Nothing if there is no such step, or if the
    /// newest version from here isn't known as the current one yet.
    pub fn way(&self, go: Go, current: i64) -> Option<Way> {
        if current < self.head {
            return None;
        }
        let is_mine = current == self.head;
        match go {
            Go::Back => {
                let step = self.back.last()?;
                let beside = !is_mine || step.joined || step.after != self.holds;
                Some(Way {
                    revision: step.before,
                    // Over an older version it can only come beside the current one.
                    base: match (beside, step.joined) {
                        (false, _) => current,
                        (true, false) => step.after,
                        (true, true) => step.before,
                    },
                    beside,
                })
            }
            Go::Forth => {
                let step = self.forth.last().filter(|_| is_mine)?;
                Some(Way {
                    revision: step.after,
                    base: current,
                    beside: false,
                })
            }
        }
    }

    /// That was done, and made this version current.
    pub fn went(&mut self, go: Go, revision: i64) {
        let (from, to) = match go {
            Go::Back => (&mut self.back, &mut self.forth),
            Go::Forth => (&mut self.forth, &mut self.back),
        };
        let Some(step) = from.pop() else { return };
        to.push(step);
        self.head = revision;
        self.holds = match go {
            Go::Back => step.before,
            Go::Forth => step.after,
        };
    }

    /// The old version is beside the current one, and people decide. That step is over.
    pub fn is_beside(&mut self) {
        self.back.pop();
        self.forth.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(revision: i64, base: i64) -> Option<Way> {
        Some(Way {
            revision,
            base,
            beside: false,
        })
    }

    #[test]
    fn several_steps_go_back_and_forth_again() {
        let mut steps = Steps::default();
        assert_eq!(steps.way(Go::Back, 1), None);
        steps.saved(1, 2, false);
        steps.saved(2, 3, false);
        // Going back twice brings the first version back, each time as a new one.
        assert_eq!(steps.way(Go::Back, 3), plain(2, 3));
        steps.went(Go::Back, 4);
        assert_eq!(steps.way(Go::Back, 4), plain(1, 4));
        steps.went(Go::Back, 5);
        assert_eq!(steps.way(Go::Back, 5), None);
        assert_eq!(steps.way(Go::Forth, 5), plain(2, 5));
        steps.went(Go::Forth, 6);
        assert_eq!(steps.way(Go::Forth, 6), plain(3, 6));
        // Another change instead: what was taken back is gone, and going back leads to what was
        // there before that change.
        steps.saved(6, 7, false);
        assert_eq!(steps.way(Go::Forth, 7), None);
        assert_eq!(steps.way(Go::Back, 7), plain(2, 7));
        steps.went(Go::Back, 8);
        assert_eq!(steps.way(Go::Back, 8), plain(1, 8));
    }

    #[test]
    fn nothing_of_somebody_else_is_taken_away() {
        let mut steps = Steps::default();
        steps.saved(1, 2, false);
        // They wrote after that: the old version can only come beside theirs.
        let beside = Some(Way {
            revision: 1,
            base: 2,
            beside: true,
        });
        assert_eq!(steps.way(Go::Back, 3), beside);
        assert_eq!(steps.way(Go::Forth, 3), None);
        // One's own next change can be taken back alone, and the one before theirs not.
        steps.saved(3, 4, false);
        assert_eq!(steps.way(Go::Back, 4), plain(3, 4));
        steps.went(Go::Back, 5);
        assert_eq!(steps.way(Go::Back, 5), beside);
        steps.is_beside();
        assert_eq!(steps.way(Go::Back, 5), None);
        // Theirs came in together with one's own.
        steps.saved(5, 7, true);
        let way = steps.way(Go::Back, 7).unwrap();
        assert!(way.beside && way.base == way.revision);
    }

    #[test]
    fn nobody_goes_back_before_the_last_change_is_known() {
        let mut steps = Steps::default();
        steps.saved(1, 2, false);
        assert_eq!(steps.way(Go::Back, 1), None);
        for at in 2..200 {
            steps.saved(at, at + 1, false);
        }
        assert_eq!(steps.back.len(), MOST);
    }
}
