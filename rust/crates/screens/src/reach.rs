//! Whether a server can wake this phone, and whether it may. A server without a relay can't,
//! and then nobody is asked for anything.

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

use crate::{alerts::Alert, lasting};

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
    /// On its way to the server.
    sending: Option<(u64, PushTarget)>,
    /// The server has this one, or refused it.
    sent: Option<PushTarget>,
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
    /// Where Apple or Google find this phone.
    address: Option<PushTarget>,
    /// The app was asked for it.
    finding: bool,
    /// Nobody could say it. It isn't asked for again before this.
    after: Option<u64>,
    tries: u32,
    lines: BTreeMap<u64, Line>,
}

impl Reach {
    /// `known` is what [`Self::known`] was in the last run.
    pub fn new(known: Known) -> Self {
        Self {
            known,
            ..Self::default()
        }
    }

    pub fn found(&mut self, address: Option<PushTarget>, now: Now) {
        self.finding = false;
        if address.is_some() {
            self.tries = 0;
            self.after = None;
        } else {
            self.after = Some(now.ticks + (AGAIN << self.tries.min(LONGEST)));
            self.tries += 1;
        }
        self.address = address;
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
        all.any(|settings| settings.relay)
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
        self.known
            .keep(&all.iter().map(|(_, name, _)| name.clone()).collect());
        let mut out = vec![];
        let mut needs = false;
        for (number, name, online) in &all {
            let line = self.lines.entry(*number).or_default();
            if !online || line.after.is_some_and(|at| at > now.ticks) {
                continue;
            }
            line.after = None;
            let Some(settings) = &line.settings else {
                if line.asking.is_none()
                    && let Some((ticket, dos)) = accounts.ask(*number, &GetPushSettings {})
                {
                    line.asking = Some(ticket);
                    out.extend(dos);
                }
                continue;
            };
            if wanted && settings.relay {
                let Some(target) = &self.address else {
                    needs = true;
                    continue;
                };
                if line.sending.is_some() || line.ending.is_some() || line.sent == self.address {
                    continue;
                }
                let device = RegisterDevice {
                    platform: platform.to_owned(),
                    target: target.clone(),
                };
                let request = Request::post(REGISTER_DEVICE, &device);
                if let Some((ticket, dos)) = accounts.call(*number, request) {
                    line.sending = Some((ticket, target.clone()));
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
        }
        if needs && !self.finding && self.after.is_none() {
            self.finding = true;
            alerts.push(Alert::FindAddress);
        }
        // Whoever asks for this phone there then hears that it is gone.
        let idle = all.is_empty() || self.allowed == Allowed::No || !on;
        if idle && self.address.take().is_some() {
            self.finding = false;
            alerts.push(Alert::DropAddress);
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
        } else if line.sending.as_ref().is_some_and(|(own, _)| *own == ticket) {
            let target = line.sending.take().map(|(_, target)| target);
            match answer {
                Ok(text) => {
                    line.tries = 0;
                    line.sent = target;
                    if let Ok(found) = serde_json::from_str::<Registered>(text) {
                        self.known.devices.insert(name.to_owned(), found.device);
                    }
                }
                Err(failure) if failure.code == Code::Unavailable => line.later(now),
                // It would say the same again.
                Err(_) => line.sent = target,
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
