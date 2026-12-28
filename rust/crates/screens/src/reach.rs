//! Whether a server can wake this phone, and whether it may. Without a relay it can't do that
//! through Apple and Google, and then nobody is asked for anything. [`unified`] has the other way.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Accounts, Do, Now, read};
use aulora_api::{
    Code, Failure, Id,
    notifications::{
        GetPushSettings, PushSettings, PushTarget, REGISTER_DEVICE, RegisterDevice, Registered,
        RevokeDevice,
    },
};
use aulora_api_client::{News, sign_in::Request};
use serde::{Deserialize, Serialize};

use crate::{
    alerts::Alert,
    lasting,
    unified::{self, By, Said, Trouble, Unified, Waking},
};

/// Whether this server can send to a registration that takes pushes `only` from whoever has this
/// key.
fn may_send(only: Option<&str>, settings: &PushSettings) -> bool {
    only.is_none_or(|key| settings.web_key.as_deref() == Some(key))
}

/// The address of the server, out of the lasting name of an account there.
fn server_of(name: &str) -> &str {
    name.split_once(' ').map_or(name, |(server, _)| server)
}

/// How long until something that failed is tried again. It doubles each time.
const AGAIN: u64 = 30_000;
const LONGEST: u32 = 7;

/// Whether the system lets the app show notices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Allowed {
    /// The system hasn't said yet.
    #[default]
    Unknown,
    /// Nobody has asked the person. That works only once.
    NotAsked,
    Yes,
    No,
}

/// What a phone has to remember of each account, by a name that lasts.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Known {
    /// How each server calls itself in a push.
    servers: BTreeMap<String, String>,
    /// How each server calls this phone, as long as it can wake it.
    devices: BTreeMap<String, Id>,
}

impl Known {
    fn keep(&mut self, names: &BTreeSet<String>) {
        self.servers.retain(|name, _| names.contains(name));
        self.devices.retain(|name, _| names.contains(name));
    }
}

/// One account's way to be woken.
#[derive(Default)]
struct Line {
    asking: Option<u64>,
    settings: Option<PushSettings>,
    /// On its way to the server, with the other accounts' devices that it names.
    sending: Option<(u64, PushTarget, Vec<Id>)>,
    /// The server has this one, or refused it.
    sent: Option<PushTarget>,
    is_refused: bool,
    /// The server is asked to forget this phone.
    ending: Option<Id>,
    /// Not before this.
    after: Option<u64>,
    tries: u32,
}

impl Line {
    fn later(&mut self, now: Now) {
        self.after = Some(now.ticks + (AGAIN << self.tries.min(LONGEST)));
        self.tries += 1;
    }
}

#[derive(Default)]
pub(crate) struct Reach {
    pub allowed: Allowed,
    pub known: Known,
    pub unified: Unified,
    /// Who was to wake this phone at the last look.
    by: By,
    /// Where they find this phone.
    address: Option<PushTarget>,
    /// The app was asked for it.
    finding: bool,
    /// Nobody could say it. It isn't asked for again before this.
    after: Option<u64>,
    tries: u32,
    lines: BTreeMap<u64, Line>,
}

impl Reach {
    /// `known` is what [`Self::known`] was in the last run, and `unified` the same of
    /// [`Unified::kept`].
    pub fn new(known: Known, unified: unified::Kept) -> Self {
        Self {
            known,
            unified: Unified::new(unified),
            ..Self::default()
        }
    }

    /// What Apple or Google say.
    pub fn found(&mut self, address: Option<PushTarget>, now: Now) {
        // Google can say another one by itself, and somebody has chosen something else.
        if self.unified.by() == By::System {
            self.comes_to(address, now);
        }
    }

    /// What a distributor says.
    pub fn said(&mut self, said: Said, now: Now) {
        if !self.unified.knows(said.token()) {
            return;
        }
        match said {
            Said::Address { address, keys, .. } if unified::is_address(&address) => {
                self.unified.works();
                let endpoint = address;
                self.comes_to(Some(PushTarget::UnifiedPush { endpoint, keys }), now);
            }
            // It comes late, and the address still counts.
            Said::Failed { .. } if self.address.is_some() => {}
            Said::Failed { why, .. } => {
                if self.unified.failed(&why) {
                    self.forget_address();
                } else {
                    self.comes_to(None, now);
                }
            }
            Said::Gone { .. } => {
                self.unified.end();
                self.comes_to(None, now);
            }
            Said::Address { .. } => {}
        }
    }

    fn comes_to(&mut self, address: Option<PushTarget>, now: Now) {
        self.finding = false;
        if address.is_some() {
            self.tries = 0;
            self.after = None;
        } else {
            self.later(now);
        }
        self.address = address;
    }

    fn later(&mut self, now: Now) {
        self.after = Some(now.ticks + (AGAIN << self.tries.min(LONGEST)));
        self.tries += 1;
    }

    fn forget_address(&mut self) -> bool {
        self.finding = false;
        self.after = None;
        self.tries = 0;
        self.address.take().is_some()
    }

    /// What the settings say about what wakes this phone, in one account.
    pub fn waking(&self, account: u64) -> Option<Waking> {
        let line = self.lines.get(&account);
        let settings = line.and_then(|line| line.settings.as_ref());
        let is_other = |settings: &PushSettings| !may_send(self.unified.only(), settings);
        let trouble = if settings.is_some_and(|settings| !settings.unified_push) {
            Some(Trouble::Server)
        } else if settings.is_some_and(is_other) {
            Some(Trouble::Single)
        } else {
            let is_refused = line.is_some_and(|line| line.is_refused);
            is_refused.then_some(Trouble::Refused)
        };
        self.unified.waking(trouble)
    }

    /// Several apps could wake this phone, and somebody has to say which.
    pub fn is_open(&self) -> bool {
        self.unified.by() == By::Open && self.is_possible()
    }

    /// The accounts of the server that calls itself this. All of them if none is known by it.
    pub fn whose(&self, accounts: &Accounts, server: &str) -> Vec<u64> {
        let all = accounts.all();
        let known = |name: &String| self.known.servers.get(name).map(String::as_str);
        let own = all
            .iter()
            .filter(|own| known(&lasting(own)) == Some(server));
        let own: Vec<u64> = own.map(|own| own.number).collect();
        if own.is_empty() {
            all.iter().map(|own| own.number).collect()
        } else {
            own
        }
    }

    /// Whether anyone's server could wake this phone.
    pub fn is_possible(&self) -> bool {
        let mut all = self
            .lines
            .values()
            .filter_map(|line| line.settings.as_ref());
        let by = self.unified.by();
        all.any(|settings| by.fits(settings))
    }

    /// The key of the first server that could wake this phone and proves who it is.
    fn a_key(&self) -> Option<String> {
        let mut all = self
            .lines
            .values()
            .filter_map(|line| line.settings.as_ref());
        all.find_map(|own| own.web_key.clone().filter(|_| own.unified_push))
    }

    /// Whether the only server that can send here has gone, or has another key now. Not before
    /// all of them have said theirs.
    fn is_orphaned(&self) -> bool {
        let Some(only) = self.unified.only() else {
            return false;
        };
        let mut lines = self.lines.values();
        !self.lines.is_empty()
            && lines.all(|line| {
                let settings = line.settings.as_ref();
                settings.is_some_and(|own| !may_send(Some(only), own))
            })
    }

    pub fn wake(&self) -> Option<u64> {
        let lines = self.lines.values().filter_map(|line| line.after);
        lines.chain(self.after).min()
    }

    /// Asks and tells whatever is left to do. `on` is what the person chose for this phone.
    pub fn look(
        &mut self,
        accounts: &mut Accounts,
        on: bool,
        platform: &str,
        now: Now,
        alerts: &mut Vec<Alert>,
    ) -> Vec<Do> {
        if !accounts.is_ready() {
            return vec![];
        }
        let wanted = on && self.allowed == Allowed::Yes;
        let all = accounts.all().iter();
        let all: Vec<_> = all
            .map(|own| (own.number, lasting(own), own.is_online()))
            .collect();
        self.lines
            .retain(|number, _| all.iter().any(|(own, ..)| own == number));
        let names: BTreeSet<String> = all.iter().map(|(_, name, _)| name.clone()).collect();
        // Whoever has left this phone may have done so without a network. The server hears it
        // from the others there, who name themselves again.
        let left = self
            .known
            .devices
            .keys()
            .filter(|name| !names.contains(*name));
        let left: BTreeSet<String> = left.map(|name| server_of(name).to_owned()).collect();
        self.known.keep(&names);
        for (number, name, _) in &all {
            if left.contains(server_of(name))
                && let Some(line) = self.lines.get_mut(number)
            {
                line.sent = None;
            }
        }
        let by = self.unified.by();
        if by != self.by {
            // Whoever it was hears that it is over, and the other one has another address.
            if self.forget_address() && self.by == By::System {
                alerts.push(Alert::DropAddress);
            }
            self.by = by.clone();
        }
        if let Some(old) = self.unified.leave(&by) {
            alerts.push(Alert::Unregister(old));
        }
        if self.is_orphaned()
            && let Some(old) = self.unified.end()
        {
            self.forget_address();
            alerts.push(Alert::Unregister(old));
        }
        let only = self.unified.only().map(str::to_owned);
        let mut out = vec![];
        let mut needs = false;
        // Accounts at one server register one after the other. Two at once couldn't name each
        // other, and the second would take the address from the first.
        let is_sending = |number: &u64| {
            let line = self.lines.get(number);
            line.is_some_and(|line| line.sending.is_some())
        };
        let sending = all.iter().filter(|(number, ..)| is_sending(number));
        let mut busy: BTreeSet<&str> = sending.map(|(_, name, _)| server_of(name)).collect();
        for (number, name, online) in &all {
            let line = self.lines.entry(*number).or_default();
            // Also offline, or `wake` would name a moment that has passed, again and again.
            line.after = line.after.filter(|at| *at > now.ticks);
            if !online || line.after.is_some() {
                continue;
            }
            let Some(settings) = &line.settings else {
                if line.asking.is_none()
                    && let Some((ticket, dos)) = accounts.ask(*number, &GetPushSettings {})
                {
                    line.asking = Some(ticket);
                    out.extend(dos);
                }
                continue;
            };
            if wanted && by.fits(settings) && may_send(only.as_deref(), settings) {
                let Some(target) = &self.address else {
                    needs = true;
                    continue;
                };
                let server = server_of(name);
                if busy.contains(server) || line.ending.is_some() || line.sent == self.address {
                    continue;
                }
                let others = self.known.devices.iter();
                let others = others.filter(|(own, _)| *own != name && server_of(own) == server);
                let beside: Vec<Id> = others.map(|(_, device)| device.clone()).collect();
                let device = RegisterDevice {
                    platform: platform.to_owned(),
                    target: target.clone(),
                    beside: beside.clone(),
                };
                let request = Request::post(REGISTER_DEVICE, &device);
                if let Some((ticket, dos)) = accounts.call(*number, request) {
                    line.sending = Some((ticket, target.clone(), beside));
                    busy.insert(server);
                    out.extend(dos);
                }
            } else if !wanted
                && self.allowed != Allowed::Unknown
                && line.ending.is_none()
                && let Some(device) = self.known.devices.get(name).cloned()
                && let Some((op, dos)) = accounts.change(*number, &RevokeDevice { device }, now)
            {
                line.sent = None;
                line.ending = Some(op);
                out.extend(dos);
            }
        }
        if self.after.is_some_and(|at| at <= now.ticks) {
            self.after = None;
            // A distributor may never answer.
            self.finding = false;
        }
        if needs && !self.finding && self.after.is_none() {
            match &by {
                By::System => {
                    self.finding = true;
                    alerts.push(Alert::FindAddress);
                }
                By::App(app) => {
                    let token = accounts.new_id().map(|id| id.as_str().to_owned());
                    let key = self.a_key();
                    if let Some(at) = self.unified.register(app, token, key) {
                        self.finding = true;
                        self.later(now);
                        alerts.push(Alert::Register(at));
                    }
                }
                By::Open | By::Nobody => {}
            }
        }
        // Whoever asks for this phone there then hears that it is gone.
        let idle = all.is_empty() || self.allowed == Allowed::No || !on;
        if idle {
            if let Some(at) = self.unified.end() {
                self.forget_address();
                alerts.push(Alert::Unregister(at));
            } else if self.address.take().is_some() {
                self.finding = false;
                alerts.push(Alert::DropAddress);
            }
        }
        out
    }

    pub fn answered(
        &mut self,
        name: &str,
        number: u64,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: Now,
    ) {
        let Some(line) = self.lines.get_mut(&number) else {
            return;
        };
        if line.asking == Some(ticket) {
            line.asking = None;
            let settings = answer.as_deref().ok().and_then(read::<GetPushSettings>);
            let Some(settings) = settings else {
                line.later(now);
                return;
            };
            line.tries = 0;
            let server = settings.server.clone();
            self.known.servers.insert(name.to_owned(), server);
            line.settings = Some(settings);
        } else if let Some((_, target, beside)) = line.sending.take_if(|(own, ..)| *own == ticket) {
            line.is_refused = false;
            match answer {
                Ok(text) => {
                    line.tries = 0;
                    // Somebody whom it named can have left meanwhile. Then it is said again.
                    let devices = &self.known.devices;
                    let is_here = |one: &Id| devices.values().any(|own| own == one);
                    line.sent = beside.iter().all(is_here).then_some(target);
                    if let Ok(found) = serde_json::from_str::<Registered>(text) {
                        self.known.devices.insert(name.to_owned(), found.device);
                    }
                }
                Err(failure) if failure.code == Code::Unavailable => line.later(now),
                // It would say the same again.
                Err(_) => {
                    line.sent = Some(target);
                    line.is_refused = true;
                }
            }
        }
    }

    pub fn hear(&mut self, name: &str, number: u64, news: &News) {
        let (News::Done { op, .. } | News::Failed { op, .. }) = news else {
            return;
        };
        let line = self.lines.get_mut(&number);
        if let Some(line) = line.filter(|line| line.ending.as_ref() == Some(op)) {
            // If it was refused, the server didn't have this phone any more.
            line.ending = None;
            self.known.devices.remove(name);
        }
    }
}
