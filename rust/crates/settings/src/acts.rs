//! Changes: sending one, asking for a proof first if the server wants one, and what came of it.

use aulora_account::{Account, Accounts, Do, Now, Once, is_unclear};
use aulora_api::{
    Code, Command, Failure, Id, Query,
    bots::SaveFiles,
    identity::{Confirm, path},
};
use aulora_api_client::{Secret, sign_in::Request};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    Field, Page, Say, Settings, Step,
    making::{Stage, Then},
};

/// How often the bytes of a picture go again if nobody says why they didn't arrive.
const TRIES: u32 = 3;
const OFFLINE: &str = "You’re offline, so nothing was changed. Try again once you’re connected.";
const NOT_SENT: &str = "This device couldn’t send that. Nothing was changed.";
const UNSURE: &str = "The server didn’t answer, so this may have worked or not. Look at what it \
    says now before you try again.";
const UNPROVEN: &str = "Nothing was changed, because you didn’t confirm that it’s you.";
const EMPTY: &str = "Enter your password or code first.";

/// How the answer finds its way back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    Op(Id),
    Ticket(u64),
}

/// The output of a command, or the answer to a request.
pub(crate) enum Came {
    Value(Value),
    Text(String),
}

impl Came {
    pub fn read<T: DeserializeOwned>(&self) -> Option<T> {
        match self {
            Self::Value(value) => T::deserialize(value).ok(),
            Self::Text(text) => serde_json::from_str(text).ok(),
        }
    }
}

type Way = dyn Fn(&mut Accounts, u64, Now) -> Option<(Sent, Vec<Do>)> + Send;

/// One change, from the click to the answer.
pub(crate) struct Act {
    pub page: Page,
    /// The name of its command, or the path of its request.
    pub name: &'static str,
    /// All of it, to see when somebody asks for the same twice.
    same: Secret,
    /// The texts that are saved once it worked.
    pub saves: Vec<(Field, String)>,
    pub then: Then,
    send: Box<Way>,
    sent: Option<Sent>,
    /// How often it failed, and when it goes again. See [`Act::later`].
    tries: u32,
    due: Option<u64>,
}

impl Act {
    /// The bytes of a picture can go again: the server has nothing of them before it says so.
    /// One that says when to come back is only busy, however often that happens.
    fn later(&mut self, failure: &Failure, now: Now) -> bool {
        let is_part = matches!(self.then, Then::Picture(_, Stage::Sent(_)));
        let said = failure.retry_after_ms;
        if !is_part || failure.code != Code::Unavailable || (self.tries >= TRIES && said.is_none())
        {
            return false;
        }
        self.tries = TRIES.min(self.tries + 1);
        let own = 1000 << (self.tries - 1);
        self.due = Some(now.ticks + said.unwrap_or(0).max(own));
        self.sent = None;
        true
    }

    pub fn command<C: Command>(page: &Page, command: C) -> Self {
        let args = serde_json::to_string(&command).unwrap_or_default();
        Self {
            page: page.clone(),
            name: C::NAME,
            same: Secret::new(args),
            saves: vec![],
            then: Then::Nothing,
            send: Box::new(move |accounts, number, now| {
                let (op, dos) = accounts.change(number, &command, now)?;
                Some((Sent::Op(op), dos))
            }),
            sent: None,
            tries: 0,
            due: None,
        }
    }

    /// The same for one that the app has written down.
    pub fn once(page: &Page, name: &'static str, once: Once) -> Self {
        Self::other(page, name, move |accounts, number, now| {
            let dos = accounts.run(number, &once, now)?;
            Some((Sent::Op(once.op.clone()), dos))
        })
    }

    /// For what is no command, because it carries a secret.
    pub fn request(page: &Page, request: Request) -> Self {
        Self {
            page: page.clone(),
            name: request.path,
            same: request.body.clone().unwrap_or_else(|| Secret::new("")),
            saves: vec![],
            then: Then::Nothing,
            send: Box::new(move |accounts, number, _| {
                let (ticket, dos) = accounts.call(number, request.clone())?;
                Some((Sent::Ticket(ticket), dos))
            }),
            sent: None,
            tries: 0,
            due: None,
        }
    }

    /// Asks first how things are, and changes them after that: see [`Then::Next`]. `name` is
    /// that of the change, and `same` tells two of them apart.
    pub fn after<Q: Query + Send + 'static>(
        page: &Page,
        name: &'static str,
        same: String,
        question: Q,
        next: impl Fn(&Page, &Came) -> Result<Option<Self>, &'static str> + Send + 'static,
    ) -> Self {
        let ask = move |accounts: &mut Accounts, number, _| {
            let (ticket, dos) = accounts.ask(number, &question)?;
            Some((Sent::Ticket(ticket), dos))
        };
        Self {
            same: Secret::new(same),
            then: Then::Next(Box::new(next)),
            ..Self::other(page, name, ask)
        }
    }

    /// Sends it in a way of its own.
    pub fn other(
        page: &Page,
        name: &'static str,
        send: impl Fn(&mut Accounts, u64, Now) -> Option<(Sent, Vec<Do>)> + Send + 'static,
    ) -> Self {
        Self {
            page: page.clone(),
            name,
            same: Secret::new(""),
            saves: vec![],
            then: Then::Nothing,
            send: Box::new(send),
            sent: None,
            tries: 0,
            due: None,
        }
    }

    pub fn then(self, then: Then) -> Self {
        Self { then, ..self }
    }

    pub fn saving(self, saves: Vec<(Field, String)>) -> Self {
        Self { saves, ..self }
    }

    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.page == other.page && self.name == other.name && self.same == other.same
    }
}

/// The dialog that asks whether it's really this person.
#[derive(Default)]
pub(crate) struct Proof {
    /// What goes out again once they have confirmed.
    pub waiting: Vec<Act>,
    ticket: Option<u64>,
    problem: Option<String>,
}

/// How this person can confirm that it's them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Password,
    /// From their authenticator app, or a backup code.
    Code,
    /// They have neither. Offer to sign out: a new sign-in counts for ten minutes.
    SignInAgain,
}

impl How {
    pub fn message(self) -> &'static str {
        match self {
            Self::Password => "Enter your password to go on. It counts for ten minutes.",
            Self::Code => {
                "Enter a code from your authenticator app, or a backup code. It counts for ten \
                 minutes."
            }
            Self::SignInAgain => {
                "This account has no password and no second factor. Sign out and in again, and \
                 do this within ten minutes."
            }
        }
    }
}

/// The dialog, for whoever draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Proving {
    /// Where the change was made. Only a view of this page shows the dialog.
    pub page: Page,
    /// Nothing until the server has said it.
    pub how: Option<How>,
    pub is_busy: bool,
    pub problem: Option<String>,
}

impl Settings {
    /// Nothing while nobody has to confirm anything.
    pub fn proof(&self) -> Option<Proving> {
        let first = self.proof.waiting.first()?;
        let how = self.me().map(|me| {
            if me.factor {
                How::Code
            } else if me.has_password {
                How::Password
            } else {
                How::SignInAgain
            }
        });
        Some(Proving {
            page: first.page.clone(),
            how,
            is_busy: self.proof.ticket.is_some(),
            problem: self.proof.problem.clone(),
        })
    }

    /// Someone entered their password or code.
    pub fn confirm(&mut self, accounts: &mut Accounts, typed: &Secret, now: Now) -> Step {
        let mut step = Step::default();
        let how = self.proof().filter(|proof| !proof.is_busy);
        let Some(how) = how.and_then(|proof| proof.how) else {
            return self.finish(accounts, step, now);
        };
        let text = typed.expose();
        let confirm = match how {
            How::Password => Confirm::Password(text.to_owned()),
            How::Code => Confirm::Code(text.trim().to_owned()),
            How::SignInAgain => return self.finish(accounts, step, now),
        };
        self.proof.problem = None;
        if text.trim().is_empty() {
            self.proof.problem = Some(EMPTY.to_owned());
        } else if !self.is_connected(accounts) {
            self.proof.problem = Some(OFFLINE.to_owned());
        } else if let Some((ticket, dos)) =
            accounts.call(self.number, Request::post(path::CONFIRM, &confirm))
        {
            self.proof.ticket = Some(ticket);
            step.dos.extend(dos);
        }
        self.finish(accounts, step, now)
    }

    /// Someone would rather not confirm. Nothing of what waited happens.
    pub fn dismiss_proof(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        for act in std::mem::take(&mut self.proof).waiting {
            self.tidy(accounts, &act.page);
            self.problems.insert(act.page, UNPROVEN.to_owned());
        }
        self.finish(accounts, Step::default(), now)
    }

    /// Whether this was the answer to [`Settings::confirm`].
    pub(crate) fn confirmed(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        came: &Result<Came, Failure>,
        now: Now,
        step: &mut Step,
    ) -> bool {
        if self.proof.ticket != Some(ticket) {
            return false;
        }
        self.proof.ticket = None;
        match came {
            Ok(_) => {
                for act in std::mem::take(&mut self.proof).waiting {
                    self.send(accounts, act, now, step);
                }
            }
            Err(failure) => {
                self.proof.problem = Some(failure.message.clone());
                // They can have got a second factor meanwhile, on another device.
                self.renew_me();
            }
        }
        true
    }

    /// Whether this is the question whether it's really them.
    pub fn is_confirming(&self, ticket: u64) -> bool {
        self.proof.ticket == Some(ticket)
    }

    /// This command, by its [`Command::NAME`], doesn't go out by itself once they have confirmed.
    /// Whether it would have.
    pub fn take_back(&mut self, name: &str) -> bool {
        let before = self.proof.waiting.len();
        self.proof.waiting.retain(|act| act.name != name);
        self.proof.waiting.len() < before
    }

    pub(crate) fn is_connected(&self, accounts: &Accounts) -> bool {
        let account = accounts.account(self.number);
        account.is_some_and(Account::is_online)
    }

    /// Whether anything on this page is on its way, or waits for a proof.
    pub fn is_busy(&self, page: &Page) -> bool {
        self.under_way().any(|act| act.page == *page)
    }

    /// Whether this command, by its [`Command::NAME`], is on its way from this page.
    pub fn is_doing(&self, page: &Page, name: &str) -> bool {
        let mut all = self.under_way();
        all.any(|act| act.page == *page && act.name == name)
    }

    /// Whether this text is on its way.
    pub fn is_saving(&self, page: &Page, field: &Field) -> bool {
        let of = |act: &&Act| act.page == *page;
        let mut saves = self.under_way().filter(of).flat_map(|act| &act.saves);
        saves.any(|(saved, _)| saved == field)
    }

    pub(crate) fn under_way(&self) -> impl Iterator<Item = &Act> {
        self.going.iter().chain(&self.proof.waiting)
    }

    /// Changes something that isn't a text, such as a switch, or a row of a list. Ask
    /// [`Rights`](crate::Rights) first whether they may. The same change twice is one.
    pub fn change<C: Command>(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        command: C,
        now: Now,
    ) -> Step {
        self.start(accounts, vec![Act::command(page, command)], now)
    }

    /// Something can't be sent at all, for this reason.
    pub(crate) fn refuse(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        why: impl Into<String>,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        self.blame(page, why.into(), &mut step);
        self.finish(accounts, step, now)
    }

    pub(crate) fn blame(&mut self, page: &Page, text: String, step: &mut Step) {
        self.problems.insert(page.clone(), text.clone());
        let page = page.clone();
        step.says.push(Say::Tell { page, text });
    }

    pub(crate) fn start(&mut self, accounts: &mut Accounts, acts: Vec<Act>, now: Now) -> Step {
        let mut step = Step::default();
        let connected = self.is_connected(accounts);
        for act in acts {
            if self.under_way().any(|other| other.is_same(&act)) {
                continue;
            }
            if !connected {
                // It could wait for the connection. But nobody expects a ban or a new
                // password to happen hours later.
                self.blame(&act.page, OFFLINE.to_owned(), &mut step);
                break;
            }
            self.problems.remove(&act.page);
            self.send(accounts, act, now, &mut step);
        }
        self.finish(accounts, step, now)
    }

    pub(crate) fn send(
        &mut self,
        accounts: &mut Accounts,
        mut act: Act,
        now: Now,
        step: &mut Step,
    ) {
        let Some((sent, dos)) = (act.send)(accounts, self.number, now) else {
            let page = act.page.clone();
            self.blame(&page, NOT_SENT.to_owned(), step);
            return;
        };
        step.dos.extend(dos);
        (act.sent, act.due) = (Some(sent), None);
        self.going.push(act);
    }

    /// Sends what waited for its time.
    pub(crate) fn send_again(&mut self, accounts: &mut Accounts, now: Now, step: &mut Step) {
        let is_due = |act: &Act| act.due.is_some_and(|due| due <= now.ticks);
        let all = std::mem::take(&mut self.going).into_iter();
        let (due, others): (Vec<Act>, Vec<Act>) = all.partition(is_due);
        self.going = others;
        for act in due {
            self.send(accounts, act, now, step);
        }
    }

    /// When that is.
    pub(crate) fn next_again(&self) -> Option<u64> {
        self.going.iter().filter_map(|act| act.due).min()
    }

    /// The server has answered a change.
    pub(crate) fn settled(
        &mut self,
        accounts: &mut Accounts,
        sent: &Sent,
        came: Result<Came, Failure>,
        now: Now,
        step: &mut Step,
    ) {
        let own = |act: &Act| act.sent.as_ref() == Some(sent);
        let Some(at) = self.going.iter().position(own) else {
            return;
        };
        let mut act = self.going.remove(at);
        // Whoever tries again after a clear answer wants another one.
        if !came.as_ref().is_err_and(is_unclear) {
            self.forget_secret(act.name);
        }
        let failure = match came {
            Ok(came) => {
                for (field, text) in &act.saves {
                    self.has_saved(accounts, &act.page, field, text);
                }
                if act.name == SaveFiles::NAME
                    && let Some(revision) = came.read::<i64>()
                {
                    self.files_at.insert(act.page.clone(), revision);
                }
                // One change can show on several pages, and they are few.
                self.renew(accounts, |_| true);
                self.renew_me();
                let page = act.page.clone();
                let done = self.go_on(accounts, act.page, act.then, &came, now, step);
                if done {
                    step.says.push(Say::Done { page });
                }
                return;
            }
            Err(failure) => failure,
        };
        if act.later(&failure, now) {
            self.going.push(act);
            return;
        }
        if let (Sent::Op(op), false) = (sent, is_unclear(&failure)) {
            self.refused = Some(op.clone());
        }
        step.dos.extend(self.give_up(accounts, &act.then, now));
        let page = act.page.clone();
        match failure.code {
            Code::ConfirmRequired => {
                if self.proof.waiting.is_empty() {
                    self.proof.problem = None;
                    step.says.push(Say::Prove);
                }
                self.renew_me();
                self.proof.waiting.push(act);
            }
            Code::Unavailable | Code::Expired => {
                self.renew(accounts, |_| true);
                self.blame(&act.page, UNSURE.to_owned(), step);
            }
            // It lost to another change, so what is here is old.
            Code::Conflict | Code::NotFound | Code::Denied => {
                self.renew(accounts, |_| true);
                self.blame(&act.page, failure.message, step);
            }
            _ => self.blame(&act.page, failure.message, step),
        }
        self.tidy(accounts, &page);
    }

    fn has_saved(&mut self, accounts: &Accounts, page: &Page, field: &Field, text: &str) {
        let base = self.drafts.get(page, field).map(|draft| draft.base.clone());
        let account = accounts.account(self.number);
        let now = account.and_then(|account| self.current(account, page, field));
        self.drafts.saved(page, field, text, now.clone());
        let saved = self
            .drafts
            .get(page, field)
            .is_some_and(|draft| draft.saved);
        // A stream can be faster than the answer. Then this is what the server made of it.
        if saved && now.is_some() && base.is_some_and(|base| base != now) {
            self.drafts.forget(page, field);
        }
    }
}
