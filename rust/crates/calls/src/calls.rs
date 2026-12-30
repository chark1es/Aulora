//! The one engine of an app, and the calls of everyone who is signed in.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    io,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
};

use aulora_account::{Accounts, Do, Now, Told};
use aulora_api::{Command as Change, Failure, Id, calls as api};
use aulora_media::{
    control::{CallControl, JoinTarget},
    engine::{CallView, Command, Engine, Hosts, Phase, TileKey},
    settings::Settings,
};
use tokio::{
    runtime::{Builder, Runtime},
    sync::watch,
};

use crate::{
    control::{Control, Order},
    exchange::Exchange,
};

/// Gives the engine its devices and its way to LiveKit.
pub type MakeHosts = Box<dyn Fn(Arc<dyn CallControl>) -> Hosts>;

/// Why a command went nowhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsent {
    /// This build has no engine, or it can't start.
    NoEngine,
    /// The account isn't there any more.
    NoAccount,
    /// The person is in a call with this other account, and has to leave that first.
    Busy(u64),
}

struct Line {
    number: u64,
    engine: Engine,
    view: watch::Receiver<CallView>,
    /// Something of a call has been there to show.
    used: bool,
    /// Someone wants to come into a call, and the engine hasn't shown anything of it yet. It
    /// reads that in a thread of its own, a moment later.
    asked: bool,
    /// They left again before that. The engine reads both, and shows for a moment that they join,
    /// which is over by the time that anybody looks.
    gone: bool,
    /// What the engine knows of `video_reduction_enabled`.
    reduces: bool,
}

impl Line {
    /// What there is to show. Whoever has just asked for a call is on the way into it, also
    /// before the engine knows. An app would take the engine's word for the end of the call.
    fn view(&self) -> CallView {
        let mut view = self.view.borrow().clone();
        if self.asked && is_over(&view) {
            view.phase = Phase::Joining;
        }
        if self.gone {
            // Whatever else is in there stays, such as the calls that ring.
            (view.phase, view.elsewhere) = (Phase::Idle, None);
            (view.call, view.participants) = (None, vec![]);
        }
        view
    }
}

pub struct Calls {
    client: Id,
    hosts: Option<MakeHosts>,
    wake: Arc<dyn Fn() + Send + Sync>,
    give: Sender<(u64, Order)>,
    orders: Receiver<(u64, Order)>,
    exchanges: BTreeMap<u64, Exchange>,
    line: Option<Line>,
    /// For every engine that starts.
    settings: Settings,
    picture: Arc<dyn Fn(&TileKey) + Send + Sync>,
    /// Where the person goes once the call that they are leaving is over.
    next: Option<(u64, JoinTarget)>,
    /// The engine's own threads, from the first call on.
    runtime: Option<Runtime>,
}

/// Whether nothing of a call is left to show.
fn is_over(view: &CallView) -> bool {
    view.phase == Phase::Idle
        && view.notice.is_none()
        && view.refusal.is_none()
        && view.elsewhere.is_none()
}

impl Calls {
    /// `client` names this installation. `wake` is called on any thread, has to return at
    /// once, and leads to [`Self::work`] soon.
    #[must_use]
    pub fn new(
        client: Id,
        hosts: Option<MakeHosts>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (give, orders) = channel();
        Self {
            client,
            hosts,
            wake: Arc::new(wake),
            give,
            orders,
            exchanges: BTreeMap::new(),
            line: None,
            settings: Settings::default(),
            picture: Arc::new(|_| {}),
            next: None,
            runtime: None,
        }
    }

    /// `changed` is told which tile has a new picture, on a media thread. Set it before the
    /// first call, and only ask the window to draw there. See [`Engine::picture`].
    pub fn on_picture(&mut self, changed: impl Fn(&TileKey) + Send + Sync + 'static) {
        self.picture = Arc::new(changed);
    }

    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// For the present call and every later one.
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings.clone();
        if let Some(line) = &self.line {
            line.engine.send(Command::Settings(Box::new(settings)));
        }
    }

    /// The calls of one account.
    #[must_use]
    pub fn of(&self, number: u64) -> Option<&Exchange> {
        self.exchanges.get(&number)
    }

    /// The account that the engine works for, and everything there is to show about that.
    #[must_use]
    pub fn view(&self) -> Option<(u64, CallView)> {
        let line = self.line.as_ref()?;
        Some((line.number, line.view()))
    }

    /// For pictures and levels.
    #[must_use]
    pub fn engine(&self) -> Option<&Engine> {
        self.line.as_ref().map(|line| &line.engine)
    }

    /// Someone signed in or out, or has to sign in again. A call ends with the session.
    pub fn follow_accounts(&mut self, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        // Whoever signs out isn't heard any more, also while this device still forgets them.
        let here = accounts.signed_in().filter(|one| !one.is_leaving());
        let here: Vec<u64> = here.map(|one| one.number).collect();
        self.exchanges.retain(|number, _| here.contains(number));
        if self
            .line
            .as_ref()
            .is_some_and(|line| !here.contains(&line.number))
        {
            self.line = None;
        }
        let mut out = vec![];
        for number in here {
            if let Entry::Vacant(place) = self.exchanges.entry(number) {
                let (new, first) = Exchange::new(number, accounts, now);
                place.insert(new);
                out.extend(first);
            }
        }
        out
    }

    pub fn told(&mut self, told: &Told, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        let (Told::News { number, .. } | Told::Answer { number, .. }) = told else {
            return vec![];
        };
        self.follow_workspace(accounts);
        let Some(exchange) = self.exchanges.get_mut(number) else {
            return vec![];
        };
        let mut out = exchange.told(told, accounts, now);
        if let Some(user) = accounts.account(*number).map(|own| own.kept.user.clone()) {
            out.extend(exchange.ask_wishes(&user, accounts, now));
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn reduces(&self) -> Option<bool> {
        self.line.as_ref().map(|line| line.reduces)
    }

    /// Tells the engine whether this workspace lets it reduce the camera.
    fn follow_workspace(&mut self, accounts: &Accounts) {
        let Some(line) = &mut self.line else { return };
        let account = accounts.account(line.number);
        let workspace = account.and_then(|account| account.lists.workspace());
        // Nothing is known for a moment after a new connection, and that is no answer.
        let Some(reduces) = workspace.map(|about| about.video_reduction_enabled) else {
            return;
        };
        if line.reduces != reduces {
            line.reduces = reduces;
            line.engine.send(Command::ReduceVideo(reduces));
        }
    }

    /// Does what the engine asked for since the last time, and lets go of one that has
    /// nothing left to do.
    pub fn work(&mut self, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        if let Some(line) = &mut self.line {
            let over = is_over(&line.view.borrow());
            line.used |= !over;
            line.asked &= over;
            if over && (line.used || self.next.is_some()) {
                self.line = None;
            }
        }
        if self.line.is_none()
            && let Some((number, target)) = self.next.take()
        {
            // It fails only if that account has gone meanwhile.
            let _ = self.send(number, Command::Join(target), accounts);
        }
        let mut out = vec![];
        while let Ok((number, order)) = self.orders.try_recv() {
            if let Some(exchange) = self.exchanges.get_mut(&number) {
                out.extend(exchange.carry_out(order, accounts, now));
            }
        }
        out
    }

    /// Something that the person does about calls with this account.
    pub fn send(
        &mut self,
        number: u64,
        command: Command,
        accounts: &Accounts,
    ) -> Result<(), Unsent> {
        if let Command::Settings(settings) = &command {
            self.settings = Settings::clone(settings);
        }
        let present = self.line.as_ref().map(|line| line.number);
        if present != Some(number) {
            // Also while the engine is only just leaving one that nobody saw.
            let is_busy = |line: &Line| {
                line.view().phase != Phase::Idle || line.view.borrow().phase != Phase::Idle
            };
            if let Some(line) = &self.line
                && is_busy(line)
            {
                return Err(Unsent::Busy(line.number));
            }
            let kept = &accounts.account(number).ok_or(Unsent::NoAccount)?.kept;
            self.start(number, kept.origin.as_str(), &kept.user)?;
            self.follow_workspace(accounts);
        }
        if let Command::Join(target) = &command
            && let Some(exchange) = self.exchanges.get_mut(&number)
        {
            exchange.answered(target);
        }
        if let Some(line) = &mut self.line {
            if matches!(command, Command::Join(_) | Command::TakeOver) {
                // What there is to show until the engine has read this is from before it.
                line.used = false;
                line.asked = true;
                line.gone = false;
            } else if matches!(
                command,
                Command::Leave | Command::EndForEveryone | Command::Dismiss
            ) {
                // `work` hasn't seen anything of it, so nobody was let in yet. One that it has seen
                // is over once the engine says so, and whoever ends the app waits for that.
                line.gone |= line.asked && matches!(command, Command::Leave);
                line.asked = false;
            }
            line.engine.send(command);
        }
        Ok(())
    }

    /// Joins, and leaves a call with another account first. Ask the person before that.
    pub fn switch(
        &mut self,
        number: u64,
        target: JoinTarget,
        accounts: &Accounts,
    ) -> Result<(), Unsent> {
        self.next = None;
        match self.send(number, Command::Join(target.clone()), accounts) {
            Err(Unsent::Busy(other)) => {
                self.next = Some((number, target));
                self.send(other, Command::Leave, accounts)
            }
            sent => sent,
        }
    }

    /// Every call that rings for someone here now, with the account that it rings for. It needs
    /// no engine. Look again every second, because nobody says when the time is over.
    #[must_use]
    pub fn ringing(&self, accounts: &Accounts, now: Now) -> Vec<(u64, api::Call)> {
        let all = self.exchanges.iter().flat_map(|(number, exchange)| {
            let user = accounts.account(*number).map(|one| one.kept.user.clone());
            let calls = user.map(|user| exchange.ringing(&user, now).cloned().collect::<Vec<_>>());
            let calls = calls.unwrap_or_default().into_iter();
            calls.map(|call| (*number, call))
        });
        all.collect()
    }

    /// Whether one of [`Self::ringing`] may make a sound here. It takes a moment to know, for
    /// each call, and is false until then. The server decides about phones that sleep by the
    /// same rule.
    #[must_use]
    pub fn is_loud(&self, number: u64, call: &Id, now: Now) -> bool {
        let exchange = self.exchanges.get(&number);
        exchange.is_some_and(|exchange| exchange.is_loud(call, now))
    }

    /// The person doesn't want to answer. Also while they are in another call.
    pub fn decline(
        &mut self,
        number: u64,
        call: &Id,
        accounts: &mut Accounts,
        now: Now,
    ) -> Vec<Do> {
        if let Some(exchange) = self.exchanges.get_mut(&number) {
            exchange.hush(call);
        }
        let command = api::DeclineCall { call: call.clone() };
        self.change(number, &command, accounts, now)
    }

    /// Something that the engine has no part in, such as muting someone else. If the server
    /// refuses, [`Self::take_refused`] says why.
    pub fn change<C: Change>(
        &mut self,
        number: u64,
        command: &C,
        accounts: &mut Accounts,
        now: Now,
    ) -> Vec<Do> {
        let Some(exchange) = self.exchanges.get_mut(&number) else {
            return vec![];
        };
        let Some((op, out)) = accounts.change(number, command, now) else {
            return vec![];
        };
        exchange.expect(op);
        out
    }

    /// Why the last [`Self::change`] with this account didn't work, once.
    pub fn take_refused(&mut self, number: u64) -> Option<Failure> {
        self.exchanges.get_mut(&number)?.take_refused()
    }

    fn start(&mut self, number: u64, site: &str, user: &Id) -> Result<(), Unsent> {
        let hosts = self.hosts.as_ref().ok_or(Unsent::NoEngine)?;
        let (give, wake) = (self.give.clone(), Arc::clone(&self.wake));
        let picture = Arc::clone(&self.picture);
        let control = Control {
            give: Box::new(move |order| {
                // Fails only while the app is ending.
                let _ = give.send((number, order));
                wake();
            }),
            client: self.client.clone(),
            site: site.to_owned(),
        };
        if self.runtime.is_none() {
            self.runtime = Some(threads().map_err(|_| Unsent::NoEngine)?);
        }
        let runtime = self.runtime.as_ref().ok_or(Unsent::NoEngine)?;
        let _here = runtime.enter();
        let engine = Engine::start(
            hosts(Arc::new(control)),
            user.as_str().into(),
            self.client.as_str().into(),
            self.settings.clone(),
            move |tile| picture(tile),
        );
        let view = engine.view();
        let (mut changes, wake) = (engine.view(), Arc::clone(&self.wake));
        runtime.spawn(async move {
            while changes.changed().await.is_ok() {
                wake();
            }
        });
        self.line = Some(Line {
            number,
            engine,
            view,
            used: false,
            asked: false,
            gone: false,
            reduces: true,
        });
        Ok(())
    }
}

fn threads() -> io::Result<Runtime> {
    Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("calls")
        .enable_all()
        .build()
}

impl Drop for Calls {
    fn drop(&mut self) {
        self.line = None;
        if let Some(runtime) = self.runtime.take() {
            // Dropping it would wait for whatever still opens a device.
            runtime.shutdown_background();
        }
    }
}
