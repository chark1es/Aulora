//! Signing in, one step at a time. Each method is something that a person did, and
//! gives at most one thing to do about it. The answer to a request comes back through
//! [`SignIn::reply`], with the ticket of the request that it belongs to.
//!
//! Nothing here prints a password, code or token, not even with `Debug`.

use aulora_api::{
    Code, Id,
    identity::{
        Answer, Claim, Device, Exchange, Forgot, Mailed, Methods, Password, Register, Removed,
        Resend, Return, Setup, SignIn as Progress, Verify, path,
    },
};

use crate::{Origin, Reply, Secret, request::read, visit::explain};
pub use crate::{
    request::{Method, Request},
    visit::PendingVisit,
};

/// Tells the answers of different requests apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

/// What to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Asking which ways to sign in the server has. Offer [`SignIn::retry`] whenever
    /// [`SignIn::is_busy`] is false here, such as after a failure.
    Asking,
    /// Every way that [`SignIn::methods`] lists.
    Ways,
    /// Nobody owns this server yet. Whoever has the setup token from its installer can. A page
    /// asks for that by itself, and never comes here.
    Claim,
    Register,
    /// A code was mailed to this address.
    Verify {
        email: String,
    },
    /// A code from an authenticator, or a backup code.
    Factor,
    Forgot,
    /// If the address has an account, a link is on its way. The link opens a page of
    /// the server, and the new password works here afterwards.
    LinkSent {
        email: String,
    },
    /// Waiting for the system browser to come back.
    Browser,
    Done,
}

#[derive(Debug)]
pub enum Effect {
    Send(Ticket, Request),
    /// Save the visit in secure storage, then open the page in the system browser. A
    /// page of the web client saves it in `sessionStorage`, and goes there itself.
    Open {
        page: String,
        visit: PendingVisit,
    },
    /// Someone is signed in, and this is over. Save it in secure storage.
    Done(Box<Session>),
}

/// Someone is signed in.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub origin: Origin,
    pub user: Id,
    pub id: Id,
    /// Sent as `Authorization: Bearer` with every request. A page has none: its
    /// browser keeps the session in a cookie that no script can read.
    pub token: Option<Secret>,
    /// Older ways into the account that the server removed. Show this once.
    pub removed: Option<Removed>,
}

/// What the first owner of a server enters. It can't be printed.
pub struct NewOwner<'a> {
    pub token: &'a str,
    pub workspace: &'a str,
    pub name: &'a str,
    pub email: &'a str,
    pub password: &'a str,
}

/// What a request was for.
#[derive(Debug)]
enum Purpose {
    /// Whether someone owns the server.
    Setup,
    Claim,
    Methods,
    Progress,
    Mailed,
    Resend,
    Forgot {
        email: String,
    },
}

#[derive(Debug)]
pub struct SignIn {
    origin: Origin,
    device: Device,
    back: Return,
    methods: Option<Methods>,
    /// Nothing until the server has said it.
    has_owner: Option<bool>,
    step: Step,
    /// What the server gave to go with the next code. It is as good as half of it.
    pass: Option<Secret>,
    visit: Option<PendingVisit>,
    removed: Option<Removed>,
    last: u64,
    waiting: Option<(Ticket, Purpose)>,
    problem: Option<String>,
}

impl SignIn {
    /// `device` is what the person sees in the list of sessions. `back` is how the
    /// system browser returns, and [`Return::Web`] is for a page of the web client.
    /// First let [`check`](crate::check) see whether this client can use the server.
    pub fn new(origin: Origin, device: Device, back: Return) -> (Self, Effect) {
        let mut this = Self::at(origin, device, back);
        let effect = this.look();
        (this, effect)
    }

    fn at(origin: Origin, device: Device, back: Return) -> Self {
        Self {
            origin,
            device,
            back,
            methods: None,
            has_owner: None,
            step: Step::Asking,
            pass: None,
            visit: None,
            removed: None,
            last: 0,
            waiting: None,
            problem: None,
        }
    }

    /// After the app or page was ended while the browser was elsewhere. The way back
    /// goes to [`SignIn::returned`] as usual.
    pub fn resume(visit: PendingVisit, device: Device) -> (Self, Effect) {
        let mut this = Self::at(visit.origin.clone(), device, visit.back);
        // Who has been to a provider there knows that it has an owner.
        let effect = this.ask();
        this.step = Step::Browser;
        this.visit = Some(visit);
        (this, effect)
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    pub fn step(&self) -> &Step {
        &self.step
    }

    /// Nothing until the server has answered.
    pub fn methods(&self) -> Option<&Methods> {
        self.methods.as_ref()
    }

    /// Whether to show progress. Until it is over, nothing else is sent.
    pub fn is_busy(&self) -> bool {
        self.waiting.is_some()
    }

    /// What went wrong last, in words for the person.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    fn send(&mut self, purpose: Purpose, request: Request) -> Effect {
        self.last += 1;
        let ticket = Ticket(self.last);
        self.waiting = Some((ticket, purpose));
        self.problem = None;
        Effect::Send(ticket, request)
    }

    /// First whether the server has an owner, except in a page.
    fn look(&mut self) -> Effect {
        if self.back == Return::Web || self.has_owner.is_some() {
            return self.ask();
        }
        self.send(Purpose::Setup, Request::get(path::SETUP))
    }

    fn ask(&mut self) -> Effect {
        self.send(Purpose::Methods, Request::get(path::METHODS))
    }

    fn refuse(&mut self, problem: impl Into<String>) -> Option<Effect> {
        self.problem = Some(problem.into());
        None
    }

    /// Goes to a step that needs nothing from the server. Answers that are still on
    /// their way belong to what was left.
    fn go(&mut self, step: Step) {
        self.step = step;
        self.pass = None;
        self.visit = None;
        self.problem = None;
        // The list of methods is wanted wherever someone goes meanwhile.
        if !matches!(self.waiting, Some((_, Purpose::Methods))) {
            self.waiting = None;
        }
    }

    /// Asks for the methods again, if the first try failed.
    pub fn retry(&mut self) -> Option<Effect> {
        (self.methods.is_none() && !self.is_busy()).then(|| self.look())
    }

    /// Back to the ways to sign in. False if this is where they are, so that the app
    /// can go back further.
    pub fn back(&mut self) -> bool {
        if matches!(
            self.step,
            Step::Asking | Step::Ways | Step::Claim | Step::Done
        ) {
            return false;
        }
        self.go(if self.methods.is_some() {
            Step::Ways
        } else {
            Step::Asking
        });
        true
    }

    pub fn show_register(&mut self) {
        if self.step == Step::Ways && self.methods.as_ref().is_some_and(|m| m.register) {
            self.go(Step::Register);
        }
    }

    pub fn show_forgot(&mut self) {
        if self.step == Step::Ways && self.methods.as_ref().is_some_and(|m| m.local) {
            self.go(Step::Forgot);
        }
    }

    pub fn password(&mut self, email: &str, password: &str) -> Option<Effect> {
        if self.step != Step::Ways || self.is_busy() {
            return None;
        }
        if email.trim().is_empty() || password.is_empty() {
            return self.refuse("Enter your email address and password.");
        }
        let body = Password {
            email: email.trim().to_owned(),
            // Spaces can be part of it.
            password: password.to_owned(),
            device: self.device.clone(),
        };
        Some(self.send(Purpose::Progress, Request::post(path::SIGN_IN, &body)))
    }

    pub fn register(&mut self, name: &str, email: &str, password: &str) -> Option<Effect> {
        if self.step != Step::Register || self.is_busy() {
            return None;
        }
        if name.trim().is_empty() || email.trim().is_empty() {
            return self.refuse("Enter your name and email address.");
        }
        let least = self.methods.as_ref().map_or(0, |m| m.min_password_length);
        if password.chars().count() < least {
            return self.refuse(format!("The password needs at least {least} characters."));
        }
        let body = Register {
            email: email.trim().to_owned(),
            password: password.to_owned(),
            name: name.trim().to_owned(),
        };
        Some(self.send(Purpose::Mailed, Request::post(path::REGISTER, &body)))
    }

    /// Takes a server that nobody owns, and signs in to it.
    pub fn claim(&mut self, owner: &NewOwner<'_>) -> Option<Effect> {
        if self.step != Step::Claim || self.is_busy() {
            return None;
        }
        // It is pasted from a terminal.
        let token: String = owner.token.split_whitespace().collect();
        if token.is_empty() {
            return self.refuse("Enter the setup token.");
        }
        let filled = [owner.workspace, owner.name, owner.email];
        if filled.iter().any(|text| text.trim().is_empty()) {
            return self
                .refuse("Enter a name for the workspace, your name and your email address.");
        }
        let least = self.methods.as_ref().map_or(0, |m| m.min_password_length);
        if owner.password.chars().count() < least {
            return self.refuse(format!("The password needs at least {least} characters."));
        }
        let body = Claim {
            token,
            workspace: owner.workspace.trim().to_owned(),
            email: owner.email.trim().to_owned(),
            password: owner.password.to_owned(),
            name: owner.name.trim().to_owned(),
            device: self.device.clone(),
        };
        Some(self.send(Purpose::Claim, Request::post(path::CLAIM, &body)))
    }

    /// The mailed code, or the second factor.
    pub fn code(&mut self, code: &str) -> Option<Effect> {
        if self.is_busy() {
            return None;
        }
        // People type and paste codes in groups.
        let code: String = code.split_whitespace().collect();
        let pass = self.pass.clone()?;
        let request = match self.step {
            _ if code.is_empty() => return self.refuse("Enter the code."),
            Step::Verify { .. } => {
                let body = Verify {
                    proof: pass.expose().to_owned(),
                    code,
                    device: self.device.clone(),
                };
                Request::post(path::VERIFY, &body)
            }
            Step::Factor => {
                let body = Answer {
                    challenge: pass.expose().to_owned(),
                    code,
                    device: self.device.clone(),
                };
                Request::post(path::FACTOR, &body)
            }
            _ => return None,
        };
        Some(self.send(Purpose::Progress, request))
    }

    /// Mails the code again.
    pub fn resend(&mut self) -> Option<Effect> {
        if self.is_busy() || !matches!(self.step, Step::Verify { .. }) {
            return None;
        }
        let body = Resend {
            proof: self.pass.as_ref()?.expose().to_owned(),
        };
        Some(self.send(Purpose::Resend, Request::post(path::RESEND, &body)))
    }

    pub fn forgot(&mut self, email: &str) -> Option<Effect> {
        if self.step != Step::Forgot || self.is_busy() {
            return None;
        }
        let email = email.trim().to_owned();
        if email.is_empty() {
            return self.refuse("Enter your email address.");
        }
        let body = Forgot {
            email: email.clone(),
        };
        let request = Request::post(path::RESET, &body);
        Some(self.send(Purpose::Forgot { email }, request))
    }

    /// Signs in with a provider that [`SignIn::methods`] lists. Times are Unix
    /// milliseconds of this device. `random` has to come from the system's source for
    /// secrets, and be new each time.
    pub fn provider(&mut self, id: &str, now: i64, random: [u8; 64]) -> Option<Effect> {
        let offered = self.methods.as_ref()?.providers.iter().any(|p| p.id == id);
        if self.step != Step::Ways || self.is_busy() || !offered {
            return None;
        }
        let visit = PendingVisit::start(&self.origin, self.back, now, random);
        let Some(page) = visit.page(id) else {
            return self.refuse("This device couldn’t start a secure sign-in.");
        };
        self.go(Step::Browser);
        self.visit = Some(visit.clone());
        Some(Effect::Open { page, visit })
    }

    /// Whether this address is the way back from the visit that is waited for.
    pub fn is_way_back(&self, address: &str) -> bool {
        let visit = self.visit.as_ref();
        visit.is_some_and(|visit| visit.returned(address).is_some())
    }

    /// The system opened `address` in the app, or the page began at it. Anyone can make
    /// it do that, so an address that isn't the way back from this visit changes
    /// nothing.
    pub fn returned(&mut self, address: &str, now: i64) -> Option<Effect> {
        let visit = self.visit.as_ref()?;
        let result = visit.returned(address)?;
        let over = visit.is_over(now);
        let verifier = visit.verifier.clone();
        // It works once.
        self.go(if self.methods.is_some() {
            Step::Ways
        } else {
            Step::Asking
        });
        match result {
            Err(error) => self.refuse(explain(&error)),
            Ok(_) if over => self.refuse(explain("auth_expired")),
            Ok(code) => {
                let body = Exchange {
                    code: code.expose().to_owned(),
                    verifier: verifier.expose().to_owned(),
                    device: self.device.clone(),
                };
                Some(self.send(Purpose::Progress, Request::post(path::EXCHANGE, &body)))
            }
        }
    }

    /// Whether an answer to this request still counts. If not, the person gave it up.
    /// In a browser the answer can have signed someone in all the same, through its
    /// cookie, and then that session has to end.
    pub fn expects(&self, ticket: Ticket) -> bool {
        matches!(&self.waiting, Some((last, _)) if *last == ticket)
    }

    /// The answer to a request, or `None` if nothing answered. Only the last request
    /// counts, because the person may have gone elsewhere since an earlier one.
    pub fn reply(&mut self, ticket: Ticket, reply: Option<Reply>) -> Option<Effect> {
        if !self.expects(ticket) {
            return None;
        }
        let (_, purpose) = self.waiting.take()?;
        let is_claim = matches!(purpose, Purpose::Claim);
        let result = match purpose {
            // Without an answer, the next request says what is wrong.
            Purpose::Setup => {
                self.has_owner = read::<Setup>(reply).ok().map(|setup| setup.claimed);
                return Some(self.ask());
            }
            Purpose::Methods => read::<Methods>(reply).map(|methods| {
                self.methods = Some(methods);
                if self.step == Step::Asking {
                    self.step = if self.has_owner == Some(false) {
                        Step::Claim
                    } else {
                        Step::Ways
                    };
                }
                None
            }),
            Purpose::Mailed => read::<Mailed>(reply).map(|mailed| {
                self.verify(mailed);
                None
            }),
            // The old code and its proof keep working.
            Purpose::Resend => read::<()>(reply).map(|()| None),
            Purpose::Forgot { email } => read::<()>(reply).map(|()| {
                self.step = Step::LinkSent { email };
                None
            }),
            Purpose::Progress | Purpose::Claim => {
                read::<Progress>(reply).map(|progress| self.advance(progress))
            }
        };
        match result {
            Ok(effect) => effect,
            Err(failure) => {
                // The time for this code is over, so another one can't help.
                if failure.code == Code::SignInRequired && self.step == Step::Factor {
                    self.go(Step::Ways);
                    return self.refuse("That took too long. Sign in again.");
                }
                // Someone else was faster, so there is only signing in.
                if is_claim && failure.code == Code::Conflict {
                    self.has_owner = Some(true);
                    self.go(Step::Ways);
                }
                self.refuse(failure.message)
            }
        }
    }

    fn verify(&mut self, mailed: Mailed) {
        self.pass = Some(Secret::new(mailed.proof));
        self.step = Step::Verify {
            email: mailed.email,
        };
    }

    fn advance(&mut self, progress: Progress) -> Option<Effect> {
        match progress {
            Progress::Verify(mailed) => {
                self.verify(mailed);
                None
            }
            Progress::Factor {
                challenge, removed, ..
            } => {
                self.removed = removed;
                self.pass = Some(Secret::new(challenge));
                self.step = Step::Factor;
                None
            }
            Progress::Session { token: None, .. } if self.back != Return::Web => {
                self.refuse("The server took this app for a browser.")
            }
            Progress::Session {
                user,
                session,
                token,
                removed,
            } => {
                self.go(Step::Done);
                Some(Effect::Done(Box::new(Session {
                    origin: self.origin.clone(),
                    user,
                    id: session,
                    token: token.map(Secret::new),
                    // The server says it once, and it can be before the second factor.
                    removed: removed.or(self.removed.take()),
                })))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    /// Its halves differ, so that one can't pass for the other.
    const RANDOM: [u8; 64] = {
        let mut bytes = [7; 64];
        bytes[0] = 1;
        bytes
    };

    fn answer(status: u16, body: Value) -> Option<Reply> {
        Some(Reply {
            status,
            body: body.to_string(),
        })
    }

    fn refused(status: u16, code: &str, message: &str) -> Option<Reply> {
        answer(status, json!({"code": code, "message": message}))
    }

    fn sent(effect: Option<Effect>) -> (Ticket, &'static str, Value) {
        let Some(Effect::Send(ticket, request)) = effect else {
            panic!("nothing was sent: {effect:?}");
        };
        let body = request.body.map_or(Value::Null, |body| {
            assert_eq!(request.method, Method::Post);
            serde_json::from_str(body.expose()).unwrap()
        });
        (ticket, request.path, body)
    }

    fn device() -> Device {
        Device {
            name: "Mira’s phone".into(),
            platform: "android".into(),
        }
    }

    fn methods() -> Option<Reply> {
        answer(
            200,
            json!({"local": true, "register": true, "minPasswordLength": 12,
                "providers": [{"id": "google", "name": "Google"}]}),
        )
    }

    fn ready() -> SignIn {
        ready_for(Return::App)
    }

    fn ready_for(back: Return) -> SignIn {
        let origin = Origin::parse("chat.example.org").unwrap();
        let (mut flow, effect) = SignIn::new(origin, device(), back);
        let effect = if back == Return::Web {
            Some(effect)
        } else {
            set_up(&mut flow, effect, true)
        };
        let (ticket, path, _) = sent(effect);
        assert_eq!(path, "/v2/auth/methods");
        assert!(flow.reply(ticket, methods()).is_none());
        assert_eq!(*flow.step(), Step::Ways);
        flow
    }

    /// The server says whether it has an owner.
    fn set_up(flow: &mut SignIn, effect: Effect, claimed: bool) -> Option<Effect> {
        let (ticket, path, _) = sent(Some(effect));
        assert_eq!(path, "/v2/setup");
        let setup = json!({"claimed": claimed, "complete": claimed});
        flow.reply(ticket, answer(200, setup))
    }

    fn session() -> Value {
        json!({"type": "session", "user": "u1", "session": "s1", "token": "t0ken"})
    }

    fn done(effect: Option<Effect>) -> Session {
        match effect {
            Some(Effect::Done(session)) => *session,
            other => panic!("not signed in: {other:?}"),
        }
    }

    #[test]
    fn a_password_and_a_second_factor_sign_in() {
        let mut flow = ready();
        let (ticket, path, body) = sent(flow.password(" mira@example.org ", " pass word "));
        assert_eq!(path, "/v2/auth/sign-in");
        assert_eq!(body["email"], "mira@example.org");
        assert_eq!(body["password"], " pass word ");
        assert_eq!(body["device"]["platform"], "android");
        // A double tap sends nothing more.
        assert!(flow.is_busy() && flow.password("mira@example.org", "x").is_none());

        let factor = json!({"type": "factor", "challenge": "c1", "expiresAt": NOW,
            "removed": {"password": true, "providers": [], "sessions": 2}});
        assert!(flow.reply(ticket, answer(200, factor)).is_none());
        assert_eq!(*flow.step(), Step::Factor);
        let (ticket, path, body) = sent(flow.code("123 456"));
        assert_eq!((path, &body["code"]), ("/v2/auth/factor", &json!("123456")));
        assert_eq!(body["challenge"], "c1");

        // A wrong code can be tried again with the same challenge.
        let wrong = "That code is wrong or was already used.";
        assert!(flow.reply(ticket, refused(400, "invalid", wrong)).is_none());
        assert_eq!((flow.step(), flow.problem()), (&Step::Factor, Some(wrong)));
        let (ticket, _, body) = sent(flow.code("654321"));
        assert_eq!(body["challenge"], "c1");
        assert_eq!(flow.problem(), None);
        let session = done(flow.reply(ticket, answer(200, session())));
        assert_eq!(session.origin.as_str(), "https://chat.example.org");
        assert_eq!(
            (session.user.as_str(), session.token.unwrap().expose()),
            ("u1", "t0ken")
        );
        // Said before the second factor, and shown after it.
        assert_eq!(session.removed.unwrap().sessions, 2);
        assert_eq!(*flow.step(), Step::Done);
    }

    #[test]
    fn an_expired_second_factor_starts_over() {
        let mut flow = ready();
        let (ticket, ..) = sent(flow.password("a@example.org", "secret"));
        let factor = json!({"type": "factor", "challenge": "c1", "expiresAt": NOW});
        flow.reply(ticket, answer(200, factor));
        let (ticket, ..) = sent(flow.code("123456"));
        let ended = refused(401, "sign_in_required", "Sign in again to continue.");
        assert!(flow.reply(ticket, ended).is_none());
        assert_eq!(*flow.step(), Step::Ways);
        assert!(flow.problem().is_some());
        assert!(flow.code("123456").is_none());
    }

    #[test]
    fn an_answer_that_was_given_up_counts_for_nobody() {
        let mut flow = ready();
        let (first, ..) = sent(flow.password("a@example.org", "secret"));
        let factor = json!({"type": "factor", "challenge": "c1", "expiresAt": NOW});
        flow.reply(first, answer(200, factor));
        assert!(!flow.expects(first), "it is answered");
        let (late, ..) = sent(flow.code("123456"));
        assert!(flow.expects(late));
        assert!(flow.back());
        assert!(!flow.expects(late));
        let (other, ..) = sent(flow.password("b@example.org", "secret"));
        assert!(flow.expects(other) && !flow.expects(late));
        assert!(flow.reply(late, answer(200, session())).is_none());
        assert_eq!(*flow.step(), Step::Ways);
        done(flow.reply(other, answer(200, session())));
    }

    #[test]
    fn registering_proves_the_address_first() {
        let mut flow = ready();
        flow.show_register();
        assert!(flow.register("Mira", "mira@example.org", "short").is_none());
        assert!(flow.problem().unwrap().contains("12"));
        let (ticket, path, _) = sent(flow.register("Mira", "mira@example.org", "long enough pw"));
        assert_eq!(path, "/v2/auth/register");
        let mailed = json!({"proof": "p1", "email": "mira@example.org", "expiresAt": NOW});
        flow.reply(ticket, answer(200, mailed));
        let email = "mira@example.org".to_owned();
        assert_eq!(*flow.step(), Step::Verify { email });

        let (ticket, path, body) = sent(flow.resend());
        assert_eq!(
            (path, &body["proof"]),
            ("/v2/auth/verify/resend", &json!("p1"))
        );
        assert!(flow.reply(ticket, answer(200, Value::Null)).is_none());
        assert_eq!(flow.problem(), None);
        let (ticket, path, body) = sent(flow.code("ABCD EFGH"));
        assert_eq!((path, &body["proof"]), ("/v2/auth/verify", &json!("p1")));
        done(flow.reply(ticket, answer(200, session())));
    }

    #[test]
    fn asking_for_a_new_password_says_the_same_for_every_address() {
        let mut flow = ready();
        flow.show_forgot();
        let (ticket, path, _) = sent(flow.forgot("nobody@example.org"));
        assert_eq!(path, "/v2/auth/reset");
        flow.reply(ticket, answer(200, Value::Null));
        let email = "nobody@example.org".to_owned();
        assert_eq!(*flow.step(), Step::LinkSent { email });
        assert!(flow.back() && *flow.step() == Step::Ways);
        assert!(!flow.back());
    }

    fn way_back(visit: &PendingVisit, more: &str) -> String {
        let server = "server=https%3A%2F%2Fchat.example.org";
        format!("aulora://auth/callback?{more}&{server}&tx={}", visit.tx)
    }

    #[test]
    fn a_provider_signs_in_even_if_the_app_was_ended_meanwhile() {
        let mut flow = ready();
        assert!(flow.provider("unknown", NOW, RANDOM).is_none());
        let Some(Effect::Open { page, visit }) = flow.provider("google", NOW, RANDOM) else {
            panic!("no page");
        };
        assert!(page.starts_with("https://chat.example.org/v2/auth/start?provider=google"));
        drop(flow);

        // Through secure storage and back.
        let kept = serde_json::to_string(&visit).unwrap();
        let (mut flow, effect) = SignIn::resume(serde_json::from_str(&kept).unwrap(), device());
        let (methods_ticket, ..) = sent(Some(effect));
        assert_eq!(*flow.step(), Step::Browser);
        // Someone else's address changes nothing.
        assert!(
            flow.returned("aulora://auth/callback?code=x&tx=y", NOW)
                .is_none()
        );
        assert_eq!(*flow.step(), Step::Browser);

        let address = way_back(&visit, "code=abc");
        let (ticket, path, body) = sent(flow.returned(&address, NOW + 1));
        assert_eq!((path, &body["code"]), ("/v2/auth/exchange", &json!("abc")));
        assert_eq!(body["verifier"], visit.verifier.expose());
        // It was used, so opening the same address again does nothing.
        assert!(flow.returned(&address, NOW + 1).is_none());
        assert!(flow.reply(methods_ticket, methods()).is_none());
        done(flow.reply(ticket, answer(200, session())));
    }

    #[test]
    fn a_page_signs_in_without_a_token() {
        let session = || json!({"type": "session", "user": "u1", "session": "s1"});
        let mut flow = ready_for(Return::Web);
        let (ticket, ..) = sent(flow.password("a@example.org", "secret"));
        assert_eq!(done(flow.reply(ticket, answer(200, session()))).token, None);

        // The page is gone while its browser is at the provider.
        let mut flow = ready_for(Return::Web);
        let Some(Effect::Open { page, visit }) = flow.provider("google", NOW, RANDOM) else {
            panic!("no page");
        };
        assert!(page.contains("return=web&"));
        let kept = serde_json::to_string(&visit).unwrap();
        let (mut flow, _) = SignIn::resume(serde_json::from_str(&kept).unwrap(), device());
        let address = way_back(&visit, "code=abc")
            .replace("aulora://auth/callback?", "https://chat.example.org/#");
        let (ticket, path, body) = sent(flow.returned(&address, NOW + 1));
        assert_eq!((path, &body["code"]), ("/v2/auth/exchange", &json!("abc")));
        assert_eq!(done(flow.reply(ticket, answer(200, session()))).token, None);
    }

    #[test]
    fn a_cancelled_or_late_visit_explains_itself() {
        for (more, now, words) in [
            ("error=auth_cancelled", NOW, "cancelled"),
            ("error=<b>made up</b>", NOW, "didn’t work"),
            ("code=abc", NOW + 11 * 60_000, "too long"),
        ] {
            let mut flow = ready();
            let Some(Effect::Open { visit, .. }) = flow.provider("google", NOW, RANDOM) else {
                panic!("no page");
            };
            assert!(flow.returned(&way_back(&visit, more), now).is_none());
            assert_eq!(*flow.step(), Step::Ways);
            assert!(flow.problem().unwrap().contains(words), "{more}");
        }
    }

    #[test]
    fn answers_to_what_was_left_are_ignored() {
        let mut flow = ready();
        flow.show_forgot();
        let (old, ..) = sent(flow.forgot("a@example.org"));
        assert!(flow.back());
        assert!(!flow.is_busy());
        let (new, ..) = sent(flow.password("a@example.org", "secret"));
        assert!(flow.reply(old, answer(200, session())).is_none());
        assert!(flow.is_busy() && *flow.step() == Step::Ways);
        done(flow.reply(new, answer(200, session())));
    }

    #[test]
    fn a_silent_or_strange_server_can_be_tried_again() {
        let origin = Origin::parse("chat.example.org").unwrap();
        let (mut flow, effect) = SignIn::new(origin, device(), Return::App);
        let (ticket, ..) = sent(Some(effect));
        assert!(flow.retry().is_none());
        // It says nothing about its owner either, and that alone stops nobody.
        let (ticket, ..) = sent(flow.reply(ticket, None));
        assert!(flow.reply(ticket, None).is_none());
        assert!(flow.problem().unwrap().contains("reach"));
        let (ticket, path, _) = sent(flow.retry());
        assert_eq!(path, "/v2/setup");
        let (ticket, ..) = sent(flow.reply(ticket, None));
        let page = Some(Reply {
            status: 502,
            body: "<html>Bad gateway</html>".into(),
        });
        flow.reply(ticket, page);
        assert!(!flow.problem().unwrap().contains("html"));
        assert_eq!(*flow.step(), Step::Asking);
        // A browser's answer has no token, so it is no use here.
        let mut flow = ready();
        let (ticket, ..) = sent(flow.password("a@example.org", "secret"));
        let page = json!({"type": "session", "user": "u1", "session": "s1"});
        assert!(flow.reply(ticket, answer(200, page)).is_none());
        assert!(flow.problem().is_some() && *flow.step() == Step::Ways);
    }

    #[test]
    fn whoever_has_the_setup_token_becomes_the_first_owner() {
        let new = || {
            let origin = Origin::parse("chat.example.org").unwrap();
            let (mut flow, effect) = SignIn::new(origin, device(), Return::App);
            let (ticket, ..) = sent(set_up(&mut flow, effect, false));
            assert!(flow.reply(ticket, methods()).is_none());
            assert_eq!(*flow.step(), Step::Claim);
            flow
        };
        let mut owner = NewOwner {
            token: "abcd\n  efgh ",
            workspace: " Ridgeline ",
            name: "Mira",
            email: "mira@example.org ",
            password: "short",
        };
        let mut flow = new();
        assert!(flow.claim(&owner).is_none());
        assert!(flow.problem().unwrap().contains("12"));
        owner.password = " long enough pw";
        let (ticket, path, body) = sent(flow.claim(&owner));
        assert_eq!(path, "/v2/setup/claim");
        let expected = json!({"token": "abcdefgh", "workspace": "Ridgeline", "name": "Mira",
            "email": "mira@example.org", "password": " long enough pw",
            "device": {"name": "Mira’s phone", "platform": "android"}});
        assert_eq!(body, expected);
        assert!(flow.claim(&owner).is_none(), "a second tap sends nothing");
        // A wrong token can be corrected.
        let wrong = refused(400, "invalid", "That setup token is wrong.");
        assert!(flow.reply(ticket, wrong).is_none());
        assert_eq!(*flow.step(), Step::Claim);
        assert_eq!(flow.problem(), Some("That setup token is wrong."));
        let (ticket, ..) = sent(flow.claim(&owner));
        done(flow.reply(ticket, answer(200, session())));

        // Someone else was faster.
        let mut flow = new();
        let (ticket, ..) = sent(flow.claim(&owner));
        let late = refused(409, "conflict", "This server already has an owner.");
        assert!(flow.reply(ticket, late).is_none());
        assert_eq!(*flow.step(), Step::Ways);
        assert!(flow.problem().unwrap().contains("already has an owner"));
        // From here one goes back to the address.
        assert!(!new().back());
        // Nobody claims a server that has an owner.
        assert!(ready().claim(&owner).is_none());
    }

    #[test]
    fn nothing_secret_is_ever_printed() {
        let mut flow = ready();
        let effect = flow.password("a@example.org", "hunter2-hunter2");
        let mut printed = format!("{effect:?} {flow:?}");
        let (ticket, ..) = sent(effect);
        let factor = json!({"type": "factor", "challenge": "ch4llenge", "expiresAt": NOW});
        flow.reply(ticket, answer(200, factor));
        printed += &format!("{flow:?}");
        let (ticket, ..) = sent(flow.code("123456"));
        printed += &format!("{:?}", flow.reply(ticket, answer(200, session())));
        let mut flow = ready();
        let effect = flow.provider("google", NOW, RANDOM);
        printed += &format!("{flow:?}");
        let Some(Effect::Open { visit, .. }) = effect else {
            panic!("no page");
        };
        for secret in [
            "hunter2",
            "ch4llenge",
            "123456",
            "t0ken",
            visit.verifier.expose(),
        ] {
            assert!(!printed.contains(secret), "{secret}");
        }
    }
}
