//! The people of each workspace, as `aulora-people` keeps them for every native app.
use super::People;
use aulora_account::{Accounts, Now};
use aulora_api::Id;
use aulora_people::{Offer, People as Known, Say, Step};
use gpui::{Context, EventEmitter, Task};
use std::time::Duration;

/// Those of one account.
pub(super) struct Knows {
    known: Known,
    wake: Option<Task<()>>,
}

impl Knows {
    pub fn new(number: u64) -> Self {
        Self {
            known: Known::new(number),
            wake: None,
        }
    }
}

/// What came of a conversation that someone wanted to start with this account.
pub struct Started {
    pub number: u64,
    /// Nothing if it didn't work. A notice says why.
    pub channel: Option<Id>,
}
impl EventEmitter<Started> for People {}

impl People {
    pub fn known(&self, number: u64) -> Option<&Known> {
        Some(&self.talking.get(&number)?.knows.known)
    }

    /// Lets a view use them, or change something about them.
    pub fn know(
        &mut self,
        number: u64,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Known, &mut Accounts, Now) -> Step,
    ) {
        self.follow_known(number, cx, call);
        cx.notify();
    }

    /// Does what a conversation's options offer. Ask [`Offer::question`] first.
    pub fn take_offer(&mut self, number: u64, channel: &Id, offer: Offer, cx: &mut Context<Self>) {
        self.know(number, cx, |known, accounts, now| {
            known.act(accounts, channel, offer, now)
        });
    }

    /// The same without drawing anything again, for what the accounts tell.
    pub(super) fn follow_known(
        &mut self,
        number: u64,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Known, &mut Accounts, Now) -> Step,
    ) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let knows = &mut talking.knows;
        let (did, dos) = self.desk.ask(|accounts, now| {
            let mut step = call(&mut knows.known, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        knows.wake = did.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let pause = Duration::from_millis(after);
                cx.background_executor().timer(pause).await;
                let _ = this.update(cx, |this, cx| this.know(number, cx, Known::tick));
            })
        });
        for say in did.says {
            match say {
                Say::Open(channel) => cx.emit(Started {
                    number,
                    channel: Some(channel),
                }),
                Say::Tell(text) => {
                    self.say(&text, cx);
                    cx.emit(Started {
                        number,
                        channel: None,
                    });
                }
                // Nothing here shows notes about people yet, so there are none.
                Say::Saved(_) | Say::Lost(_) => {}
            }
        }
        self.follow(dos, cx);
    }
}
