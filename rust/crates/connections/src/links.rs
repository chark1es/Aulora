//! Connecting accounts at other services, and taking that back.

use aulora_account::Do;
use aulora_api::{
    Failure, Id,
    connections::{
        Access, Activate, Connection, Connections, Discard, Disconnect, GetSetup, Pending,
        RemoveGithubApp, Service, Setup, Started, State,
    },
    files::{AffectedLink, PreviewDisconnect},
    identity::Return,
};
use aulora_api_client::{Secret, sign_in::PendingVisit};
use serde::{Deserialize, Serialize};

use crate::{
    Ctx, Part,
    cabinet::{Came, Job},
    loaded::{Loaded, parse},
};

const LIST: &str = "connections.list";
const VISIT: &str = "connections.visit";
const NO_CHANCE: &str = "This device can’t make a safe connection right now. Try again.";
const TOO_LATE: &str = "That took too long. Try again.";

/// What someone went to the browser for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Goal {
    Connect(Service, Access),
    /// An owner registers a GitHub App for this server.
    App,
}

/// How far someone is with connecting an account.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    /// The server prepares the visit.
    Starting(Goal),
    /// The browser is open. They can give up, or open it again.
    Away(Goal),
    /// The browser came back.
    Collecting(Goal),
    /// Whether this is the right account. See
    /// [`confirm`](aulora_client_connections::connect::confirm).
    Asks(Pending),
    /// They agreed, and the server hasn't answered yet.
    Settling(Service),
}

/// The visit, as the device keeps it while the browser is in front.
#[derive(Serialize, Deserialize)]
struct Away {
    goal: Goal,
    visit: PendingVisit,
}

/// The connections, as they were read last.
#[derive(Serialize, Deserialize)]
struct Kept {
    at: i64,
    all: Vec<Connection>,
}

enum Act {
    Activate,
    Disconnect(Service),
    RemoveApp,
}

pub struct Links {
    back: Return,
    all: Loaded<Vec<Connection>>,
    setup: Loaded<Vec<Setup>>,
    affected: Loaded<Vec<AffectedLink>>,
    stage: Stage,
    away: Option<Away>,
    /// Whether the device has said which visit it knows.
    recalled: bool,
    /// The browser came back before that.
    arrived: Option<Secret>,
    asking: Option<u64>,
    acts: Vec<(Id, Act)>,
    problem: Option<Failure>,
}

impl Links {
    pub(crate) fn new(back: Return) -> Self {
        Self {
            back,
            all: Loaded::default(),
            setup: Loaded::default(),
            affected: Loaded::default(),
            stage: Stage::Idle,
            away: None,
            recalled: false,
            arrived: None,
            asking: None,
            acts: vec![],
            problem: None,
        }
    }

    /// One for each service, once the server has said it.
    pub fn all(&self) -> &Loaded<Vec<Connection>> {
        &self.all
    }

    pub fn get(&self, service: Service) -> Option<&Connection> {
        self.all.get()?.iter().find(|one| one.service == service)
    }

    /// The connection of a service that is in use.
    pub fn active(&self, service: Service) -> Option<&Connection> {
        self.get(service).filter(|one| one.state == State::Active)
    }

    /// For owners, after [`Services::open_setup`](crate::Services::open_setup).
    pub fn setup(&self) -> &Loaded<Vec<Setup>> {
        &self.setup
    }

    /// The files whose link to Google Drive ends with the connection, after
    /// [`Services::open_affected`](crate::Services::open_affected). Show them before someone
    /// disconnects, and hand their IDs over then.
    pub fn affected(&self) -> &Loaded<Vec<AffectedLink>> {
        &self.affected
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Why the last thing didn't work. With `ConfirmRequired`, ask the person for a proof of
    /// who they are, and try again.
    pub fn problem(&self) -> Option<&Failure> {
        self.problem.as_ref()
    }

    /// Whether someone disconnects this service now.
    pub fn is_ending(&self, service: Service) -> bool {
        let ends = |act: &Act| matches!(act, Act::Disconnect(own) if *own == service);
        self.acts.iter().any(|(_, act)| ends(act))
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::Starting(_) | Stage::Collecting(_) | Stage::Settling(_)
        )
    }

    fn fails(&mut self, ctx: &mut Ctx<'_>, failure: Failure) {
        self.stage = Stage::Idle;
        self.problem = Some(failure);
        ctx.changed(Part::Links);
    }

    fn says(&mut self, ctx: &mut Ctx<'_>, words: &str) {
        let failure = Failure {
            code: aulora_api::Code::Invalid,
            message: words.into(),
            retry_after_ms: None,
        };
        self.fails(ctx, failure);
    }

    pub(crate) fn begin(&self, ctx: &mut Ctx<'_>) {
        ctx.step.jobs.extend([Job::read(VISIT), Job::read(LIST)]);
    }

    pub(crate) fn refresh(&mut self, ctx: &mut Ctx<'_>) {
        let ticket = ctx.ask(&Connections {});
        self.all.asks(ticket);
    }

    pub(crate) fn open_setup(&mut self, ctx: &mut Ctx<'_>) {
        let ticket = ctx.ask(&GetSetup {});
        self.setup.asks(ticket);
        ctx.changed(Part::Links);
    }

    pub(crate) fn open_affected(&mut self, ctx: &mut Ctx<'_>) {
        let ticket = ctx.ask(&PreviewDisconnect {});
        self.affected.asks(ticket);
        ctx.changed(Part::Links);
    }

    /// Goes to the browser. An older visit is forgotten.
    pub(crate) fn go(&mut self, ctx: &mut Ctx<'_>, goal: Goal, organization: Option<String>) {
        if self.is_busy() {
            return;
        }
        self.problem = None;
        self.forget(ctx);
        let random = ctx.accounts.random();
        let origin = ctx.accounts.account(ctx.number);
        let origin = origin.map(|one| one.kept.origin.clone());
        let (Some(random), Some(origin)) = (random, origin) else {
            self.says(ctx, NO_CHANCE);
            return;
        };
        let (back, now) = (self.back, ctx.now.unix);
        let (request, visit) = match goal {
            Goal::Connect(service, access) => {
                PendingVisit::to_service(&origin, back, (service, access), now, random)
            }
            Goal::App => PendingVisit::to_github_app(&origin, back, organization, now, random),
        };
        self.asking = ctx.call(request);
        self.away = Some(Away { goal, visit });
        self.stage = Stage::Starting(goal);
        ctx.changed(Part::Links);
    }

    fn forget(&mut self, ctx: &mut Ctx<'_>) {
        if self.away.take().is_some() {
            ctx.step.jobs.push(Job::write(VISIT, String::new()));
        }
        self.asking = None;
        self.stage = Stage::Idle;
    }

    /// The person doesn't go on, or says that it isn't the right account.
    pub(crate) fn cancel(&mut self, ctx: &mut Ctx<'_>) {
        if let Stage::Asks(pending) = &self.stage {
            // Without an answer, the server gives it back by itself.
            let pending = pending.id.clone();
            let _ = ctx.change(&Discard { pending });
        } else if matches!(self.stage, Stage::Settling(_)) {
            return;
        }
        self.forget(ctx);
        self.problem = None;
        ctx.changed(Part::Links);
    }

    pub(crate) fn agree(&mut self, ctx: &mut Ctx<'_>) {
        let Stage::Asks(pending) = &self.stage else {
            return;
        };
        let (service, pending) = (pending.service, pending.id.clone());
        let Some(op) = ctx.change(&Activate { pending }) else {
            self.says(ctx, NO_CHANCE);
            return;
        };
        self.acts.push((op, Act::Activate));
        self.stage = Stage::Settling(service);
        ctx.changed(Part::Links);
    }

    pub(crate) fn disconnect(
        &mut self,
        ctx: &mut Ctx<'_>,
        service: Service,
        reviewed: Vec<String>,
    ) {
        if self.is_ending(service) {
            return;
        }
        self.problem = None;
        if let Some(op) = ctx.change(&Disconnect { service, reviewed }) {
            self.acts.push((op, Act::Disconnect(service)));
        }
        ctx.changed(Part::Links);
    }

    pub(crate) fn remove_app(&mut self, ctx: &mut Ctx<'_>) {
        self.problem = None;
        if let Some(op) = ctx.change(&RemoveGithubApp {}) {
            self.acts.push((op, Act::RemoveApp));
        }
        ctx.changed(Part::Links);
    }

    /// Any program can open such an address, so only the way back from this visit counts.
    pub(crate) fn returned(&mut self, ctx: &mut Ctx<'_>, address: &Secret) {
        if !self.recalled {
            self.arrived = Some(address.clone());
            return;
        }
        let Some(Away { goal, visit }) = &self.away else {
            return;
        };
        let goal = *goal;
        let request = match goal {
            Goal::Connect(..) => match visit.collect(address.expose(), ctx.now.unix) {
                Some(result) => result.map(Some),
                None => return,
            },
            Goal::App => match visit.registered(address.expose()) {
                Some(result) => result.map(|()| None),
                None => return,
            },
        };
        // It works once.
        self.forget(ctx);
        match request {
            Err(words) => self.says(ctx, words),
            Ok(Some(request)) => {
                self.asking = ctx.call(request);
                self.stage = Stage::Collecting(goal);
                ctx.changed(Part::Links);
            }
            Ok(None) => {
                ctx.tell("The GitHub App is registered. Everyone can connect GitHub now.");
                self.open_setup(ctx);
                self.refresh(ctx);
            }
        }
    }

    /// True if the connections are different now.
    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> Option<bool> {
        if self.all.answered(ticket, answer, ctx.server) {
            if let (Some(all), Some(at)) = (self.all.get(), self.all.at()) {
                let kept = Kept {
                    at,
                    all: all.clone(),
                };
                let text = serde_json::to_string(&kept).unwrap_or_default();
                ctx.step.jobs.push(Job::write(LIST, text));
            }
            ctx.changed(Part::Links);
            return Some(true);
        }
        if self.setup.answered(ticket, answer, ctx.server)
            || self.affected.answered(ticket, answer, ctx.server)
        {
            ctx.changed(Part::Links);
            return Some(false);
        }
        if self.asking != Some(ticket) {
            return None;
        }
        self.asking = None;
        match self.stage {
            Stage::Starting(goal) => match parse::<Started>(answer) {
                Ok(started) => {
                    let account = ctx.accounts.account(ctx.number);
                    let leads =
                        account.is_some_and(|own| may_lead(&own.kept.origin, &started.url));
                    if !leads {
                        self.away = None;
                        self.says(ctx, NOT_A_PAGE);
                        return Some(false);
                    }
                    // The app can be gone by the time the browser comes back.
                    let text = self.away.as_ref().map(serde_json::to_string);
                    let text = text.and_then(Result::ok).unwrap_or_default();
                    ctx.step.jobs.push(Job::write(VISIT, text));
                    ctx.step.dos.push(Do::Browse(started.url));
                    self.stage = Stage::Away(goal);
                    ctx.changed(Part::Links);
                }
                Err(failure) => {
                    self.away = None;
                    self.fails(ctx, failure);
                }
            },
            Stage::Collecting(_) => match parse::<Pending>(answer) {
                Ok(pending) => {
                    self.stage = Stage::Asks(pending);
                    ctx.changed(Part::Links);
                }
                Err(failure) => self.fails(ctx, failure),
            },
            _ => {}
        }
        Some(false)
    }

    /// Whether an operation is one of these.
    pub(crate) fn knows(&self, op: &Id) -> bool {
        self.acts.iter().any(|(own, _)| own == op)
    }

    /// Whether it was one of these.
    pub(crate) fn done(
        &mut self,
        ctx: &mut Ctx<'_>,
        op: &Id,
        result: Result<(), &Failure>,
    ) -> bool {
        let Some(at) = self.acts.iter().position(|(own, _)| own == op) else {
            return false;
        };
        let (_, act) = self.acts.remove(at);
        if matches!(act, Act::Activate) {
            self.stage = Stage::Idle;
        }
        if let Err(failure) = result {
            self.problem = Some(failure.clone());
            if matches!(act, Act::Disconnect(Service::GoogleDrive)) {
                // There can be others by now, and the person has to see those too.
                self.open_affected(ctx);
            }
        }
        if matches!(act, Act::RemoveApp) {
            self.open_setup(ctx);
        }
        // Also after a refusal, because then things aren't as the person thought.
        self.refresh(ctx);
        ctx.changed(Part::Links);
        true
    }

    /// What the device had. True if the connections are different now.
    pub(crate) fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: &Came) -> bool {
        let Came::Found(text) = came else {
            return false;
        };
        match slot {
            LIST => {
                let Ok(kept) = serde_json::from_str::<Kept>(text) else {
                    return false;
                };
                self.all.recall(kept.all, kept.at);
                ctx.changed(Part::Links);
                true
            }
            VISIT => {
                self.recalled = true;
                let away = serde_json::from_str::<Away>(text).ok();
                // Someone may have begun another one already.
                if let Some(away) = away.filter(|_| self.stage == Stage::Idle) {
                    self.stage = Stage::Away(away.goal);
                    self.away = Some(away);
                    ctx.changed(Part::Links);
                }
                if let Some(address) = self.arrived.take() {
                    self.returned(ctx, &address);
                }
                false
            }
            _ => false,
        }
    }

    pub(crate) fn tick(&mut self, ctx: &mut Ctx<'_>) {
        let late = |away: &Away| away.visit.is_over(ctx.now.unix);
        if matches!(self.stage, Stage::Away(_)) && self.away.as_ref().is_some_and(late) {
            self.forget(ctx);
            self.says(ctx, TOO_LATE);
        }
        if matches!(&self.stage, Stage::Asks(pending) if pending.expires_at <= ctx.server) {
            self.says(ctx, TOO_LATE);
        }
    }

    /// When to call that again, by the server's clock.
    pub(crate) fn wake(&self, server: i64) -> Option<i64> {
        match &self.stage {
            // How long is left isn't known here, so look now and then.
            Stage::Away(_) => Some(server + 60_000),
            Stage::Asks(pending) => Some(pending.expires_at),
            _ => None,
        }
    }
}
