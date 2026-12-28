//! Runs the notices of all accounts, once for the whole app.

use std::{collections::BTreeMap, mem, rc::Rc, time::Duration};

use aulora_account::{Accounts, Now, Told};
use aulora_client_chat::unread::Total;
use aulora_client_notices::{
    Choices, Chosen, Cue, Edit, Inbox, Kind, Notice, Notices, Place, Scope, Settings, Step, View,
};
use aulora_feature::{accounts, decide, hear_all, hear_notices, hear_taken_back, now, numbered};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task};
use jiff::tz::TimeZone;

use crate::{System, time};

/// How often a call rings.
const RING: Duration = Duration::from_secs(3);

/// Someone clicked on a notice. Go there: see [`way`](crate::way).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub account: u64,
    pub place: Place,
}

impl EventEmitter<Opened> for Model {}

/// Observe it to draw what it has.
pub struct Model {
    notices: Notices,
    system: Rc<dyn System>,
    front: Vec<View>,
    zone: i32,
    /// How many tabs show the list of an account.
    lists: BTreeMap<u64, usize>,
    /// What the system shows, from this run of the app.
    shown: Vec<String>,
    /// A notice that someone clicked on before it was known here where it leads.
    clicked: Option<String>,
    /// Calls that ring now.
    rings: Vec<String>,
    ringing: Option<Task<()>>,
    wake: Option<Task<()>>,
    _hears: [Option<Subscription>; 3],
}

impl Model {
    pub(crate) fn start(settings: Settings, system: Rc<dyn System>, cx: &mut App) -> Entity<Self> {
        let zone = time::ahead(&TimeZone::system());
        cx.new(|cx| Self {
            notices: Notices::new(settings, zone),
            system,
            front: vec![],
            zone,
            lists: BTreeMap::new(),
            shown: vec![],
            clicked: None,
            rings: vec![],
            ringing: None,
            wake: None,
            _hears: [
                hear_all(cx, |this: &mut Self, told: &Told, cx| {
                    this.look_around(cx);
                    let told = std::slice::from_ref(told);
                    this.drive(cx, |notices, accounts, now| {
                        notices.told(accounts, told, now)
                    });
                }),
                hear_notices(cx, |this: &mut Self, notice, cx| {
                    this.look_around(cx);
                    let route = notice.route.to_string();
                    this.drive(cx, |notices, accounts, now| {
                        let (title, words) = (&notice.title, &notice.words);
                        notices.tell(accounts, notice.number, &route, title, words, now)
                    });
                }),
                hear_taken_back(cx, |this: &mut Self, taken, cx| {
                    let route = taken.route.to_string();
                    this.drive(cx, |notices, accounts, now| {
                        notices.take_back(accounts, taken.number, &route, now)
                    });
                }),
            ],
        })
    }

    /// The accounts know something new that nobody told.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.drive(cx, |notices, accounts, now| {
            notices.told(accounts, &[], now)
        });
    }

    /// Whether the accounts know something that this doesn't. It is quick, so ask it before
    /// [`Self::look`], which changes the accounts itself.
    pub fn is_behind(&self, accounts: &Accounts) -> bool {
        self.notices.is_behind(accounts)
    }

    /// Another window has the focus, or shows something else.
    pub fn look_around(&mut self, cx: &mut Context<Self>) {
        let front = self.system.clone().front(cx);
        if let Some(front) = front.filter(|front| *front != self.front) {
            self.front.clone_from(&front);
            self.drive(cx, |notices, accounts, now| {
                notices.front(accounts, front, now)
            });
        }
        let zone = time::ahead(&TimeZone::system());
        if zone != self.zone {
            self.zone = zone;
            self.drive(cx, |notices, accounts, now| {
                notices.zone(accounts, zone, now)
            });
        }
    }

    /// Someone clicked on a notice. [`Opened`] says where it leads, at once or as soon as the
    /// store has said it. Nothing if nobody is signed in there any more.
    pub fn clicked(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut found = None;
        self.drive(cx, |notices, accounts, now| {
            let (place, step) = notices.touched(accounts, id, now);
            found = place;
            step
        });
        self.clicked = match found {
            Some((account, place)) => {
                cx.emit(Opened { account, place });
                None
            }
            None => Some(id.to_owned()),
        };
    }

    /// The app ends. A click on a notice couldn't lead anywhere then, so they go too. The next
    /// start doesn't announce them again.
    pub fn close(&mut self, cx: &mut App) {
        self.ringing = None;
        for id in mem::take(&mut self.shown) {
            self.system.hide(&id, cx);
        }
    }

    /// This person doesn't want to answer the call.
    pub fn declined(&mut self, account: u64, call: &aulora_api::Id, cx: &mut Context<Self>) {
        self.drive(cx, |notices, accounts, now| {
            notices.declined(accounts, account, call, now)
        });
    }

    fn drive(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Notices, &mut Accounts, Now) -> Step,
    ) {
        let notices = &mut self.notices;
        let step = decide(cx, |accounts, now| {
            let mut step = call(notices, accounts, now);
            let dos = mem::take(&mut step.dos);
            (step, dos)
        });
        if let Some(step) = step {
            self.follow(step, cx);
        }
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        for job in step.jobs {
            let Some(access) = numbered(job.account, cx) else {
                continue;
            };
            let done = access.store(move |store| job.run(store), cx);
            cx.spawn(async move |this, cx| {
                if let Some(Some(back)) = done.await {
                    let _ = this.update(cx, |this, cx| {
                        this.drive(cx, |notices, accounts, now| {
                            notices.back(accounts, back, now)
                        });
                        if let Some(id) = this.clicked.take() {
                            this.clicked(&id, cx);
                        }
                    });
                }
            })
            .detach();
        }
        let system = self.system.clone();
        for id in &step.hides {
            system.hide(id, cx);
        }
        self.rings.retain(|id| !step.hides.contains(id));
        self.shown.retain(|id| !step.hides.contains(id));
        for notice in &step.shows {
            self.show(notice, cx);
        }
        if self.rings.is_empty() {
            self.ringing = None;
        }
        for words in &step.says {
            system.tell(words, cx);
        }
        self.wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let after = Duration::from_millis(after);
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| {
                    this.look_around(cx);
                    this.drive(cx, Notices::tick);
                });
            })
        });
        if step.changed {
            self.count(cx);
            cx.notify();
        }
    }

    fn show(&mut self, notice: &Notice, cx: &mut Context<Self>) {
        let system = self.system.clone();
        system.show(notice, cx);
        self.shown.retain(|id| *id != notice.id);
        self.shown.push(notice.id.clone());
        let Some(cue) = notice.cue else { return };
        system.play(cue, self.settings().sounds.volume, cx);
        if notice.kind != Kind::Ring {
            return;
        }
        self.rings.push(notice.id.clone());
        self.ringing.get_or_insert_with(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(RING).await;
                    let rings = this.update(cx, |this, cx| {
                        let sounds = this.settings().sounds;
                        // Someone may have switched it off meanwhile.
                        if sounds.has(Cue::Ring) {
                            this.system.clone().play(Cue::Ring, sounds.volume, cx);
                        }
                    });
                    if rings.is_err() {
                        return;
                    }
                }
            })
        });
    }

    fn count(&self, cx: &mut Context<Self>) {
        let all = accounts(cx).map(Accounts::all).unwrap_or_default();
        let numbers: Vec<u64> = all.iter().map(|own| own.number).collect();
        let badge = with_now(cx, |accounts, now| self.notices.badge(accounts, now));
        self.system.badge(badge.unwrap_or_default(), cx);
        for number in numbers {
            self.system.count(number, cx);
        }
    }

    // What the screens show.

    pub fn settings(&self) -> &Settings {
        self.notices.settings()
    }

    /// What is chosen for this device. It is kept at once.
    pub fn set(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let mut settings = self.settings().clone();
        change(&mut settings);
        if settings == *self.settings() {
            return;
        }
        self.system.clone().keep(&settings, cx);
        self.drive(cx, |notices, accounts, now| {
            notices.set(accounts, settings, now)
        });
    }

    /// Lets someone hear what a sound is like, whatever is switched on.
    pub fn preview(&self, cue: Cue, cx: &mut App) {
        self.system.play(cue, self.settings().sounds.volume, cx);
    }

    /// How much waits in one account.
    pub fn waiting(&self, account: u64, cx: &App) -> Total {
        let total = with_now(cx, |accounts, now| {
            self.notices.waiting(accounts, account, now)
        });
        total.unwrap_or_default()
    }

    pub fn inbox(&self, account: u64, cx: &App) -> Option<Inbox> {
        with_now(cx, |accounts, now| {
            self.notices.inbox(accounts, account, now)
        })?
    }

    pub fn quiet_until(&self, cx: &App) -> Option<i64> {
        with_now(cx, |_, now| self.notices.quiet_until(now))?
    }

    pub(crate) fn choices(&self, account: u64) -> Option<&Choices> {
        self.notices.choices(account)
    }

    pub(crate) fn chosen(&self, account: u64, scope: &Scope, cx: &App) -> Option<Chosen> {
        let access = numbered(account, cx)?;
        let now = access.server_time(cx);
        let choices = self.choices(account)?;
        choices.of(&access.workspace(cx)?.lists, scope, now)
    }

    pub(crate) fn choose(&mut self, account: u64, edit: &Edit, cx: &mut Context<Self>) {
        self.drive(cx, |notices, accounts, now| {
            notices.choose(accounts, account, edit, now)
        });
    }

    /// A tab begins to show the list of an account, or ends.
    pub(crate) fn list(&mut self, account: u64, opens: bool, cx: &mut Context<Self>) {
        let count = self.lists.entry(account).or_default();
        let before = *count > 0;
        *count = if opens {
            *count + 1
        } else {
            count.saturating_sub(1)
        };
        let open = *count > 0;
        if open != before {
            self.drive(cx, |notices, accounts, now| {
                notices.list(accounts, account, open, now)
            });
        }
    }

    pub(crate) fn see(&mut self, account: u64, entry: &str, cx: &mut Context<Self>) {
        self.drive(cx, |notices, accounts, now| {
            notices.see(accounts, account, entry, now)
        });
    }

    pub(crate) fn see_all(&mut self, account: u64, cx: &mut Context<Self>) {
        self.drive(cx, |notices, accounts, now| {
            notices.see_all(accounts, account, now)
        });
    }
}

fn with_now<R>(cx: &App, read: impl FnOnce(&Accounts, Now) -> R) -> Option<R> {
    Some(read(accounts(cx)?, now(cx)?))
}
