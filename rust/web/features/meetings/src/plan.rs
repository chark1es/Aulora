//! A new meeting on its way to the server. The form for it is a part of its own, and this goes on
//! without it, also after the page was loaded again.
//!
//! The server does the same operation only once. So for as long as nobody knows what came of it, the
//! same one goes again, and nobody changes the form that it was made of.
use crate::{Hosted, Known, model::Draft};
use aulora_api::{Id, meetings::CreateMeeting};
use aulora_client_connections::meeting::Form;
use aulora_web_identity::{End, Once};
use aulora_web_shell::{Draft as Kept, Route, Shell, UNSETTLED, UNSTORED};
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const UNSURE: &str =
    "Aulora doesn’t know whether it was planned. Look for it before you plan it again.";
const UNANSWERED: &str = "The server hasn’t answered yet. This page asks again by itself, and the \
                          meeting is planned only once.";

/// The form and what was made of it are stored together, so that neither is ever there alone.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rough {
    pub form: Form,
    /// The links for guests are shown once it is planned.
    pub guests: bool,
    /// It is on its way to the server, which can have it already.
    once: Option<Once>,
}

/// Belongs to one account.
#[derive(Clone, Copy)]
pub struct NewMeeting {
    shell: Shell,
    known: Known,
    /// What the dialog of the form is open for.
    asked: RwSignal<Option<Draft>>,
    kept: Kept,
    /// Nothing before it is sent. After a refusal it stays until its form is closed.
    pub rough: RwSignal<Option<Rough>>,
    pub problem: RwSignal<Option<String>>,
    /// Where somebody was when they sent it from this page.
    from: StoredValue<Option<Route>>,
    sending: RwSignal<bool>,
    /// Somebody looks again in a moment, and how often that was so.
    waits: StoredValue<bool>,
    tries: StoredValue<u32>,
}

impl NewMeeting {
    /// It ends with its owner. Then whoever comes back goes on with what is stored.
    pub fn new(shell: Shell, known: Known, asked: RwSignal<Option<Draft>>) -> Self {
        let user = shell.user().get_untracked();
        let stream = format!("user:{}", user.as_ref().map(Id::as_str).unwrap_or_default());
        let kept = Kept::new(shell, stream, "meetings.plan".into());
        let new = Self {
            shell,
            known,
            asked,
            kept,
            rough: RwSignal::new(None),
            problem: RwSignal::new(None),
            from: StoredValue::new(None),
            sending: RwSignal::new(false),
            waits: StoredValue::new(false),
            tries: StoredValue::new(0),
        };
        // One from before the page was loaded again. This browser can say late what it has. That
        // comes first then, and what was written meanwhile stands behind it.
        Effect::new(move |_| {
            let text = kept.text.get();
            if text.is_empty() || text == new.words() {
                return;
            }
            let first = text.split("\n\n").next().unwrap_or_default();
            // One from another version can't be read, and is of no use.
            if let Some(rough) = aulora_api::decode(first.as_bytes()) {
                new.rough.set(Some(rough));
                new.write_down();
                new.leave(false);
            }
        });
        new
    }

    /// Nobody may change it now, or send another one of it. Tracks it.
    pub fn is_leaving(self) -> bool {
        let leaves = |rough: &Option<Rough>| rough.as_ref().is_some_and(|one| one.once.is_some());
        self.rough.try_with(leaves) == Some(true)
    }

    /// Sends what somebody wrote. `create` is made of `form`.
    pub fn send(self, form: Form, guests: bool, create: &CreateMeeting) {
        if untrack(|| self.is_leaving()) {
            return;
        }
        let once = Some(Once::new(self.shell, create));
        self.from.set_value(self.shell.route().get_untracked());
        self.tries.set_value(0);
        self.problem.set(None);
        self.rough.set(Some(Rough { form, guests, once }));
        self.leave(true);
    }

    /// The form is gone. What was refused goes with it, like everything that wasn't sent.
    pub fn closed(self) {
        if self.rough.is_disposed() || untrack(|| self.is_leaving()) {
            return;
        }
        self.rough.set(None);
        self.problem.set(None);
        self.write_down();
    }

    fn words(self) -> String {
        let text = self.rough.with_untracked(|rough| {
            let rough = rough.as_ref()?;
            serde_json::to_string(rough).ok()
        });
        text.unwrap_or_default()
    }

    fn write_down(self) {
        let (kept, text) = (self.kept.text, self.words());
        if kept.with_untracked(|there| *there != text) {
            kept.set(text);
        }
    }

    fn is_open(self) -> bool {
        self.asked
            .with_untracked(|asked| matches!(asked, Some(Draft::New(..))))
    }

    /// Sends what is marked for it. A new one doesn't leave before this browser has it: after a
    /// crash nobody would know of it, and somebody would plan the meeting a second time. Until that
    /// is certain, nobody takes it back either: the next start can find it, and sends it.
    fn leave(self, is_new: bool) {
        let once = self
            .rough
            .with_untracked(|rough| rough.as_ref().and_then(|rough| rough.once.clone()));
        let Some(once) = once.filter(|_| !self.sending.get_untracked()) else {
            return;
        };
        let shell = self.shell;
        if once.is_old(shell) {
            return self.back(UNSURE.into());
        }
        self.sending.set(true);
        self.write_down();
        let stored = self.kept.stores();
        // An older one can have left already, so nobody says that of it.
        if is_new && stored.is_none() {
            self.sending.set(false);
            return self.back(UNSTORED.into());
        }
        spawn_local(async move {
            if let Some(stored) = stored
                && !stored.is_quick().await
            {
                if !self.asked.is_disposed() && !self.is_open() {
                    shell.tell(format!("Your meeting isn’t planned yet. {UNSETTLED}"));
                }
                self.problem.try_set(Some(UNSETTLED.into()));
                stored.ends().await;
                self.problem.try_set(None);
            }
            // It goes on when they are back.
            if self.rough.is_disposed() {
                return;
            }
            let end = once.run(shell).await;
            // Then whoever comes back goes on with it.
            if self.sending.try_set(false).is_some() {
                return;
            }
            match end {
                End::Done(output) => self.done(aulora_api::read(&output)),
                End::Refused(why) => self.back(why),
                End::Unclear => self.later(),
            }
        });
    }

    /// It isn't on its way any more, so somebody can change it.
    fn back(self, why: String) {
        let mut title = String::new();
        self.rough.update(|rough| {
            if let Some(rough) = rough {
                rough.once = None;
                title.clone_from(&rough.form.title);
            }
        });
        self.write_down();
        if !self.is_open() {
            let title = title.trim();
            self.shell
                .tell(format!("Your new meeting “{title}” needs you. {why}"));
        }
        self.problem.set(Some(why));
    }

    fn done(self, meeting: Option<Id>) {
        let guests = self
            .rough
            .with_untracked(|rough| rough.as_ref().is_some_and(|rough| rough.guests));
        self.rough.set(None);
        self.problem.set(None);
        self.write_down();
        if self.is_open() {
            self.asked.set(None);
        }
        let Some(meeting) = meeting else {
            return self.shell.tell(UNSURE);
        };
        if guests {
            let hosted = Hosted::Meeting(meeting.clone());
            self.known.guests.set(Some(hosted));
        }
        self.shell.say("Your meeting is planned");
        // Only for whoever is still where they sent it.
        let from = self.from.get_value();
        self.from.set_value(None);
        if from.is_some() {
            self.shell.follow(from.as_ref(), &Route::Meeting(meeting));
        }
    }

    /// Looks again in a moment, and each time a bit later.
    fn later(self) {
        self.problem.set(Some(UNANSWERED.into()));
        if self.waits.get_value() {
            return;
        }
        self.waits.set_value(true);
        let tries = self.tries.get_value();
        self.tries.set_value(tries + 1);
        let pause = (3_u64 << tries.min(7)).min(300);
        let again = move || {
            if !self.waits.is_disposed() {
                self.waits.set_value(false);
                self.leave(false);
            }
        };
        set_timeout(again, Duration::from_secs(pause));
    }
}
