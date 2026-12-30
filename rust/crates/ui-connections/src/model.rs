//! What all tabs and windows of one account share: its services, run on the account that the
//! app gives.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use aulora_account::{Accounts, Now};
use aulora_api::{Failure, Id, identity::Return};
use aulora_client_chat::outbox::Posted;
use aulora_client_connections::{calendar::Key, day::local};
use aulora_connections::{Cabinet, Order, Say, Services, Step};
use aulora_feature::Access;
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, SharedString, Subscription, Task, Window,
};
use jiff::{Timestamp, tz::TimeZone};

pub struct Model {
    access: Access,
    /// Nothing once nobody is signed in there any more.
    services: Option<Services>,
    /// Goes to the store's thread with each job.
    cabinet: Option<Arc<Mutex<Cabinet>>>,
    posted: Vec<Posted>,
    /// What was said last. It stays until something else happens.
    notice: Option<SharedString>,
    /// The refused comment that somebody may send under this other name, until they say so.
    question: Option<(Id, String)>,
    /// The event that it reminds of.
    soon: Option<Key>,
    zone: TimeZone,
    wake: Option<Task<()>>,
    _hears: [Subscription; 2],
}

impl EventEmitter<Say> for Model {}

/// How far a zone's clocks are ahead of UTC at a moment.
fn offset_of(zone: &TimeZone, at: i64) -> i64 {
    let at = Timestamp::from_millisecond(at);
    at.map_or(0, |at| i64::from(zone.to_offset(at).seconds()) * 1000)
}

impl Model {
    /// The one of this account.
    pub fn open(access: &Access, cx: &mut App) -> Entity<Self> {
        let own = access.clone();
        access.share("connections", cx, move |cx| Self::new(own, cx))
    }

    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let hears = [
            access.hear(cx, |this, told, cx| {
                // Each run draws the window again, and most of this is about conversations.
                let services = this.services.as_ref();
                if !services.is_some_and(|services| services.concerns(told)) {
                    return;
                }
                this.drive(cx, |services, accounts, now| {
                    services.told(accounts, told, now)
                });
            }),
            access.watch(cx, |this, cx| {
                if this.access.workspace(cx).is_none() {
                    // Nothing of an account outlives it.
                    (this.services, this.notice, this.wake) = (None, None, None);
                }
                this.follow_outbox(cx);
                cx.notify();
            }),
        ];
        let me = access
            .workspace(cx)
            .map(|account| account.kept.user.clone());
        let mut this = Self {
            access: access.clone(),
            services: None,
            cabinet: me.as_ref().map(|me| Arc::new(Mutex::new(Cabinet::new(me)))),
            posted: vec![],
            notice: None,
            question: None,
            soon: None,
            zone: TimeZone::system(),
            wake: None,
            _hears: hears,
        };
        if let Some(me) = me {
            let number = access.number();
            let made = access.run(cx, |accounts, now| {
                let (services, mut step) = Services::new(accounts, number, me, Return::App, now);
                let dos = std::mem::take(&mut step.dos);
                ((services, step), dos)
            });
            if let Some((services, step)) = made {
                this.services = Some(services);
                this.follow(step, cx);
                this.follow_outbox(cx);
            }
        }
        this
    }

    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Nothing once the account is gone, and then nothing of it may be shown.
    pub fn services(&self, cx: &App) -> Option<&Services> {
        self.access.workspace(cx)?;
        self.services.as_ref()
    }

    /// Also for an account that nobody can use right now, because its words are still here.
    pub fn unsaved_mark(&self) -> Option<u64> {
        self.services.as_ref()?.unsaved_mark()
    }

    /// The same for what only the memory has.
    pub fn unwritten_mark(&self) -> Option<u64> {
        self.services.as_ref()?.unwritten_mark()
    }

    pub fn unwritten_words(&self) -> Vec<String> {
        let services = self.services.as_ref();
        services.map(Services::unwritten_words).unwrap_or_default()
    }

    pub fn notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// The name of the reader's time zone, for new events.
    pub fn zone(&self) -> &str {
        self.zone.iana_name().unwrap_or("Etc/UTC")
    }

    pub fn offset(&self) -> impl Fn(i64) -> i64 + use<> {
        let zone = self.zone.clone();
        move |at| offset_of(&zone, at)
    }

    /// Runs one call of the services, and does what comes of it.
    pub fn drive(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Services, &mut Accounts, Now) -> Step,
    ) {
        let Some(services) = &mut self.services else {
            return;
        };
        let step = self.access.run(cx, |accounts, now| {
            let mut step = call(services, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        if let Some(step) = step {
            self.follow(step, cx);
        }
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        for job in step.jobs {
            let Some(cabinet) = self.cabinet.clone() else {
                continue;
            };
            let work = move |store: &mut aulora_storage::Store| {
                let mut cabinet = cabinet.lock().unwrap_or_else(PoisonError::into_inner);
                cabinet.run(store, job)
            };
            let done = self.access.store(work, cx);
            cx.spawn(async move |this, cx| {
                if let Some(back) = done.await {
                    let _ = this.update(cx, |this, cx| {
                        this.drive(cx, |services, accounts, now| {
                            services.back(accounts, vec![back], now)
                        });
                    });
                }
            })
            .detach();
        }
        for order in step.orders {
            match order {
                Order::Post(posting) => {
                    let op = posting.id.clone();
                    let done = self.access.order(posting, cx);
                    cx.spawn(async move |this, cx| {
                        let result = done.await;
                        let _ = this.update(cx, |this, cx| {
                            this.drive(cx, |services, accounts, now| {
                                services.written(accounts, &op, result, now)
                            });
                        });
                    })
                    .detach();
                }
                Order::Again(op) => self.access.try_again(op, cx),
                Order::GiveUp(op) => self.access.give_up(op, cx),
            }
        }
        let quiet = step.says.is_empty();
        for say in step.says {
            match &say {
                Say::Tell(words) => (self.notice, self.soon) = (Some(words.clone().into()), None),
                Say::Remind(entry) => {
                    let (offset, now) = (self.offset(), self.access.server_time(cx));
                    let words = entry.words(local(now, &offset).0, &offset);
                    self.notice = Some(format!("Soon: {words}").into());
                    self.soon = Some(entry.key.clone());
                }
                Say::Forget(entry) if self.soon.as_ref() == Some(&entry.key) => {
                    (self.notice, self.soon) = (None, None);
                }
                _ => {}
            }
            cx.emit(say);
        }
        self.wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let timer = cx.background_executor().timer(Duration::from_millis(after));
                timer.await;
                let _ = this.update(cx, |this, cx| this.drive(cx, Services::tick));
            })
        });
        if !quiet {
            cx.notify();
        }
    }

    fn follow_outbox(&mut self, cx: &mut Context<Self>) {
        if self.access.posted(cx) == self.posted.as_slice() {
            return;
        }
        let posted = self.access.posted(cx).to_vec();
        self.posted.clone_from(&posted);
        self.drive(cx, |services, accounts, now| {
            services.outbox(accounts, &posted, now)
        });
    }

    /// The same for a change that has a form. The ID is for [`Model::ended`].
    pub fn fill_in(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Services, &mut Accounts, Now) -> (Option<Id>, Step),
    ) -> Option<Id> {
        let mut sent = None;
        self.drive(cx, |services, accounts, now| {
            let (op, step) = call(services, accounts, now);
            sent = op;
            step
        });
        sent
    }

    /// What came of such a change, once.
    pub fn ended(&mut self, op: &Id) -> Option<Result<serde_json::Value, Failure>> {
        self.services.as_mut()?.ended(op)
    }

    pub fn tell(&mut self, words: String, cx: &mut Context<Self>) {
        self.notice = Some(words.into());
        cx.notify();
    }

    pub fn question(&self) -> Option<&(Id, String)> {
        self.question.as_ref()
    }

    pub fn ask(&mut self, op: Id, name: String, cx: &mut Context<Self>) {
        self.question = Some((op, name));
        cx.notify();
    }

    pub fn stop_asking(&mut self, cx: &mut Context<Self>) {
        self.question = None;
        cx.notify();
    }

    pub fn hush(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }
}

/// What a press does with the services.
pub fn press(
    model: &Entity<Model>,
    call: impl Fn(&mut Services, &mut Accounts, Now) -> Step + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let model = model.clone();
    move |_, _, cx| {
        model.update(cx, |model, cx| {
            (model.notice, model.question) = (None, None);
            model.drive(cx, &call);
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_knows_its_summer() {
        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        // 1 January and 1 July 2027.
        assert_eq!(offset_of(&berlin, 1_798_761_600_000), 3_600_000);
        assert_eq!(offset_of(&berlin, 1_814_400_000_000), 7_200_000);
    }
}
