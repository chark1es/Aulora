//! What takes more than one step, or makes something secret: the ways to sign in, invites,
//! webhooks, tokens and pictures.

use aulora_account::{Accounts, Bytes, Do, Now};
use aulora_api::{
    Command, Id,
    access::{
        ChannelKind, CreateChannel, CreateInvite, CreateRole, Expiry, InviteKind, Permissions,
    },
    administration::{self, ChangeOverrides},
    attachments::{
        Discard, Finish, PART, Place, SetAvatar, SetLogo, Start, Started, Variant, part,
    },
    bots::{self, CreateBot, CreateMcpToken, Language, McpScope, SetToken, Template},
    identity::{
        self, BackupCodes, ChangePassword, ChangeSettings, Enrollment, FactorCode, Mailed, Return,
        Switch, TestMail, Verify, path,
    },
    licensing::{self, SetKey, Verified},
    webhooks::{self, CreateWebhook, SetWebhookToken},
};
use aulora_api_client::{
    Secret,
    sign_in::{PendingVisit, Request},
};
use serde_json::json;

use crate::{
    Page, Say, Settings, Step,
    acts::{Act, Came, Sent},
};

const NO_CHANCE: &str = "This device can’t make a secret right now. Try again.";
const EMPTY: &str = "Fill this in first.";
const LARGE: &str = "It has to be a PNG, JPEG, GIF, WebP or AVIF picture of at most 4 MB.";
const UNREADABLE: &str = "The server gave an answer that this app can’t read. Update the app.";
const NO_BROWSER: &str = "No browser opened. Try again.";
const PASSWORD: &str = "Your password is changed. Every other device was signed out.";
const CONNECTED: &str = "The provider is connected. You can sign in with it now.";
const NO_FACTOR: &str = "Your second factor is off.";
const VERIFIED: &str = "Your address is confirmed.";
const TESTED: &str = "The mail relay took the test mail. Look whether it arrived.";
const LICENSED: &str = "The licensing server has answered.";

/// Something that is shown only once. Neither the server nor this device keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reveal {
    pub page: Page,
    pub what: Revealed,
    /// One line for each. They never go into a log or a draft.
    pub texts: Vec<Secret>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revealed {
    /// The link of an invite, or its code.
    Invite,
    /// The address to which another program posts.
    Webhook,
    BotToken,
    /// For an AI client.
    ClientToken,
    /// For the day when the authenticator app is gone.
    BackupCodes,
}

impl Revealed {
    pub fn message(self) -> &'static str {
        match self {
            Self::Invite => "Copy this invite now. It’s shown only once.",
            Self::Webhook => {
                "Copy this address now. It’s shown only once, and whoever has it can post here."
            }
            Self::BotToken => {
                "Copy this token now. It’s shown only once, and whoever has it is this bot."
            }
            Self::ClientToken => {
                "Copy this token now. It’s shown only once, and whoever has it can change bots."
            }
            Self::BackupCodes => {
                "Keep these backup codes somewhere safe. Each works once, and they aren’t shown \
                 again."
            }
        }
    }
}

/// Someone sets up a second factor. It protects nothing before
/// [`Settings::enable_factor`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrolling {
    /// For typing it into the authenticator app.
    pub key: Secret,
    /// `otpauth://`, for a QR code, or to open an app on this device.
    pub address: Secret,
}

/// What happens once a change has worked.
pub(crate) enum Then {
    Nothing,
    Say(&'static str),
    Enroll,
    Codes,
    Mailed,
    Verified,
    /// Something with an ID of its own was made.
    Made(fn(Id) -> Page),
    Show(Revealed, Secret),
    /// The secret of a webhook, which a command has just made if this doesn't know its ID.
    Webhook(Secret, Option<Id>),
    License,
    Picture(Picture, Stage),
}

/// Where a picture is on its way.
pub(crate) enum Stage {
    Started,
    /// Its bytes are at the server, under this ID.
    Sent(Id),
    Finished(Id),
}

/// A picture for a profile, or the logo of the workspace.
#[derive(Clone)]
pub struct Picture {
    pub name: String,
    pub mime: String,
    /// Such as `1280x720`.
    pub dimensions: Option<String>,
    pub bytes: Bytes,
}

/// What an invite is for.
#[derive(Clone, Debug, PartialEq)]
pub struct NewInvite {
    pub kind: InviteKind,
    /// One that people type, for [`InviteKind::Code`]. Otherwise it is made here.
    pub code: Option<String>,
    /// Nothing is once for a code and without a limit for a link. So is 0.
    pub max_uses: Option<i32>,
    pub expires: Expiry,
    /// Only the account with this address can use it. It gets a mail if the kind says so.
    pub email: Option<String>,
    pub note: Option<String>,
}

/// `bytes` in the alphabet that fits into an address, without padding.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for three in bytes.chunks(3) {
        let one = |at: usize| u32::from(three.get(at).copied().unwrap_or(0));
        let bits = (one(0) << 16) | (one(1) << 8) | one(2);
        for place in 0..=three.len() {
            let at = (bits >> (18 - 6 * place)) & 63;
            text.push(char::from(ALPHABET[at as usize]));
        }
    }
    text
}

/// What the server wants a token to look like: a prefix and 32 random bytes.
fn token(accounts: &Accounts, prefix: &str) -> Option<Secret> {
    let random = accounts.random()?;
    Some(Secret::new(format!("{prefix}{}", base64url(&random[..32]))))
}

fn filled(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl Settings {
    // Ways to sign in.

    /// `current` is missing for someone who never had a password.
    pub fn set_password(
        &mut self,
        accounts: &mut Accounts,
        current: Option<&Secret>,
        password: &Secret,
        now: Now,
    ) -> Step {
        let page = Page::Security;
        if password.expose().is_empty() || current.is_some_and(|one| one.expose().is_empty()) {
            return self.refuse(accounts, &page, EMPTY, now);
        }
        let change = ChangePassword {
            current: current.map(|current| current.expose().to_owned()),
            password: password.expose().to_owned(),
        };
        let request = Request::post(path::PASSWORD, &change);
        let act = Act::request(&page, request).then(Then::Say(PASSWORD));
        self.start(accounts, vec![act], now)
    }

    /// Someone wants a second factor. [`Settings::enrolling`] has what their app needs.
    pub fn enroll(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.ask_for(accounts, path::FACTOR_ENROLL, Then::Enroll, now)
    }

    pub fn enrolling(&self) -> Option<&Enrolling> {
        self.enrolling.as_ref()
    }

    /// Turns the second factor on, with the first code from the app.
    pub fn enable_factor(&mut self, accounts: &mut Accounts, code: &Secret, now: Now) -> Step {
        self.with_code(accounts, path::FACTOR_ENABLE, code, Then::Codes, now)
    }

    pub fn remove_factor(&mut self, accounts: &mut Accounts, code: &Secret, now: Now) -> Step {
        let then = Then::Say(NO_FACTOR);
        self.with_code(accounts, path::FACTOR_REMOVE, code, then, now)
    }

    /// New backup codes. The old ones stop working.
    pub fn renew_codes(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.ask_for(accounts, path::FACTOR_CODES, Then::Codes, now)
    }

    /// Mails a code to the account's own address. [`Settings::verify`] takes it.
    pub fn mail_code(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.ask_for(accounts, path::VERIFY_OWN, Then::Mailed, now)
    }

    /// Whether a code is on its way to the account's own address.
    pub fn is_verifying(&self) -> bool {
        self.mailed.is_some()
    }

    pub fn verify(&mut self, accounts: &mut Accounts, code: &Secret, now: Now) -> Step {
        let page = Page::Security;
        let code: String = code.expose().split_whitespace().collect();
        let Some(proof) = self.mailed.as_ref().filter(|_| !code.is_empty()) else {
            return self.refuse(accounts, &page, EMPTY, now);
        };
        let verify = Verify {
            proof: proof.expose().to_owned(),
            code,
            // The session is this one, so nobody makes another.
            device: identity::Device::default(),
        };
        let request = Request::post(path::VERIFY, &verify);
        let act = Act::request(&page, request).then(Then::Verified);
        self.start(accounts, vec![act], now)
    }

    fn ask_for(
        &mut self,
        accounts: &mut Accounts,
        path: &'static str,
        then: Then,
        now: Now,
    ) -> Step {
        let act = Act::request(&Page::Security, Request::post(path, &json!({}))).then(then);
        self.start(accounts, vec![act], now)
    }

    fn with_code(
        &mut self,
        accounts: &mut Accounts,
        path: &'static str,
        code: &Secret,
        then: Then,
        now: Now,
    ) -> Step {
        let page = Page::Security;
        let Some(code) = filled(code.expose()) else {
            return self.refuse(accounts, &page, EMPTY, now);
        };
        let act = Act::request(&page, Request::post(path, &FactorCode { code })).then(then);
        self.start(accounts, vec![act], now)
    }

    /// Opens a provider in the browser, to sign in with it from now on. A phone can end the
    /// app meanwhile, so keep [`Settings::visit`] in secure storage there.
    pub fn connect(&mut self, accounts: &mut Accounts, provider: &str, now: Now) -> Step {
        let page = Page::Security;
        let random = accounts.random();
        let origin = accounts
            .account(self.number)
            .map(|account| account.kept.origin.clone());
        let begun = origin.zip(random).and_then(|(origin, random)| {
            PendingVisit::to_connect(&origin, Return::App, provider, now.unix, random)
        });
        let Some((address, visit)) = begun else {
            return self.refuse(accounts, &page, NO_CHANCE, now);
        };
        self.problems.remove(&page);
        self.visit = Some(visit);
        let step = Step {
            dos: vec![Do::Browse(address)],
            ..Step::default()
        };
        self.finish(accounts, step, now)
    }

    /// Someone is at a provider in the browser.
    pub fn visit(&self) -> Option<&PendingVisit> {
        self.visit.as_ref()
    }

    /// The app has started again with this from [`Settings::visit`].
    pub fn resume(&mut self, visit: PendingVisit) {
        self.visit = Some(visit);
    }

    /// Nobody waits for the browser any more, or none opened.
    pub fn forget_visit(&mut self, no_browser: bool) {
        if self.visit.take().is_some() && no_browser {
            self.problems.insert(Page::Security, NO_BROWSER.to_owned());
        }
    }

    /// The system opened the app with an address. It counts only if it's the way back from
    /// the provider.
    pub(crate) fn returned(
        &mut self,
        accounts: &mut Accounts,
        address: &Secret,
        now: Now,
        step: &mut Step,
    ) {
        let Some(visit) = self.visit.clone() else {
            return;
        };
        match visit.connect(address.expose(), now.unix) {
            None => {}
            Some(Ok(request)) => {
                self.visit = None;
                let act = Act::request(&Page::Security, request).then(Then::Say(CONNECTED));
                // Whoever comes back to the app has no live connection yet. This needs none.
                self.send(accounts, act, now, step);
            }
            Some(Err(why)) => {
                self.visit = None;
                self.blame(&Page::Security, why.to_owned(), step);
            }
        }
    }

    // Pictures.

    /// Shows this picture on the profile, or as the logo with [`Page::Workspace`].
    pub fn set_picture(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        picture: Picture,
        now: Now,
    ) -> Step {
        if picture.bytes.0.is_empty() || picture.bytes.0.len() as u64 > PART {
            return self.refuse(accounts, page, LARGE, now);
        }
        if self.is_doing(page, Start::NAME) {
            return self.finish(accounts, Step::default(), now);
        }
        let place = if *page == Page::Workspace {
            Place::Workspace
        } else {
            Place::Profile
        };
        let start = Start {
            place,
            name: picture.name.clone(),
            mime: picture.mime.clone(),
            size: picture.bytes.0.len() as u64,
            dimensions: picture.dimensions.clone(),
            blurhash: None,
            thumbnail_size: None,
        };
        let act = Act::command(page, start).then(Then::Picture(picture, Stage::Started));
        self.start(accounts, vec![act], now)
    }

    // Invites, webhooks and tokens. This device makes the secret and the server keeps only
    // what recognizes it.

    pub fn invite(&mut self, accounts: &mut Accounts, new: NewInvite, now: Now) -> Step {
        let page = Page::Invites;
        // Each has another code, so nothing else would see that it's the same one.
        if self.is_doing(&page, CreateInvite::NAME) {
            return self.finish(accounts, Step::default(), now);
        }
        let own = new.code.as_deref().and_then(filled);
        let code = if new.kind == InviteKind::Code {
            let Some(code) = own else {
                return self.refuse(accounts, &page, EMPTY, now);
            };
            code
        } else {
            let Some(random) = accounts.random() else {
                return self.refuse(accounts, &page, NO_CHANCE, now);
            };
            random[..24]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        };
        let origin = accounts
            .account(self.number)
            .map(|account| account.kept.origin.clone());
        let shown = match origin {
            Some(origin) if new.kind != InviteKind::Code => format!("{origin}/invite/{code}"),
            _ => code.clone(),
        };
        let command = CreateInvite {
            kind: new.kind,
            code,
            max_uses: new.max_uses,
            expires: new.expires,
            email: new.email.as_deref().and_then(filled),
            note: new.note.as_deref().and_then(filled),
        };
        let then = Then::Show(Revealed::Invite, Secret::new(shown));
        self.start(accounts, vec![Act::command(&page, command).then(then)], now)
    }

    pub fn create_webhook(
        &mut self,
        accounts: &mut Accounts,
        channel: Id,
        name: &str,
        now: Now,
    ) -> Step {
        let page = Page::Webhooks;
        if self.is_doing(&page, CreateWebhook::NAME) {
            return self.finish(accounts, Step::default(), now);
        }
        let Some(token) = token(accounts, webhooks::TOKEN_PREFIX) else {
            return self.refuse(accounts, &page, NO_CHANCE, now);
        };
        let command = CreateWebhook {
            channel,
            name: name.to_owned(),
            token: token.expose().to_owned(),
        };
        let act = Act::command(&page, command).then(Then::Webhook(token, None));
        self.start(accounts, vec![act], now)
    }

    /// Gives a webhook another address. The old one stops working.
    pub fn renew_webhook(&mut self, accounts: &mut Accounts, webhook: Id, now: Now) -> Step {
        let page = Page::Webhooks;
        if self.is_doing(&page, SetWebhookToken::NAME) {
            return self.finish(accounts, Step::default(), now);
        }
        let Some(token) = token(accounts, webhooks::TOKEN_PREFIX) else {
            return self.refuse(accounts, &page, NO_CHANCE, now);
        };
        let command = SetWebhookToken {
            webhook: webhook.clone(),
            token: token.expose().to_owned(),
        };
        let act = Act::command(&page, command).then(Then::Webhook(token, Some(webhook)));
        self.start(accounts, vec![act], now)
    }

    /// Gives a bot its first or another API token. The old one stops working.
    pub fn renew_bot_token(&mut self, accounts: &mut Accounts, bot: Id, now: Now) -> Step {
        let page = Page::Bot(bot.clone());
        if self.is_doing(&page, SetToken::NAME) {
            return self.finish(accounts, Step::default(), now);
        }
        let Some(token) = token(accounts, bots::TOKEN_PREFIX) else {
            return self.refuse(accounts, &page, NO_CHANCE, now);
        };
        let command = SetToken {
            bot,
            token: token.expose().to_owned(),
        };
        let then = Then::Show(Revealed::BotToken, token);
        self.start(accounts, vec![Act::command(&page, command).then(then)], now)
    }

    /// `days` is one of [`bots::MCP_DAYS`], and no `bots` are all of them, also later ones.
    pub fn create_client_token(
        &mut self,
        accounts: &mut Accounts,
        name: &str,
        scope: McpScope,
        bots: Option<Vec<Id>>,
        days: u32,
        now: Now,
    ) -> Step {
        let page = Page::BotTokens;
        if self.is_doing(&page, CreateMcpToken::NAME) {
            return self.finish(accounts, Step::default(), now);
        }
        let Some(token) = token(accounts, bots::MCP_PREFIX) else {
            return self.refuse(accounts, &page, NO_CHANCE, now);
        };
        let command = CreateMcpToken {
            name: name.to_owned(),
            scope,
            bots,
            days,
            token: token.expose().to_owned(),
        };
        let then = Then::Show(Revealed::ClientToken, token);
        self.start(accounts, vec![Act::command(&page, command).then(then)], now)
    }

    /// What is shown only once, on this page.
    pub fn revealed(&self, page: &Page) -> Option<&Reveal> {
        self.revealed.iter().find(|one| one.page == *page)
    }

    /// Someone has copied it, or doesn't need it.
    pub fn hide(&mut self, page: &Page) {
        self.revealed.retain(|one| one.page != *page);
    }

    // Things that get a page of their own.

    pub fn create_role(&mut self, accounts: &mut Accounts, name: &str, now: Now) -> Step {
        let command = CreateRole {
            name: name.to_owned(),
            color: None,
            permissions: Permissions::NONE,
            hoisted: false,
            mentionable: false,
            position: None,
        };
        self.make(accounts, &Page::Roles, command, Page::Role, now)
    }

    /// `people` are let into a private channel, besides whoever makes it.
    pub fn create_channel(
        &mut self,
        accounts: &mut Accounts,
        name: &str,
        kind: ChannelKind,
        category: Option<Id>,
        private: Option<Vec<Id>>,
        now: Now,
    ) -> Step {
        let command = CreateChannel {
            kind,
            name: name.to_owned(),
            topic: None,
            category,
            private: private.is_some(),
            members: private.unwrap_or_default(),
            roles: vec![],
            overrides: vec![],
        };
        self.make(accounts, &Page::Channels, command, Page::Channel, now)
    }

    pub fn create_bot(
        &mut self,
        accounts: &mut Accounts,
        name: &str,
        language: Language,
        now: Now,
    ) -> Step {
        let command = CreateBot {
            name: name.to_owned(),
            description: None,
            language,
            template: Template::Hello,
        };
        self.make(accounts, &Page::Bots, command, Page::Bot, now)
    }

    /// Makes something, and says which page it has.
    fn make<C: Command<Output = Id>>(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        command: C,
        own: fn(Id) -> Page,
        now: Now,
    ) -> Step {
        let act = Act::command(page, command).then(Then::Made(own));
        self.start(accounts, vec![act], now)
    }

    // The server.

    /// Sets a variable that is secret. [`Page::Variables`] and [`Page::SignIn`] have some.
    /// The others are a [`Field::Variable`](crate::Field::Variable).
    pub fn set_secret(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        key: &str,
        value: &Secret,
        now: Now,
    ) -> Step {
        if value.expose().trim().is_empty() {
            return self.refuse(accounts, page, EMPTY, now);
        }
        let set = vec![(key.to_owned(), value.expose().trim().to_owned())];
        let act = variables(page, set, vec![]);
        self.start(accounts, vec![act], now)
    }

    /// Goes back to what the deployment says.
    pub fn clear_variable(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        key: &str,
        now: Now,
    ) -> Step {
        self.undo(page, &crate::Field::Variable(key.to_owned()));
        let act = variables(page, vec![], vec![key.to_owned()]);
        self.start(accounts, vec![act], now)
    }

    /// Switches passwords (`local`) or a provider on or off.
    pub fn switch_method(
        &mut self,
        accounts: &mut Accounts,
        method: &str,
        enabled: bool,
        now: Now,
    ) -> Step {
        let method = method.to_owned();
        let change = ChangeSettings {
            switches: vec![Switch { method, enabled }],
            ..ChangeSettings::default()
        };
        let act = Act::request(&Page::SignIn, Request::post(path::SETTINGS, &change));
        self.start(accounts, vec![act], now)
    }

    /// Sees whether a provider answers.
    pub fn probe(&mut self, accounts: &mut Accounts, provider: &str, now: Now) -> Step {
        let provider = provider.to_owned();
        let request = Request::post(path::PROBE, &identity::Probe { provider });
        let act = Act::request(&Page::SignIn, request);
        let act = act.then(Then::Say("The provider answers."));
        self.start(accounts, vec![act], now)
    }

    pub fn test_mail(&mut self, accounts: &mut Accounts, to: &str, now: Now) -> Step {
        let page = Page::Mail;
        let Some(to) = filled(to) else {
            return self.refuse(accounts, &page, EMPTY, now);
        };
        let request = Request::post(path::MAIL_TEST, &TestMail { to });
        let act = Act::request(&page, request).then(Then::Say(TESTED));
        self.start(accounts, vec![act], now)
    }

    pub fn set_license(&mut self, accounts: &mut Accounts, key: &Secret, now: Now) -> Step {
        let page = Page::License;
        let Some(key) = filled(key.expose()) else {
            return self.refuse(accounts, &page, EMPTY, now);
        };
        let act = Act::request(&page, Request::post(licensing::path::KEY, &SetKey { key }));
        self.start(accounts, vec![act], now)
    }

    /// Asks the licensing server now.
    pub fn check_license(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        let request = Request::post(licensing::path::VERIFY, &json!({}));
        let act = Act::request(&Page::License, request).then(Then::License);
        self.start(accounts, vec![act], now)
    }

    // What comes after.

    /// The rest of a change that worked. True if that was all.
    pub(crate) fn go_on(
        &mut self,
        accounts: &mut Accounts,
        page: Page,
        then: Then,
        came: &Came,
        now: Now,
        step: &mut Step,
    ) -> bool {
        match then {
            Then::Nothing => return true,
            Then::Say(text) => {
                let text = text.to_owned();
                step.says.push(Say::Tell { page, text });
                return true;
            }
            Then::Verified => {
                self.mailed = None;
                let text = VERIFIED.to_owned();
                step.says.push(Say::Tell { page, text });
                return true;
            }
            Then::License => {
                let found = came.read::<Verified>();
                match found.and_then(|found| found.error) {
                    Some(why) => self.blame(&page, why, step),
                    None => {
                        let text = LICENSED.to_owned();
                        step.says.push(Say::Tell { page, text });
                    }
                }
            }
            Then::Made(own) => match came.read::<Id>() {
                Some(id) => step.says.push(Say::Made { page: own(id) }),
                None => self.blame(&page, UNREADABLE.to_owned(), step),
            },
            Then::Enroll => match came.read::<Enrollment>() {
                Some(found) => {
                    self.enrolling = Some(Enrolling {
                        key: Secret::new(found.secret),
                        address: Secret::new(found.uri),
                    });
                    step.says.push(Say::Reveal(page));
                }
                None => self.blame(&page, UNREADABLE.to_owned(), step),
            },
            Then::Codes => match came.read::<BackupCodes>() {
                Some(found) => {
                    self.enrolling = None;
                    let texts = found.codes.into_iter().map(Secret::new).collect();
                    self.reveal(page, Revealed::BackupCodes, texts, step);
                }
                None => self.blame(&page, UNREADABLE.to_owned(), step),
            },
            Then::Mailed => match came.read::<Mailed>() {
                Some(mailed) => {
                    self.mailed = Some(Secret::new(mailed.proof));
                    let text = format!("A code is on its way to {}.", mailed.email);
                    step.says.push(Say::Tell { page, text });
                }
                None => self.blame(&page, UNREADABLE.to_owned(), step),
            },
            Then::Show(what, text) => self.reveal(page, what, vec![text], step),
            Then::Webhook(token, webhook) => {
                let webhook = webhook.or_else(|| came.read());
                let origin = accounts.account(self.number).map(|one| &one.kept.origin);
                let address = origin.zip(webhook).map(|(origin, webhook)| {
                    webhooks::address(origin.as_str(), &webhook, token.expose())
                });
                match address {
                    Some(address) => {
                        let texts = vec![Secret::new(address)];
                        self.reveal(page, Revealed::Webhook, texts, step);
                    }
                    None => self.blame(&page, UNREADABLE.to_owned(), step),
                }
            }
            Then::Picture(picture, stage) => {
                return self.picture(accounts, page, (picture, stage), came, now, step);
            }
        }
        false
    }

    fn reveal(&mut self, page: Page, what: Revealed, texts: Vec<Secret>, step: &mut Step) {
        self.hide(&page);
        step.says.push(Say::Reveal(page.clone()));
        self.revealed.push(Reveal { page, what, texts });
    }

    fn picture(
        &mut self,
        accounts: &mut Accounts,
        page: Page,
        (picture, stage): (Picture, Stage),
        came: &Came,
        now: Now,
        step: &mut Step,
    ) -> bool {
        let next = match stage {
            Stage::Started => {
                let Some(started) = came.read::<Started>() else {
                    self.blame(&page, UNREADABLE.to_owned(), step);
                    return false;
                };
                let (id, bytes) = (started.id, picture.bytes.clone());
                let place = part(&id, Variant::Original, 0);
                let act = Act::other(&page, Start::NAME, move |accounts, number, _| {
                    let (ticket, dos) = accounts.put(number, place.clone(), bytes.clone())?;
                    Some((Sent::Ticket(ticket), dos))
                });
                act.then(Then::Picture(picture, Stage::Sent(id)))
            }
            Stage::Sent(id) => {
                let act = Act::command(&page, Finish { id: id.clone() });
                act.then(Then::Picture(picture, Stage::Finished(id)))
            }
            Stage::Finished(id) if page == Page::Workspace => {
                let attachment = Some(id);
                Act::command(&page, SetLogo { attachment })
            }
            Stage::Finished(attachment) => Act::command(&page, SetAvatar { attachment }),
        };
        self.send(accounts, next, now, step);
        false
    }

    /// A picture didn't get to its end. What is at the server already goes again.
    pub(crate) fn give_up(&mut self, accounts: &mut Accounts, then: &Then, now: Now) -> Vec<Do> {
        let (Then::Picture(_, Stage::Sent(id)) | Then::Picture(_, Stage::Finished(id))) = then
        else {
            return vec![];
        };
        let discard = Discard { id: id.clone() };
        let sent = accounts.change(self.number, &discard, now);
        sent.map_or(vec![], |(_, dos)| dos)
    }
}

fn variables(page: &Page, set: Vec<(String, String)>, clear: Vec<String>) -> Act {
    let request = if *page == Page::SignIn {
        let change = ChangeSettings {
            set,
            clear,
            switches: vec![],
        };
        Request::post(path::SETTINGS, &change)
    } else {
        let change = ChangeOverrides { set, clear };
        Request::post(administration::path::SETTINGS, &change)
    };
    Act::request(page, request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_what_the_server_wants() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        for seed in [0, 7, 255] {
            let token = format!("{}{}", bots::TOKEN_PREFIX, base64url(&[seed; 32]));
            assert!(bots::is_secret(&token, bots::TOKEN_PREFIX));
        }
    }
}
