//! The settings of one account, for all tabs and windows that show some of them.

use std::time::Duration;

use aulora_account::{Accounts, Now, Told};
use aulora_api::Id;
use aulora_feature::Access;
use aulora_settings::{Field, Page, Say, Settings, Step};
use gpui::{App, Context, Entity, EventEmitter, Subscription, Task};

pub(crate) struct Model {
    pub access: Access,
    pub settings: Settings,
    /// How many tabs there are. With the last one goes what isn't saved.
    pub views: usize,
    wake: Option<Task<()>>,
    _hears: Subscription,
    _watches: Subscription,
}

impl EventEmitter<Say> for Model {}

impl Model {
    pub fn of(access: &Access, cx: &mut App) -> Entity<Self> {
        let own = access.clone();
        access.share("settings", cx, move |cx| Self::new(own, cx))
    }

    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let hears = access.hear(cx, |this, told, cx| {
            if let Told::Left { .. } | Told::Lapsed { .. } = told {
                // Nobody can save anything here any more.
                let number = this.access.number();
                let left = std::mem::replace(&mut this.settings, Settings::new(number));
                let words = left.leave();
                cx.emit(Say::Lost {
                    pages: vec![],
                    words,
                });
                cx.notify();
                return;
            }
            this.drive(cx, |settings, accounts, now| {
                settings.told(accounts, told, now)
            });
        });
        // Names, roles and channels come without a step of the settings.
        let watches = access.watch(cx, |_, cx| cx.notify());
        Self {
            settings: Settings::new(access.number()),
            access,
            views: 0,
            wake: None,
            _hears: hears,
            _watches: watches,
        }
    }

    pub fn drive(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Settings, &mut Accounts, Now) -> Step,
    ) {
        let settings = &mut self.settings;
        let step = self.access.run(cx, |accounts, now| {
            let mut step = call(settings, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        // Nobody is signed in there any more.
        let Some(step) = step else { return };
        self.wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let after = Duration::from_millis(after);
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| this.drive(cx, Settings::tick));
            })
        });
        for say in step.says {
            cx.emit(say);
        }
        cx.notify();
    }

    pub fn write(&mut self, page: &Page, field: Field, text: String, cx: &mut Context<Self>) {
        let access = self.access.clone();
        if let Some(account) = access.workspace(cx) {
            self.settings.write(account, page, field, text);
            cx.notify();
        }
    }

    pub fn insist(&mut self, page: &Page, field: &Field, cx: &mut Context<Self>) {
        let access = self.access.clone();
        if let Some(account) = access.workspace(cx) {
            self.settings.insist(account, page, field);
            cx.notify();
        }
    }

    /// What someone is called here.
    pub fn called(&self, person: &Id, cx: &App) -> String {
        let account = self.access.workspace(cx);
        account
            .map_or("…", |account| account.lists.called(person))
            .to_owned()
    }
}
