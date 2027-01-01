//! What the server knows about the signed-in account itself.
use aulora_api::identity::{GetMe, Me};
use aulora_web_shell::{Shared, Shell};
use aulora_web_ui::Latest;
use leptos::{prelude::*, task::spawn_local};
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Account {
    shell: Shell,
    me: Shared<Option<Me>>,
    asked: Latest,
}

thread_local! {
    static ACCOUNT: Cell<Option<Account>> = const { Cell::new(None) };
}

pub(crate) fn begin(shell: Shell) {
    let account = Account {
        shell,
        me: Shared::new(None),
        asked: Latest::default(),
    };
    ACCOUNT.set(Some(account));
    let user = shell.account();
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        account.me.set(None);
        if user.get().is_some() {
            account.refresh();
        }
    });
}

/// The page has one. It is empty while nobody is signed in.
pub fn account() -> Account {
    ACCOUNT.get().expect("begin ran first")
}

impl Account {
    pub fn me(&self) -> Signal<Option<Me>> {
        self.me.signal()
    }

    /// Asks again, after a change.
    pub fn refresh(&self) {
        let account = *self;
        let asked = account.asked.begin();
        spawn_local(async move {
            let Ok(found) = account.shell.http().ask(&GetMe {}).await else {
                return;
            };
            // Someone else can have signed in meanwhile.
            let same = |user: &Option<aulora_api::Id>| user.as_ref() == Some(&found.user);
            // What was asked before the last change can still say what was there before that. It is
            // only better than nothing.
            let is_news =
                account.asked.is_last(asked) || account.me.with_untracked(Option::is_none);
            if is_news && account.shell.user().with_untracked(same) {
                account.me.set(Some(found));
            }
        });
    }
}
