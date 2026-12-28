//! One change of content that has to arrive once. It keeps its ID until it is answered, so
//! that sending it again after a lost answer does nothing twice.
//!
//! Keep it with the client's drafts until [`Saving::answered`] says that it is over.
use crate::trouble::{Trouble, again};
use aulora_api::{
    Failure,
    files::{
        CopyClean, CopyDrawn, CopyGoogle, Create, Import, New, Once, RefreshCopy, Resolve, Restore,
        Save, Saved,
    },
};
use serde::{Deserialize, Serialize};

/// The requests that answer with [`Saved`]. That `RefreshCopy` found nothing new also ends
/// it, and then there is nothing to give back.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Work {
    Create(Create),
    New(New),
    Save(Save),
    Restore(Restore),
    Resolve(Resolve),
    Import(Import),
    CopyGoogle(CopyGoogle),
    CopyClean(CopyClean),
    CopyDrawn(CopyDrawn),
    RefreshCopy(RefreshCopy),
}

impl Work {
    fn once(&mut self) -> &mut Once {
        match self {
            Self::Create(it) => &mut it.once,
            Self::New(it) => &mut it.once,
            Self::Save(it) => &mut it.once,
            Self::Restore(it) => &mut it.once,
            Self::Resolve(it) => &mut it.once,
            Self::Import(it) => &mut it.once,
            Self::CopyGoogle(it) => &mut it.once,
            Self::CopyClean(it) => &mut it.once,
            Self::CopyDrawn(it) => &mut it.once,
            Self::RefreshCopy(it) => &mut it.once,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Saving {
    work: Work,
    /// It has left at least once, so it can have been done.
    sent: bool,
    #[serde(skip)]
    away: bool,
    #[serde(skip)]
    tries: u32,
    #[serde(skip)]
    not_before: u64,
    /// They have to sign in first.
    #[serde(skip)]
    held: bool,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It is saved. `conflict` says that somebody was faster, and that both versions now
    /// wait for a decision: open it.
    Saved { saved: Saved },
    /// Not yet. Ask [`Saving::next`] again at this time.
    Later(u64),
    /// Not before they have signed in. Then call [`Saving::go_on`].
    SignIn,
    /// Nothing was done, because somebody has changed what it was about. Show that first.
    Moved(String),
    /// Nothing was done, and why. What was uploaded or chosen is still with the client.
    Refused(String),
    /// The file is gone, or they may not use it any more.
    Gone,
}

impl Saving {
    pub fn new(work: Work) -> Self {
        Self {
            work,
            sent: false,
            away: false,
            tries: 0,
            not_before: 0,
            held: false,
        }
    }

    /// Whether it can have been done already. Until then it can be taken back.
    pub fn sent(&self) -> bool {
        self.sent
    }

    fn waits(&self, now: u64) -> bool {
        self.away || self.held || now < self.not_before
    }

    /// Fixes what will leave: `epoch` is that of the connection, and one that never left takes
    /// it over. True if something is another now. **Write it down then, and call
    /// [`leave`](Self::leave) only once that is on the disk.**
    pub fn begin(&mut self, epoch: i64, now: u64) -> bool {
        if self.waits(now) || self.sent {
            return false;
        }
        self.work.once().epoch = epoch;
        self.sent = true;
        true
    }

    /// The request, if it leaves now.
    pub fn leave(&mut self, now: u64) -> Option<&Work> {
        if self.waits(now) || !self.sent {
            return None;
        }
        self.away = true;
        Some(&self.work)
    }

    /// Both at once, for a client that keeps nothing.
    pub fn next(&mut self, epoch: i64, now: u64) -> Option<&Work> {
        self.begin(epoch, now);
        self.leave(now)
    }

    /// The answer, or `Err(None)` if there was none.
    pub fn answered(&mut self, answer: Result<Saved, Option<&Failure>>, now: u64) -> Outcome {
        self.away = false;
        let trouble = match answer {
            Ok(saved) => return Outcome::Saved { saved },
            Err(failure) => Trouble::of(failure),
        };
        match trouble {
            Trouble::Later(said) => {
                self.tries += 1;
                self.not_before = again(self.tries, said, now);
                Outcome::Later(self.not_before)
            }
            Trouble::Epoch => {
                // The server knows for certain that nothing was done, so it is new again.
                self.sent = false;
                Outcome::Later(now)
            }
            Trouble::SignIn => {
                self.held = true;
                Outcome::SignIn
            }
            Trouble::Gone => Outcome::Gone,
            Trouble::Moved(why) => Outcome::Moved(why),
            Trouble::Refused(why) => Outcome::Refused(why),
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
    use aulora_api::{Code, Id};

    fn saving() -> Saving {
        Saving::new(Work::Save(Save {
            file: Id::new("f").unwrap(),
            once: Once {
                save: Id::new("s1").unwrap(),
                epoch: 0,
            },
            base: 3,
            upload: Id::new("u").unwrap(),
        }))
    }

    /// The ID and the epoch that leave.
    fn sent(saving: &mut Saving, epoch: i64, now: u64) -> Option<(String, i64)> {
        match saving.next(epoch, now)? {
            Work::Save(save) => Some((save.once.save.to_string(), save.once.epoch)),
            other => panic!("{other:?}"),
        }
    }

    fn saved() -> Saved {
        Saved {
            revision: 4,
            head: 4,
            conflict: None,
            fork: None,
        }
    }

    #[test]
    fn a_save_without_an_answer_goes_again_under_the_same_id_and_epoch() {
        let mut saving = saving();
        assert_eq!(sent(&mut saving, 5, 0), Some(("s1".into(), 5)));
        assert_eq!(sent(&mut saving, 5, 0), None, "it is on its way");
        assert_eq!(saving.answered(Err(None), 0), Outcome::Later(1000));
        assert_eq!(sent(&mut saving, 6, 999), None);
        // Another epoch by now, and it still names its own.
        assert_eq!(sent(&mut saving, 6, 1000), Some(("s1".into(), 5)));
        let done = saving.answered(Ok(saved()), 1000);
        assert_eq!(done, Outcome::Saved { saved: saved() });
    }

    #[test]
    fn it_survives_a_restart_and_can_have_been_done() {
        let mut old = saving();
        sent(&mut old, 5, 0);
        let text = serde_json::to_string(&old).unwrap();
        let mut new: Saving = serde_json::from_str(&text).unwrap();
        assert!(new.sent());
        assert_eq!(sent(&mut new, 9, 0), Some(("s1".into(), 5)));
    }

    #[test]
    fn an_ended_epoch_makes_it_new() {
        let mut saving = saving();
        sent(&mut saving, 5, 0);
        let ended = failure(Code::Expired);
        assert_eq!(saving.answered(Err(Some(&ended)), 7), Outcome::Later(7));
        assert!(!saving.sent());
        assert_eq!(sent(&mut saving, 9, 7), Some(("s1".into(), 9)));
    }

    #[test]
    fn it_waits_for_a_sign_in_and_ends_with_a_refusal() {
        let mut saving = saving();
        sent(&mut saving, 5, 0);
        let out = failure(Code::SignInRequired);
        assert_eq!(saving.answered(Err(Some(&out)), 0), Outcome::SignIn);
        assert_eq!(sent(&mut saving, 5, 1 << 40), None);
        saving.go_on();
        assert!(sent(&mut saving, 5, 0).is_some());
        for (code, expected) in [
            (Code::Conflict, Outcome::Moved("why".into())),
            (Code::Invalid, Outcome::Refused("why".into())),
            (Code::NotFound, Outcome::Gone),
        ] {
            assert_eq!(saving.answered(Err(Some(&failure(code))), 0), expected);
        }
    }
}
