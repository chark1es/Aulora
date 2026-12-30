//! What features get from the accounts, through `aulora-feature`.
use super::{People, id_of};
use aulora_account::{Accounts, Now, now};
use aulora_api::identity::Me;
use aulora_client_chat::outbox::Posted;
use aulora_feature::{Backend, Decide, Order, Work};
use aulora_storage::Store;
use gpui::{App, Context, SharedString, WeakEntity};

/// The accounts live as long as the app.
pub(super) struct Behind(pub WeakEntity<People>);

impl Behind {
    fn people<'a>(&self, cx: &'a App) -> Option<&'a People> {
        Some(self.0.upgrade()?.read(cx))
    }

    fn update(&self, cx: &mut App, f: impl FnOnce(&mut People, &mut Context<People>)) {
        // Fails only once the app is ending.
        let _ = self.0.update(cx, f);
    }
}

impl Backend for Behind {
    fn number(&self, server: &str, cx: &App) -> Option<u64> {
        let account = self.people(cx)?.account(server)?;
        Some(account.number)
    }

    fn server(&self, number: u64, cx: &App) -> Option<SharedString> {
        id_of(self.people(cx)?.accounts().account(number)?)
    }

    fn accounts<'a>(&self, cx: &'a App) -> Option<&'a Accounts> {
        Some(self.people(cx)?.accounts())
    }

    fn me<'a>(&self, number: u64, cx: &'a App) -> Option<&'a Me> {
        self.people(cx)?.me(number)
    }

    fn now(&self, _: &App) -> Now {
        now()
    }

    fn decide(&self, decide: Decide<'_>, cx: &mut App) {
        self.update(cx, |people, cx| people.decide(decide, cx));
    }

    fn store(&self, number: u64, work: Work, cx: &mut App) {
        self.update(cx, |people, _| {
            let risks = people.risks.clone();
            let answer = super::Answer::to(&people.unheard, &people.heard);
            let work = move |store: &mut Store| {
                work(store);
                super::note_risks(&risks, number, store);
            };
            people.desk.store(number, work, move |()| drop(answer));
        });
    }

    fn posted<'a>(&self, number: u64, cx: &'a App) -> &'a [Posted] {
        let talking = self.people(cx).and_then(|it| it.talking.get(&number));
        talking.map(|it| it.talks.posted()).unwrap_or_default()
    }

    fn order(&self, number: u64, order: Order, cx: &mut App) {
        self.update(cx, |people, cx| {
            people.talk(number, cx, |talks, accounts, now| match order {
                Order::Post(posting) => talks.post(posting, now),
                Order::Again { failed, id } => talks.retry(accounts, failed, id, now),
                Order::GiveUp(id) => talks.discard(accounts, id, now),
            });
        });
    }
}
