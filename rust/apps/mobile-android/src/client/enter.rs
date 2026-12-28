//! Adding a workspace: first its server's address, then the steps of signing in, which
//! `aulora-api-client` decides.

use aulora_api::identity::{Device, Removed, Return};
use aulora_api_client::{
    Gate, OLD_SERVER, Origin, Reply,
    sign_in::{Effect, PendingVisit, Session, SignIn, Step, Ticket},
};

use super::{
    Ask, Asked, Do, Refusal, Tickets,
    view::{Action, Button, Kind, Shape, Typed, View},
};

const ADDRESS: &str = "Enter the address of your workspace’s server.";
const UNREACHABLE: &str = "Can’t reach that server. Check the address and your connection.";
const UNKNOWN: &str = "That isn’t an Aulora server, or it’s having trouble. Check the address.";
const OLD_CLIENT: &str = "This server needs a newer version of the app. Update Aulora first.";
const NO_RANDOMNESS: &str = "This device couldn’t start a secure sign-in.";
const NO_BROWSER: &str = "No browser could open the sign-in page.";

/// What came of a step, beyond what the screen shows.
pub enum Outcome {
    Nothing,
    Do(Do),
    /// Save the visit, and then open the page.
    Visit(String, PendingVisit),
    Done(Box<Session>),
}

pub struct Enter {
    typed: Typed,
    problem: Option<String>,
    /// The server that is being asked which version it runs.
    checking: Option<(u64, Origin)>,
    rules: Option<SignIn>,
    device: Device,
    /// Whether there is anything to go back to from the first step.
    has_others: bool,
}

impl Enter {
    pub fn new(device: Device, has_others: bool, problem: Option<String>) -> Self {
        Self {
            typed: Typed::default(),
            problem,
            checking: None,
            rules: None,
            device,
            has_others,
        }
    }

    /// The app was ended while the browser was in front.
    pub(super) fn resume(
        device: Device,
        has_others: bool,
        visit: PendingVisit,
        tickets: &mut Tickets,
    ) -> (Self, Do) {
        let mut this = Self::new(device.clone(), has_others, None);
        this.typed
            .put(Kind::Address, visit.origin.as_str().to_owned());
        let (rules, effect) = SignIn::resume(visit, device);
        this.rules = Some(rules);
        let first = match this.follow(Some(effect), tickets) {
            Outcome::Do(first) => first,
            // It always begins with a request.
            _ => unreachable!("resuming asks for the ways to sign in"),
        };
        (this, first)
    }

    pub fn remember(&mut self, typed: &Typed) {
        self.typed.keep(typed);
    }

    fn follow(&mut self, effect: Option<Effect>, tickets: &mut Tickets) -> Outcome {
        match effect {
            None => Outcome::Nothing,
            Some(Effect::Send(ticket, request)) => {
                let Some(rules) = &self.rules else {
                    return Outcome::Nothing;
                };
                Outcome::Do(Do::Send {
                    ticket: tickets.ask(Asked::SignIn(ticket)),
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

    pub(super) fn act(
        &mut self,
        action: &Action,
        typed: &Typed,
        now: i64,
        random: Option<[u8; 64]>,
        tickets: &mut Tickets,
    ) -> Outcome {
        self.typed.keep(typed);
        let get = |kind| typed.get(kind);
        if self.rules.is_none() {
            return match action {
                Action::Continue => self.check(typed.get(Kind::Address), tickets),
                _ => Outcome::Nothing,
            };
        }
        match action {
            Action::Continue => self.step(tickets, |rules| match rules.step() {
                Step::Ways => rules.password(get(Kind::Email), get(Kind::Password)),
                Step::Register => {
                    rules.register(get(Kind::Name), get(Kind::Email), get(Kind::NewPassword))
                }
                Step::Verify { .. } | Step::Factor => rules.code(get(Kind::Code)),
                Step::Forgot => rules.forgot(get(Kind::Email)),
                _ => None,
            }),
            Action::Retry => self.step(tickets, SignIn::retry),
            Action::Resend => self.step(tickets, SignIn::resend),
            Action::Register => self.step(tickets, |rules| {
                rules.show_register();
                None
            }),
            Action::Forgot => self.step(tickets, |rules| {
                rules.show_forgot();
                None
            }),
            Action::Provider(id) => match random {
                Some(random) => self.step(tickets, |rules| rules.provider(id, now, random)),
                None => {
                    self.problem = Some(NO_RANDOMNESS.into());
                    Outcome::Nothing
                }
            },
            _ => Outcome::Nothing,
        }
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

    pub(super) fn checked(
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
                self.rules = Some(rules);
                return self.follow(Some(effect), tickets);
            }
            (_, Some(refused)) => refused.message(),
            (Gate::OldServer, _) => OLD_SERVER,
            (Gate::OldClient { .. }, _) => OLD_CLIENT,
            (Gate::Offline, _) => UNREACHABLE,
            (Gate::Unknown, _) => UNKNOWN,
        };
        self.problem = Some(problem.into());
        Outcome::Nothing
    }

    pub(super) fn replied(
        &mut self,
        ticket: Ticket,
        reply: Option<Reply>,
        refused: Option<Refusal>,
        tickets: &mut Tickets,
    ) -> Outcome {
        let outcome = self.step(tickets, |rules| rules.reply(ticket, reply));
        // It says more than that the server can't be reached.
        self.problem = refused.map(|refused| refused.message().into());
        outcome
    }

    /// The browser came back with this address.
    pub(super) fn returned(&mut self, address: &str, now: i64, tickets: &mut Tickets) -> Outcome {
        self.step(tickets, |rules| rules.returned(address, now))
    }

    /// The page for a provider couldn't be opened.
    pub fn stuck(&mut self) {
        if let Some(rules) = &mut self.rules {
            rules.back();
        }
        self.problem = Some(NO_BROWSER.into());
    }

    pub fn say(&mut self, text: &str) {
        self.problem = Some(text.into());
    }

    /// False if the person wants to leave.
    pub fn back(&mut self) -> bool {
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

    pub fn view(&self) -> View {
        let Some(rules) = &self.rules else {
            let busy = self.checking.is_some();
            return View {
                shape: Shape {
                    title: "Add a workspace".into(),
                    text: Some(ADDRESS.into()),
                    fields: vec![Kind::Address],
                    buttons: vec![Button::main(Action::Continue, "Continue")],
                    goes_back: self.has_others,
                    is_list: false,
                },
                status: self.status(None, busy),
                busy,
                rows: vec![],
            };
        };
        let methods = rules.methods();
        let mut fields = vec![];
        let mut buttons = vec![];
        let mut text = None;
        let title = match rules.step() {
            Step::Asking => {
                if !rules.is_busy() {
                    buttons.push(Button::main(Action::Retry, "Try again"));
                }
                "Sign in"
            }
            Step::Ways => {
                if methods.is_some_and(|methods| methods.local) {
                    fields = vec![Kind::Email, Kind::Password];
                    buttons.push(Button::main(Action::Continue, "Sign in"));
                }
                for provider in methods.into_iter().flat_map(|methods| &methods.providers) {
                    let label = format!("Continue with {}", provider.name);
                    buttons.push(Button::other(Action::Provider(provider.id.clone()), label));
                }
                if methods.is_some_and(|methods| methods.local) {
                    buttons.push(Button::other(Action::Forgot, "Forgot your password?"));
                }
                if methods.is_some_and(|methods| methods.register) {
                    buttons.push(Button::other(Action::Register, "Create an account"));
                }
                if buttons.is_empty() {
                    text = Some("This server has no way to sign in. Ask its operator.".into());
                }
                "Sign in"
            }
            Step::Register => {
                fields = vec![Kind::Name, Kind::Email, Kind::NewPassword];
                buttons.push(Button::main(Action::Continue, "Create account"));
                "Create an account"
            }
            Step::Verify { email } => {
                text = Some(format!("Enter the code that was mailed to {email}."));
                fields = vec![Kind::Code];
                buttons.push(Button::main(Action::Continue, "Confirm"));
                buttons.push(Button::other(Action::Resend, "Send it again"));
                "Confirm your address"
            }
            Step::Factor => {
                let from = "Enter the code from your authenticator app, or a backup code.";
                text = Some(from.into());
                fields = vec![Kind::Code];
                buttons.push(Button::main(Action::Continue, "Continue"));
                "Second step"
            }
            Step::Forgot => {
                text = Some("You’ll get a link to choose a new password.".into());
                fields = vec![Kind::Email];
                buttons.push(Button::main(Action::Continue, "Send the link"));
                "Forgot your password?"
            }
            Step::LinkSent { email } => {
                text = Some(format!(
                    "If {email} has an account, a link is on its way. Choose a new password \
                     there, and then sign in here."
                ));
                buttons.push(Button::main(Action::Back, "Back to sign-in"));
                "Check your mail"
            }
            Step::Browser => {
                text = Some("Go on in your browser. It leads back here.".into());
                buttons.push(Button::other(Action::Back, "Cancel"));
                "Sign in"
            }
            Step::Done => "Sign in",
        };
        let host = rules.origin().as_str();
        let host = host.split_once("://").map_or(host, |(_, host)| host);
        let text = match text {
            Some(text) => format!("{host}\n\n{text}"),
            None => host.to_owned(),
        };
        // While the browser is in front, the ways to sign in may still be on their way.
        let busy = rules.is_busy() && *rules.step() != Step::Browser;
        View {
            shape: Shape {
                title: title.into(),
                text: Some(text),
                fields,
                buttons,
                goes_back: true,
                is_list: false,
            },
            status: self.status(rules.problem(), busy),
            busy,
            rows: vec![],
        }
    }

    fn status(&self, problem: Option<&str>, busy: bool) -> Option<String> {
        if busy {
            return Some("One moment…".into());
        }
        self.problem.clone().or(problem.map(str::to_owned))
    }

    /// What was typed before, for a field that may show it again.
    pub fn typed(&self, kind: Kind) -> &str {
        self.typed.get(kind)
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
