//! Adding a workspace: first its server's address, then the steps of signing in, which
//! `aulora-api-client` decides.

use aulora_api::identity::{Device, Removed, Return};
use aulora_api_client::{
    Gate, OLD_SERVER, Origin, Reply,
    sign_in::{Effect, PendingVisit, Session, SignIn, Step, Ticket},
};

use crate::{Ask, Asked, Do, Refusal, Tickets};

const UNREACHABLE: &str = "Can’t reach that server. Check the address and your connection.";
const UNKNOWN: &str = "That isn’t an Aulora server, or it’s having trouble. Check the address.";
const OLD_CLIENT: &str = "This server needs a newer version of the app. Update Aulora first.";
const UNCLAIMED: &str = "Nobody has set up this server yet. Whoever runs it has to open its \
    address in a browser first and enter the setup code.";
const NO_RANDOMNESS: &str = "This device couldn’t start a secure sign-in.";
const NO_BROWSER: &str = "No browser could open the sign-in page.";

/// Why someone can't go on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Nothing was sent, because of the server's certificate.
    Refused(Refusal),
    Said(String),
}

impl Problem {
    pub fn message(&self) -> &str {
        match self {
            Self::Refused(refusal) => refusal.message(),
            Self::Said(text) => text,
        }
    }
}

impl From<&str> for Problem {
    fn from(text: &str) -> Self {
        Self::Said(text.to_owned())
    }
}

/// What someone does while they add a workspace. Whatever doesn't fit the step that they
/// are at does nothing. It can hold a password, so it can't be printed.
pub enum Act<'a> {
    /// The first step, before [`Enter::rules`] are there.
    Address(&'a str),
    Password {
        email: &'a str,
        password: &'a str,
    },
    Register {
        name: &'a str,
        email: &'a str,
        password: &'a str,
    },
    /// The mailed code, or the one of the second step.
    Code(&'a str),
    /// Ask for a link to choose a new password.
    Forgot(&'a str),
    /// Sign in with this provider, in the browser.
    Provider(&'a str),
    Retry,
    /// Send the code again.
    Resend,
    ShowRegister,
    ShowForgot,
}

/// What came of a step, beyond what the screen shows.
pub(crate) enum Outcome {
    Nothing,
    Do(Do),
    /// Save the visit, and then open the page.
    Visit(String, PendingVisit),
    Done(Box<Session>),
}

/// Someone who is adding a workspace.
pub struct Enter {
    problem: Option<Problem>,
    /// The server that is being asked which version it runs.
    checking: Option<(u64, Origin)>,
    rules: Option<SignIn>,
    /// Tells this attempt to sign in from every other.
    attempt: u64,
    /// The visit that is being saved, by the ticket of that.
    opening: Option<u64>,
    device: Device,
}

impl Enter {
    pub(crate) fn new(device: Device) -> Self {
        Self {
            problem: None,
            checking: None,
            rules: None,
            attempt: 0,
            opening: None,
            device,
        }
    }

    /// Goes on with `rules`. Answers to an earlier attempt no longer count.
    fn attempt(&mut self, rules: SignIn, tickets: &mut Tickets) {
        self.rules = Some(rules);
        self.attempt = tickets.next();
    }

    /// This visit is being saved, and then its page opens.
    pub(crate) fn opens(&mut self, ticket: u64) {
        self.opening = Some(ticket);
    }

    /// The visit is saved. Whether someone still waits for its page: they can have gone
    /// back, to another provider or to another server.
    pub(crate) fn still_opens(&self, ticket: u64) -> bool {
        self.opening == Some(ticket) && self.is_visiting()
    }

    /// Someone is in the browser, and expected back.
    pub(crate) fn is_visiting(&self) -> bool {
        let rules = self.rules.as_ref();
        rules.is_some_and(|rules| *rules.step() == Step::Browser)
    }

    /// The server, the step and the ways to sign in. Nothing while someone still has to
    /// name a server.
    pub fn rules(&self) -> Option<&SignIn> {
        self.rules.as_ref()
    }

    /// Something is on its way that someone has to wait for.
    pub fn is_busy(&self) -> bool {
        match &self.rules {
            // While the browser is in front, the ways to sign in may still be on their way.
            Some(rules) => rules.is_busy() && *rules.step() != Step::Browser,
            None => self.checking.is_some(),
        }
    }

    pub fn problem(&self) -> Option<Problem> {
        let said = || Some(self.rules.as_ref()?.problem()?.into());
        self.problem.clone().or_else(said)
    }

    /// The app was ended while the browser was in front.
    pub(crate) fn resume(device: Device, visit: PendingVisit, tickets: &mut Tickets) -> (Self, Do) {
        let mut this = Self::new(device.clone());
        let (rules, effect) = SignIn::resume(visit, device);
        this.attempt(rules, tickets);
        let first = match this.follow(Some(effect), tickets) {
            Outcome::Do(first) => first,
            // It always begins with a request.
            _ => unreachable!("resuming asks for the ways to sign in"),
        };
        (this, first)
    }

    fn follow(&mut self, effect: Option<Effect>, tickets: &mut Tickets) -> Outcome {
        match effect {
            None => Outcome::Nothing,
            Some(Effect::Send(ticket, request)) => {
                let Some(rules) = &self.rules else {
                    return Outcome::Nothing;
                };
                Outcome::Do(Do::Send {
                    ticket: tickets.ask(Asked::SignIn {
                        attempt: self.attempt,
                        ticket,
                        origin: rules.origin().clone(),
                    }),
                    origin: rules.origin().clone(),
                    token: None,
                    ask: Ask::from(request),
                })
            }
            Some(Effect::Open { page, visit }) => Outcome::Visit(page, visit),
            Some(Effect::Done(session)) => Outcome::Done(session),
        }
    }

    fn step(
        &mut self,
        tickets: &mut Tickets,
        step: impl FnOnce(&mut SignIn) -> Option<Effect>,
    ) -> Outcome {
        self.problem = None;
        let effect = self.rules.as_mut().and_then(step);
        self.follow(effect, tickets)
    }

    pub(crate) fn act(
        &mut self,
        act: Act<'_>,
        now: i64,
        random: Option<[u8; 64]>,
        tickets: &mut Tickets,
    ) -> Outcome {
        if self.rules.is_none() {
            return match act {
                Act::Address(address) => self.check(address, tickets),
                _ => Outcome::Nothing,
            };
        }
        if matches!(act, Act::Provider(_)) && random.is_none() {
            self.problem = Some(NO_RANDOMNESS.into());
            return Outcome::Nothing;
        }
        self.step(tickets, |rules| match act {
            // The server is chosen. Going back leads to another.
            Act::Address(_) => None,
            Act::Password { email, password } => rules.password(email, password),
            Act::Register {
                name,
                email,
                password,
            } => rules.register(name, email, password),
            Act::Code(code) => rules.code(code),
            Act::Forgot(email) => rules.forgot(email),
            Act::Provider(id) => rules.provider(id, now, random?),
            Act::Retry => rules.retry(),
            Act::Resend => rules.resend(),
            Act::ShowRegister => {
                rules.show_register();
                None
            }
            Act::ShowForgot => {
                rules.show_forgot();
                None
            }
        })
    }

    /// Asks the server which version it runs. Nothing else goes to it before that.
    fn check(&mut self, address: &str, tickets: &mut Tickets) -> Outcome {
        self.problem = None;
        self.checking = None;
        match Origin::parse(address) {
            Ok(origin) => {
                let ticket = tickets.ask(Asked::Check);
                self.checking = Some((ticket, origin.clone()));
                Outcome::Do(Do::Check { ticket, origin })
            }
            Err(problem) => {
                self.problem = Some(problem.message().into());
                Outcome::Nothing
            }
        }
    }

    pub(crate) fn checked(
        &mut self,
        ticket: u64,
        gate: Gate,
        refused: Option<Refusal>,
        tickets: &mut Tickets,
    ) -> Outcome {
        // The person may have changed the address or gone back since.
        let Some((_, origin)) = self.checking.take_if(|(asked, _)| *asked == ticket) else {
            return Outcome::Nothing;
        };
        let problem = match (gate, refused) {
            (Gate::Open(_), _) => {
                let (rules, effect) = SignIn::new(origin, self.device.clone(), Return::App);
                self.attempt(rules, tickets);
                return self.follow(Some(effect), tickets);
            }
            (_, Some(refused)) => {
                self.problem = Some(Problem::Refused(refused));
                return Outcome::Nothing;
            }
            (Gate::OldServer, _) => OLD_SERVER,
            (Gate::OldClient { .. }, _) => OLD_CLIENT,
            (Gate::Offline, _) => UNREACHABLE,
            (Gate::Unknown, _) => UNKNOWN,
        };
        self.problem = Some(problem.into());
        Outcome::Nothing
    }

    /// Nobody can sign in there or register, so it says that instead of refusing everything.
    pub(crate) fn unclaimed(&mut self, ticket: u64) -> Outcome {
        if self
            .checking
            .take_if(|(asked, _)| *asked == ticket)
            .is_some()
        {
            self.problem = Some(UNCLAIMED.into());
        }
        Outcome::Nothing
    }

    /// An answer can come after the person has gone to another server. Its session must
    /// never be taken for one there.
    pub(crate) fn replied(
        &mut self,
        attempt: u64,
        ticket: Ticket,
        reply: Option<Reply>,
        refused: Option<Refusal>,
        tickets: &mut Tickets,
    ) -> Outcome {
        if self.rules.is_none() || self.attempt != attempt {
            return Outcome::Nothing;
        }
        let outcome = self.step(tickets, |rules| rules.reply(ticket, reply));
        // It says more than that the server can't be reached.
        self.problem = refused.map(Problem::Refused);
        outcome
    }

    /// Whether the browser comes back to this sign-in with that address.
    pub(crate) fn awaits(&self, address: &str) -> bool {
        let rules = self.rules.as_ref();
        rules.is_some_and(|rules| rules.is_way_back(address))
    }

    /// The browser came back with this address.
    pub(crate) fn returned(&mut self, address: &str, now: i64, tickets: &mut Tickets) -> Outcome {
        // Anything on this device can open a link here. What someone is reading on the page
        // must not go because of that either.
        if !self.awaits(address) {
            return Outcome::Nothing;
        }
        self.step(tickets, |rules| rules.returned(address, now))
    }

    /// The page for a provider couldn't be opened.
    pub(crate) fn stuck(&mut self) {
        if let Some(rules) = &mut self.rules {
            rules.back();
        }
        self.problem = Some(NO_BROWSER.into());
    }

    pub(crate) fn say(&mut self, text: &str) {
        self.problem = Some(text.into());
    }

    /// False if the person wants to leave.
    pub(crate) fn back(&mut self) -> bool {
        self.problem = None;
        self.checking = None;
        match &mut self.rules {
            Some(rules) => {
                if !rules.back() {
                    self.rules = None;
                }
                true
            }
            None => false,
        }
    }
}

/// What the server took away when someone proved an address for the first time.
pub fn explain(removed: &Removed) -> Option<String> {
    let mut parts = vec![];
    if removed.password {
        parts.push("the old password".to_owned());
    }
    if !removed.providers.is_empty() {
        parts.push(format!("sign-in with {}", removed.providers.join(", ")));
    }
    if removed.sessions > 0 {
        parts.push(format!("{} open sessions", removed.sessions));
    }
    (!parts.is_empty()).then(|| {
        format!(
            "Nobody had confirmed this address before, so these were removed from the \
             account: {}.",
            parts.join(", ")
        )
    })
}
