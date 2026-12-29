//! Signing out, and other tabs that sign in or out.
//!
//! Every tab of a browser has the same session cookie, and no script can read
//! or delete it. So a tab must not go on under a cookie that another account
//! got meanwhile, and signing out isn't over until the server knows. Both are
//! said through `localStorage`, which tells the other tabs about each change
//! and outlives the page. It holds no name and no ID.
use crate::{
    Shell, own,
    shell::{Opening, Phase, Storage},
};
use aulora_api::{
    Code, Failure, Id,
    identity::{DeleteAccount, GetMe, path},
};
use aulora_storage::Error;
use aulora_web_client::log;
use aulora_web_storage::{Local, Turn};
use js_sys::Promise;
use leptos::{prelude::*, task::spawn_local};
use std::{collections::BTreeMap, time::Duration};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::StorageEvent;

/// There from the moment when someone signs out until the server has ended
/// their session. Its value is the name of the store to delete, which says no
/// more than the database's own name does.
const LEAVING: &str = "aulora.leaving";
/// There from the moment when someone deletes their account until it is known how that went,
/// also after a reload. Its value is the same as that of [`LEAVING`].
const DELETING: &str = "aulora.deleting";
/// Changes when a tab has got a new session.
const SIGNED_IN: &str = "aulora.signed-in";
const AGAIN: Duration = Duration::from_secs(5);
const SOON: Duration = Duration::from_millis(100);
/// How often a store that opened too late is deleted before that is given up.
const LATE_TRIES: usize = 5;
const REMAINS: &str = "Aulora couldn't confirm that everything stored in this browser is gone. On a \
                       shared computer, clear this site's data in the browser's settings.";

const DELETED: &str = "Your account is deleted.";
const PERHAPS: &str = "You were signed out while your account was being deleted. If you can still \
                       sign in, it wasn't deleted.";

fn read(key: &str) -> Option<String> {
    window().local_storage().ok()??.get_item(key).ok()?
}

/// False if this browser didn't take it, because it has no storage for the page or no room.
fn write(key: &str, value: Option<&str>) -> bool {
    let Ok(Some(storage)) = window().local_storage() else {
        return false;
    };
    let done = match value {
        Some(value) => storage.set_item(key, value),
        None => storage.remove_item(key),
    };
    done.is_ok()
}

/// Lets other work of the page run for a while.
pub async fn pause(time: Duration) {
    let promise = Promise::new(&mut |done, _| {
        set_timeout(
            move || {
                let _ = done.call0(&JsValue::NULL);
            },
            time,
        );
    });
    let _ = JsFuture::from(promise).await;
}

impl Shell {
    /// Signs out, in this order: the connection ends, so that nothing is sent
    /// any more. What this browser stored is deleted. Then the server ends the
    /// session. Until it has, also after a reload and in every tab, nobody
    /// gets past a page that says so, because the cookie still works.
    ///
    /// Without a place to remember that, this page does it alone, and says so.
    pub async fn sign_out(self) {
        let name = self.store_name();
        self.marked.set(write(LEAVING, Some(&name)));
        self.leave(name, None).await;
    }

    /// What the store of whoever is signed in is called, also if it couldn't be opened.
    fn store_name(&self) -> String {
        let user = self.user().get_untracked();
        let store = user.and_then(|user| Self::store_of(&user));
        store.map(|store| store.storage_name()).unwrap_or_default()
    }

    /// Asks the server once to delete this account. After that nothing of it stays in this
    /// browser, as after signing out. If the server refuses, everything stays.
    ///
    /// # Errors
    ///
    /// Why not. After [`Code::SignInRequired`] the page says by itself what happened.
    pub async fn delete_account(self) -> Result<(), Failure> {
        let name = self.store_name();
        let marked = write(DELETING, Some(&name));
        self.deleting.set_value(true);
        let sent = self.live().run(&DeleteAccount {}).await;
        self.deleting.set_value(false);
        match &sent {
            Ok(()) => {
                // The server also ends the session, and this page can have heard that first.
                let is_open = self.user().with_untracked(Option::is_some);
                if read(DELETING).is_some() || !marked && is_open {
                    self.clear(name, DELETED);
                } else {
                    self.tell(DELETED);
                }
            }
            // The page signs out by itself.
            Err(failure) if failure.code == Code::SignInRequired => {}
            // Nobody knows how it went.
            Err(failure) if matches!(failure.code, Code::Unavailable | Code::Expired) => {
                self.clear_up();
            }
            Err(_) => {
                write(DELETING, None);
            }
        }
        sent
    }

    /// Asks until the server says whether the account is still there. The next connection would
    /// say so too, but that can be hours later, and the session could end before for another
    /// reason.
    fn clear_up(&self) {
        let shell = *self;
        spawn_local(async move {
            while read(DELETING).is_some() && !shell.deleting.get_value() {
                match shell.http().ask(&GetMe {}).await {
                    Ok(_) => shell.is_still_there(),
                    // The connection hears that too, and ends the deletion.
                    Err(failure) if failure.code == Code::SignInRequired => return,
                    Err(_) => pause(AGAIN).await,
                }
            }
        });
    }

    /// The session is over. True if that was while someone deleted the account, and then
    /// everything of it goes here too.
    pub(crate) fn ends_deletion(&self) -> bool {
        // Where nothing can be remembered, this page still knows it itself.
        let own = || self.deleting.get_value().then(|| self.store_name());
        let Some(name) = read(DELETING).or_else(own) else {
            return false;
        };
        let local = self.local();
        if local.as_ref().is_some_and(|local| local.name() != name) {
            // Another account has used this browser since.
            write(DELETING, None);
            return false;
        }
        self.clear(name, PERHAPS);
        true
    }

    /// The session is good, so the account is there, unless the answer is still on its way.
    pub(crate) fn is_still_there(&self) {
        if !self.deleting.get_value() {
            write(DELETING, None);
        }
    }

    /// Signs out an account that has no session any more, and says why. Other tabs hear of it.
    fn clear(&self, name: String, why: &'static str) {
        self.marked.set(write(LEAVING, Some(&name)));
        write(DELETING, None);
        let shell = *self;
        spawn_local(async move {
            if shell.user().with_untracked(Option::is_some) {
                shell.leave(name.clone(), Some(why)).await;
                // It is empty. Nobody comes back to it, so not even its name has to stay.
                let _ = Local::forget(&name).await;
                return;
            }
            // After a reload nobody was let in here any more.
            shell.live().sign_out();
            shell.close();
            shell.tell(why);
            shell.finish_leaving();
        });
    }

    /// `name` is that of the store. `why` is said once nothing of the account is left on screen.
    async fn leave(&self, name: String, why: Option<&'static str>) {
        let local = self.local();
        self.leaving.set_value(true);
        self.phase.set(Phase::Leaving);
        // The page hears of this at once, and closes the account.
        self.live().sign_out();
        own::forget_tab();
        self.forget_own(&name);
        self.close();
        log::clear();
        if let Some(why) = why {
            self.tell(why);
        }
        // Another tab that has the store open deletes it, if it could hear of this.
        let alone = !self.marked.get_untracked();
        let cleared = match local {
            Some(local) => {
                let elsewhere = matches!(local.memory_only(), Some(Error::InUse));
                local.sign_out().await && !(alone && elsewhere)
            }
            None => self.forget_store(&name).await,
        };
        if !cleared {
            let why = why.map(|why| format!("{why} ")).unwrap_or_default();
            self.tell(format!("{why}{REMAINS}"));
        }
        self.end_session().await;
    }

    /// Deletes a store that isn't open here, such as because it can't be read or took too long.
    /// False if nobody can say that it is gone.
    async fn forget_store(&self, name: &str) -> bool {
        if name.is_empty() {
            return true;
        }
        // Whatever this page still opens goes as soon as that is over, also if it isn't there yet.
        let opens = || {
            let mut is_there = false;
            self.opening.update_value(|all| {
                for own in all.iter_mut().filter(|own| own.name == name) {
                    own.owed = true;
                    is_there = true;
                }
            });
            is_there
        };
        loop {
            let before = opens();
            match Local::forget(name).await {
                Ok(()) => return true,
                Err(Error::InUse) if before && opens() => return false,
                Err(Error::InUse) if before => {}
                Err(Error::InUse) => return self.marked.get_untracked(),
                Err(_) => return false,
            }
        }
    }

    /// `user` has signed out while this store of theirs was opening. Now it is open, or it can't
    /// be opened, and it goes. `name` is what it is called.
    pub(crate) async fn clear_late(&self, user: &Id, name: &str, store: Result<Local, Error>) {
        let mut cleared = match store {
            Ok(local) => local.sign_out().await,
            Err(_) => false,
        };
        for _ in 0..LATE_TRIES {
            // They are here again. What is stored now is theirs, and new.
            if self.user().with_untracked(|now| now.as_ref() == Some(user)) {
                break;
            }
            match Local::forget(name).await {
                Ok(()) => {
                    cleared = true;
                    break;
                }
                // It is empty by now, and its lock is free in a moment, unless another tab has it.
                Err(Error::InUse) if cleared => pause(SOON).await,
                Err(_) => pause(AGAIN).await,
            }
        }
        let owes = |all: &Vec<Opening>| all.iter().any(|own| own.owed);
        let is_said =
            |told: &Option<String>| told.as_ref().is_some_and(|told| told.ends_with(REMAINS));
        if cleared && !self.opening.with_value(owes) && self.told().with_untracked(is_said) {
            self.told().set(None);
        }
    }

    fn forget_own(&self, name: &str) {
        own::forget(name);
        self.servers().look_again();
    }

    /// Waits until no other tab is asking the server to end the session. Its
    /// answer takes seconds and deletes the cookie, whoever has signed in since.
    /// `None` if there is nothing left to do.
    async fn turn(&self) -> Option<Option<Turn>> {
        let began = js_sys::Date::now();
        loop {
            // Without locks, it goes on as if it were the only tab.
            let turn = Turn::take(LEAVING)
                .await
                .map_or(Some(None), |t| t.map(Some));
            if !self.leaving.get_value() {
                return None;
            }
            if turn.is_some() {
                return turn;
            }
            if js_sys::Date::now() - began > AGAIN.as_millis() as f64 {
                self.stuck.set(true);
            }
            pause(SOON).await;
        }
    }

    /// Asks until the server has ended the session, or never had one.
    async fn end_session(&self) {
        let Some(turn) = self.turn().await else {
            return;
        };
        if self.marked.get_untracked() && read(LEAVING).is_none() {
            // Another tab has done it meanwhile.
            self.left();
            return;
        }
        let nothing = BTreeMap::<(), ()>::new();
        loop {
            match self.http().call::<()>(path::SIGN_OUT, &nothing).await {
                Ok(()) => break,
                Err(failure) if failure.code == Code::SignInRequired => break,
                Err(_) => self.stuck.set(true),
            }
            pause(AGAIN).await;
            // Another tab has done it, and someone may have signed in since.
            // Asking once more would end their session.
            if !self.leaving.get_value() {
                return;
            }
        }
        write(LEAVING, None);
        drop(turn);
        self.left();
    }

    fn left(&self) {
        self.leaving.set_value(false);
        self.stuck.set(false);
        if self.phase.get_untracked() == Phase::Leaving {
            // The next person begins at the start, and not where this one was.
            self.go_home();
            self.phase.set(Phase::SignedOut);
        }
    }

    /// Goes on with a sign-out that an earlier page couldn't finish. False if
    /// there is none.
    pub(crate) fn finish_leaving(&self) -> bool {
        let Some(name) = read(LEAVING) else {
            return false;
        };
        let shell = *self;
        self.marked.set(true);
        self.leaving.set_value(true);
        self.phase.set(Phase::Leaving);
        self.forget_own(&name);
        spawn_local(async move {
            if !name.is_empty() {
                match Local::forget(&name).await {
                    // Another tab has it open, and deletes it.
                    Ok(()) | Err(Error::InUse) => {}
                    Err(_) => shell.tell(REMAINS),
                }
                if shell.belongs_to_another(&name).await {
                    // Ending the session now would sign that person out.
                    write(LEAVING, None);
                    shell.leaving.set_value(false);
                    shell.go_on();
                    return;
                }
            }
            shell.end_session().await;
        });
        true
    }

    /// Whether the cookie is certainly not that of the account with this store.
    async fn belongs_to_another(&self, store: &str) -> bool {
        let me = self.http().ask(&GetMe {}).await.ok();
        me.and_then(|me| Self::store_of(&me.user))
            .is_some_and(|account| account.storage_name() != store)
    }

    /// Call after the server has set the session's cookie.
    pub fn signed_in(&self) {
        write(LEAVING, None);
        // Any value that differs from the last one.
        let now = (js_sys::Date::now() as u64).to_string();
        write(SIGNED_IN, Some(&now));
        self.live().signed_in();
    }

    /// Hears what other tabs do. The browser doesn't tell a tab about itself.
    pub(crate) fn hear_other_tabs(&self) {
        let shell = *self;
        let _ = window_event_listener_untyped("storage", move |event| {
            let event: StorageEvent = event.unchecked_into();
            match (event.key().as_deref(), event.new_value()) {
                (Some(LEAVING), Some(_)) => shell.leave_too(),
                (Some(LEAVING), None) => shell.left(),
                (Some(SIGNED_IN), Some(_)) => shell.look_who(),
                _ => {}
            }
        });
    }

    fn leave_too(&self) {
        if self.leaving.get_value() || self.phase.get_untracked() == Phase::SignedOut {
            return;
        }
        let shell = *self;
        self.marked.set(true);
        spawn_local(async move { shell.leave(shell.store_name(), None).await });
    }

    /// The cookie belongs to another account now. Everything of the last one
    /// leaves the page. Its drafts and unsent messages stay stored for it.
    pub(crate) fn someone_else(&self) {
        if self.phase.get_untracked() == Phase::SomeoneElse {
            return;
        }
        self.stays
            .set(self.storage().get_untracked() == Storage::Ready);
        self.newcomer.set(None);
        self.phase.set(Phase::SomeoneElse);
        self.live().sign_out();
        self.close();
        log::clear();
        let shell = *self;
        spawn_local(async move {
            if let Ok(me) = shell.http().ask(&GetMe {}).await {
                shell.newcomer.set(Some(me.email));
            }
        });
    }

    /// Goes on as whoever has the session.
    pub(crate) fn go_on(&self) {
        // Where the last person was is no business of this one.
        self.go_home();
        self.phase.set(Phase::Starting);
        self.live().signed_in();
    }

    /// Another tab has a new session, which is now this tab's too.
    fn look_who(&self) {
        let shell = *self;
        spawn_local(async move {
            loop {
                match shell.http().ask(&GetMe {}).await {
                    Ok(me) => {
                        match shell.user().get_untracked() {
                            Some(user) if user == me.user => shell.live().retry(),
                            Some(_) => shell.someone_else(),
                            None if shell.phase.get_untracked() == Phase::SomeoneElse => {
                                shell.newcomer.set(Some(me.email));
                            }
                            // Nobody was signed in here.
                            None => shell.go_on(),
                        }
                        return;
                    }
                    Err(failure) if failure.code == Code::SignInRequired => {
                        shell.live().sign_out();
                        return;
                    }
                    Err(_) => pause(AGAIN).await,
                }
            }
        });
    }
}
