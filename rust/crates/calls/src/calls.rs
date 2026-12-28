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
use aulora_api::Id;
use aulora_media::{
    control::CallControl,
    engine::{CallView, Command, Engine, Hosts, Phase},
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
}

pub struct Calls {
    client: Id,
    hosts: Option<MakeHosts>,
    wake: Arc<dyn Fn() + Send + Sync>,
    give: Sender<(u64, Order)>,
    orders: Receiver<(u64, Order)>,
    exchanges: BTreeMap<u64, Exchange>,
    line: Option<Line>,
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
            runtime: None,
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
        Some((line.number, line.view.borrow().clone()))
    }

    /// For pictures and levels.
    #[must_use]
    pub fn engine(&self) -> Option<&Engine> {
        self.line.as_ref().map(|line| &line.engine)
    }

    /// Someone signed in or out.
    pub fn follow_accounts(&mut self, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        let here: Vec<u64> = accounts.all().iter().map(|one| one.number).collect();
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
        let exchange = self.exchanges.get_mut(number);
        exchange.map_or(vec![], |exchange| exchange.told(told, accounts, now))
    }

    /// Does what the engine asked for since the last time, and lets go of one that has
    /// nothing left to do.
    pub fn work(&mut self, accounts: &mut Accounts, now: Now) -> Vec<Do> {
        if let Some(line) = &mut self.line {
            let over = is_over(&line.view.borrow());
            line.used |= !over;
            if line.used && over {
                self.line = None;
            }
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
        let present = self.line.as_ref().map(|line| line.number);
        if present != Some(number) {
            if let Some(line) = &self.line
                && line.view.borrow().phase != Phase::Idle
            {
                return Err(Unsent::Busy(line.number));
            }
            let kept = &accounts.account(number).ok_or(Unsent::NoAccount)?.kept;
            self.start(number, kept.origin.as_str(), &kept.user)?;
        }
        if let Some(line) = &mut self.line {
            if matches!(command, Command::Join(_) | Command::TakeOver) {
                // What there is to show until the engine has read this is from before it.
                line.used = false;
            }
            line.engine.send(command);
        }
        Ok(())
    }

    fn start(&mut self, number: u64, site: &str, user: &Id) -> Result<(), Unsent> {
        let hosts = self.hosts.as_ref().ok_or(Unsent::NoEngine)?;
        let (give, wake) = (self.give.clone(), Arc::clone(&self.wake));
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
            Settings::default(),
            |_| {},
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
