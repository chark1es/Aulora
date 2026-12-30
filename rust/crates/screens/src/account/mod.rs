//! One's own account and this phone: who someone is, how they sign in, where they are signed
//! in, what went wrong, and the end of the account. `aulora-settings` has the rules, and
//! [`setting`](crate::setting) its state. This says what each screen shows and what a tap
//! means.
//!
//! It works for somebody who isn't in the workspace too, because they can delete their
//! account like everybody else.

mod devices;
mod notices;
mod security;

pub use self::notices::{Sound, Turn, Wish};
use aulora_account::{Account, Do, Now, Standing};
use aulora_api::{
    Command, Id,
    access::Permission,
    identity::{DeleteAccount, GetMe, Me, RevokeOthers, RevokeSession, Unlink},
    notifications::RevokeDevice,
    people::{GetProfile, RemoveAvatar},
};
use aulora_api_client::{Secret, is_authenticator};
use aulora_settings::{Field, Page, Picture, Seen as Answer, Settings};
use serde::{Deserialize, Serialize};

use self::notices::Told;
use crate::{
    Client, Numbers,
    asking::Ask,
    chat::Hint,
    log::Log,
    paper::Paper,
    people,
    rows::List,
    sections::Fits,
    services, signing_out, state,
    view::{Action, Button, Face, Kind, Row, Shape, Sign, Spot, Typed, View},
    with_switch,
};

const ODD_CODE: &str =
    "The server named no address of an authenticator app. Type the key into yours.";
pub(crate) const HIDING: &str = "Hide Aulora in the app switcher";

/// What can be open on top of the first screen of the account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    Profile,
    /// What someone is called in this workspace.
    Nickname,
    Security,
    Password,
    /// Confirming the address.
    Address,
    Factor,
    /// Turning the second factor off.
    FactorOff,
    Devices,
    /// What someone is told about, and how that sounds.
    Notices,
    /// What went wrong since the app started.
    Log,
    /// The server wants to know that it's really this person, for any change.
    Prove,
}

impl Pane {
    pub(crate) fn lasts(&self) -> bool {
        match self {
            Self::Profile
            | Self::Nickname
            | Self::Security
            | Self::Devices
            | Self::Notices
            | Self::Log => true,
            Self::Password | Self::Address | Self::Factor | Self::FactorOff | Self::Prove => false,
        }
    }

    /// The page of the settings that has to be open for it.
    pub(crate) fn page(&self, me: &Id) -> Option<Page> {
        match self {
            Self::Profile => Some(Page::Profile),
            Self::Nickname => Some(Page::Person(me.clone())),
            Self::Security | Self::Password | Self::Address | Self::Factor | Self::FactorOff => {
                Some(Page::Security)
            }
            Self::Devices => Some(Page::Devices),
            Self::Notices | Self::Log | Self::Prove => None,
        }
    }
}

/// What a tap means. Whatever can't be undone comes from an [`Ask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    ChoosePicture,
    RemovePicture,
    /// Signs in with this provider from now on, by its ID.
    Connect(String),
    Unlink(String),
    /// Nobody waits for the browser any more.
    StopWaiting,
    MailCode,
    Enroll,
    OpenAuthenticator,
    CopyKey,
    RenewCodes,
    CopyCodes,
    /// The backup codes are somewhere safe.
    HideCodes,
    EndSession(Id),
    EndOthers,
    /// This device gets no notices any more.
    RemoveDevice(Id),
    Delete,
    /// About notices on this phone, and on all of someone's devices.
    Turn(Turn),
    Wish(Wish),
    CopyLog,
    ClearLog,
    /// Whether the phone's app switcher shows nothing of the app, for every account.
    Hide(bool),
}

/// Whether the server has said what is on this page, so that nobody writes over something
/// that they haven't seen.
pub(crate) fn is_known(settings: &Settings, account: &Account, page: &Page) -> bool {
    let profile = |user: &Id| {
        let question = GetProfile { user: user.clone() };
        settings.answer(&question).value.is_some()
    };
    match page {
        Page::Profile => {
            let outside = account.lists.standing() != Standing::Member;
            let me = settings.answer(&GetMe {}).value;
            me.is_some_and(|me| outside || profile(&me.user))
        }
        Page::Person(user) => profile(user),
        _ => true,
    }
}

/// What goes with the account when it leaves this phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loss {
    /// Something is written or on its way, and the server doesn't have it.
    Messages,
    /// The same for something on a board.
    Boards,
    /// The same for the text of a note.
    Notes,
    /// Files, new versions or names that Drive doesn't have yet.
    Files,
    /// Something isn't saved, or nobody knows yet whether there is anything.
    Perhaps,
    Nothing,
}

impl Loss {
    /// Puts that before the other words of a question.
    pub fn before(self, words: &str) -> String {
        match self {
            Self::Messages => format!("Unsent messages will be lost. {words}"),
            Self::Boards => {
                format!("Changes to boards that aren’t saved yet will be lost. {words}")
            }
            Self::Notes => format!("Changes to notes that aren’t saved yet will be lost. {words}"),
            Self::Files => format!("Files that aren’t in Drive yet will be lost. {words}"),
            Self::Perhaps => {
                format!("Whatever you haven’t sent or saved yet will be lost. {words}")
            }
            Self::Nothing => words.to_owned(),
        }
    }
}

/// What the screens need to know.
struct Seen<'a> {
    account: &'a Account,
    settings: &'a Settings,
    /// The session or device that someone ends now.
    ending: Option<&'a Id>,
    log: &'a Log,
    told: Told<'a>,
    loss: Loss,
    authority: &'static str,
    several: bool,
    /// Nothing of the app shows in the app switcher.
    hides: bool,
    now: Now,
}

/// A screen with a text, and with fields that nobody but the server may know.
fn form(title: &str, text: impl Into<String>, fields: Vec<Kind>, buttons: Vec<Button>) -> View {
    let text = text.into();
    View {
        shape: Shape {
            title: title.into(),
            text: (!text.is_empty()).then_some(text),
            fields,
            buttons,
            goes_back: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

fn listed(title: &str, buttons: Vec<Button>, rows: Vec<Row>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            buttons,
            goes_back: true,
            is_list: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows,
    }
}

impl<'a> Seen<'a> {
    fn act(&self, act: Act) -> Action {
        Action::Own(self.account.number, act)
    }

    /// Asks before something that takes something away.
    fn ask(&self, title: String, text: &str, word: &str, act: Act) -> Action {
        let ask = Ask {
            title,
            text: text.into(),
            word: word.into(),
            is_danger: true,
            then: self.act(act),
        };
        Action::Ask(self.account.number, Box::new(ask))
    }

    fn open(&self, pane: Pane) -> Action {
        self.act(Act::Open(pane))
    }

    fn list<'n>(&self, numbers: &'n mut Numbers, screen: &str) -> List<'n>
    where
        'a: 'n,
    {
        List::new(self.account, numbers, format!("own {screen}"))
    }

    fn me(&self) -> Option<&'a Me> {
        self.settings.answer(&GetMe {}).value
    }

    /// What is wrong on a page, or why it doesn't show everything yet.
    fn status<T>(&self, page: &Page, needed: &Answer<'_, T>) -> Option<String> {
        if let Some(problem) = self.settings.problem(page) {
            return Some(problem.to_owned());
        }
        if !self.settings.is_online() {
            // What is shown can be from before.
            let status = self.account.status();
            return status.map(|status| state(status, self.authority).to_owned());
        }
        if let Some(problem) = needed.problem {
            return Some(problem.to_owned());
        }
        needed.value.is_none().then(|| "Loading…".to_owned())
    }

    fn may_rename(&self) -> bool {
        let rights = self.settings.rights(self.account, self.now);
        rights.is_ok_and(|rights| rights.may(Permission::ChangeOwnNickname).is_ok())
    }

    fn view(&self, numbers: &mut Numbers, pane: Option<&Pane>) -> View {
        match pane {
            None => self.home(numbers),
            Some(Pane::Profile) => self.profile(numbers),
            Some(Pane::Nickname) => self.nickname(numbers),
            Some(Pane::Security) => self.security(numbers),
            Some(Pane::Password) => self.password(),
            Some(Pane::Address) => self.address(),
            Some(Pane::Factor) => self.factor(),
            Some(Pane::FactorOff) => self.factor_off(),
            Some(Pane::Devices) => self.devices(numbers),
            Some(Pane::Notices) => self.notices(numbers, &self.told),
            Some(Pane::Log) => self.log(numbers),
            Some(Pane::Prove) => self.prove(),
        }
    }

    /// Everything about the account and this phone.
    fn home(&self, numbers: &mut Numbers) -> View {
        let number = self.account.number;
        let me = self.me();
        let mut list = self.list(numbers, "home");
        let (name, email) = me.map_or(("Profile", ""), |me| (&*me.name, &*me.email));
        let row = list.tap("profile", name, email, self.open(Pane::Profile), "Open");
        row.face = me.map(|me| Face::new(&me.user, &me.name));
        if self.may_rename() {
            let detail = "What you’re called in this workspace";
            list.tap(
                "nickname",
                "Nickname",
                detail,
                self.open(Pane::Nickname),
                "Open",
            );
        }
        let factor = match me {
            Some(me) if me.factor => "Your second factor is on",
            Some(_) => "Your second factor is off",
            None => "",
        };
        let title = Page::Security.title();
        list.tap("security", title, factor, self.open(Pane::Security), "Open");
        let detail = "Where you’re signed in, and what gets notices";
        list.tap(
            "devices",
            "Devices",
            detail,
            self.open(Pane::Devices),
            "Open",
        );
        list.tap(
            "connections",
            "Connected accounts",
            "GitHub, Google Calendar and Google Drive",
            services::open_connections(number),
            "Open",
        );
        list.heading("This phone");
        list.tap(
            "tuning",
            "Voice and video",
            "How you join calls",
            Action::OpenTuning(number),
            "Open",
        );
        if self.told.settings.is_some() {
            let detail = Self::notices_detail(&self.told);
            let open = self.open(Pane::Notices);
            list.tap("notices", "Notifications", detail, open, "Open");
        }
        let detail = "Follows this phone’s light or dark mode and its text size";
        list.row("look", "Appearance", detail);
        let detail = "Nobody sees there what you have open, except the small window of a call";
        let turn = self.act(Act::Hide(!self.hides));
        let row = list.tap("hiding", HIDING, detail, turn, "Change");
        row.check = Some(self.hides);
        row.sign = Sign::Switch;
        let detail = match self.log.len() {
            0 => "Nothing went wrong so far".to_owned(),
            1 => "1 entry".to_owned(),
            many => format!("{many} entries"),
        };
        list.tap("log", "Error log", detail, self.open(Pane::Log), "Open");
        let detail = "What others made that is in this app";
        let licences = Action::OpenLicences(number);
        list.tap("licences", "Licences", detail, licences, "Open");
        list.heading("Leaving");
        let question = self.ask(
            "Delete your account?".into(),
            &self.loss.before(&format!(
                "Your account in {}, its sessions and your personal settings are gone for good. \
                 Messages that you sent stay in their channels.",
                self.account.name()
            )),
            "Delete account",
            Act::Delete,
        );
        let detail = "For good, with everything that is only yours";
        list.tap("delete", "Delete account", detail, question, "Delete")
            .is_danger = true;

        let buttons = with_switch(
            self.several,
            signing_out(self.account, self.loss),
            "Sign out",
        );
        let mut view = listed("Account", buttons, list.rows);
        view.shape.spot = Some(Spot::Account(number));
        view.busy = self.is_deleting();
        view.status = if view.busy {
            Some("Deleting your account…".into())
        } else {
            self.status(&Page::Security, &self.settings.answer(&GetMe {}))
        };
        view
    }

    fn is_deleting(&self) -> bool {
        let settings = self.settings;
        settings.is_doing(&Page::Security, DeleteAccount::NAME) && settings.proof().is_none()
    }

    /// A screen with these fields of a page.
    fn written(&self, title: &str, page: Page, fields: Vec<Field>) -> View {
        View {
            shape: Shape {
                title: title.into(),
                goes_back: true,
                paper: Some((self.account.number, Paper::Setting(page, fields))),
                ..Shape::default()
            },
            status: None,
            busy: false,
            rows: vec![],
        }
    }

    fn profile(&self, numbers: &mut Numbers) -> View {
        let page = Page::Profile;
        let me = self.settings.answer(&GetMe {});
        if self.account.lists.standing() != Standing::Member {
            // Nobody there sees more of them than a name.
            let mut view = self.written(page.title(), page.clone(), vec![Field::Name]);
            view.status = self.status(&page, &me);
            return view;
        }
        let user = self.account.kept.user.clone();
        let profile = self.settings.answer(&GetProfile { user });
        let mut list = self.list(numbers, "profile");
        let status = people::Act::Open(people::Pane::Status);
        let status = Action::People(self.account.number, status);
        list.tap("status", "Status", "What others see", status, "Open");
        list.heading("Your picture");
        let formats = "PNG, JPEG, GIF, WebP or AVIF. Where it was taken is removed from it.";
        let choose = self.act(Act::ChoosePicture);
        list.tap("picture", "Choose a picture", formats, choose, "Choose");
        if profile.value.is_some_and(|own| own.person.avatar.is_some()) {
            let question = self.ask(
                "Remove your picture?".into(),
                "Others see a generated one instead.",
                "Remove",
                Act::RemovePicture,
            );
            list.tap("remove", "Remove your picture", "", question, "Remove")
                .is_danger = true;
        }
        let fields = vec![Field::Name, Field::About];
        let mut view = self.written(page.title(), page.clone(), fields);
        view.rows = list.rows;
        view.busy = self.settings.is_busy(&page);
        view.status = self.status(&page, &profile);
        view
    }

    fn nickname(&self, numbers: &mut Numbers) -> View {
        let user = self.account.kept.user.clone();
        let page = Page::Person(user.clone());
        let mut view = self.written("Nickname", page.clone(), vec![Field::Name]);
        let mut list = self.list(numbers, "nickname");
        let about = "Everybody in this workspace sees it instead of your name. Leave it empty to \
            use your name.";
        list.row("about", "", about);
        view.rows = list.rows;
        view.status = self.status(&page, &self.settings.answer(&GetProfile { user }));
        view
    }

    fn log(&self, numbers: &mut Numbers) -> View {
        let mut list = self.list(numbers, "log");
        let about = "What went wrong since the app started. It stays on this phone until you copy \
             it. No message, name, address or password is in it.";
        list.row("about", "", about);
        let entries = self.log.entries().map(|entry| Row {
            // Below zero, where no other row is.
            id: -entry.id,
            title: entry.what.to_owned(),
            detail: entry.detail(),
            at: Some(entry.at),
            ..Row::default()
        });
        list.rows.extend(entries);
        let mut buttons = vec![];
        if self.log.len() > 0 {
            buttons.push(Button::other(self.act(Act::CopyLog), "Copy"));
            buttons.push(Button::danger(self.act(Act::ClearLog), "Clear"));
        }
        let mut view = listed("Error log", buttons, list.rows);
        if self.log.len() == 0 {
            view.status = Some("Nothing went wrong so far.".into());
        }
        view
    }
}

impl Client {
    /// A screen of the account. Its first one without a pane.
    pub(crate) fn own_view(
        &mut self,
        account: u64,
        pane: Option<&Pane>,
        notice: Option<String>,
    ) -> Option<View> {
        let mut numbers = std::mem::take(&mut self.numbers);
        let own = self.accounts.account(account);
        let view = own.map(|account| {
            let Some(settings) = self.sections.setting.of(account.number) else {
                // The accounts are here, and nobody has heard of them yet.
                return listed("Account", vec![], vec![]);
            };
            let seen = Seen {
                account,
                settings,
                ending: self.sections.setting.ending(account.number),
                log: &self.log,
                told: Told {
                    settings: self.notice_settings(),
                    is_unkept: self.has_unkept_notices(),
                    is_lost: self.has_lost_notices(),
                    choices: self.notice_choices(account.number),
                    allowed: self.notices_allowed(),
                    quiet_until: self.quiet_until(),
                    waking: self.waking(account.number),
                },
                loss: self.loss(account, settings),
                authority: self.authority,
                several: self.accounts.all().len() > 1,
                hides: self.hides_itself(),
                now: self.now,
            };
            seen.view(&mut numbers, pane)
        });
        self.numbers = numbers;
        let mut view = view?;
        // What still holds goes before what was said once.
        view.status = view.status.or(notice);
        Some(view)
    }

    /// Looks everywhere for something that the server doesn't have: in the conversations that
    /// are open, among the files on their way into a message or to Drive, on every board, in every
    /// note, and in what the store has said. It names one kind only if there is no other.
    fn loss(&self, own: &Account, settings: &Settings) -> Loss {
        let account = own.number;
        let talks = self.rooms.talks(account);
        let writes = talks
            .is_some_and(|talks| !talks.unsent().is_empty() || talks.written().next().is_some());
        // Two parts use the outbox of messages for something else: comments on GitHub and
        // changes of events go through it, and what is for a board.
        let services = self.sections.services.of(account);
        let letters = services.map_or(&[][..], |desk| desk.services.letters());
        let posted = talks.map_or(&[][..], |talks| talks.posted());
        let comments = posted
            .iter()
            .filter(|one| letters.iter().any(|own| own.op == one.id));
        let comments = comments.count();
        let posts = posted.len() > comments;
        let comments = comments > 0;
        let on_boards = match self.sections.board.has_unsaved(account) {
            Some(false) if posts => Some(true),
            other => other,
        };
        let mut files = self.coming.fetched.keys().chain(self.coming.asking.keys());
        let has_words = self.sections.setting.has_unsent_words(account);
        // A long list comes in pages, and none is kept on the phone. A channel that is missing
        // can have something too.
        let has_none = has_words == Some(false) && own.lists.has_all_channels();
        let has_messages =
            writes || files.any(|(number, _)| *number == account) || has_words == Some(true);
        // What somebody wrote where they can't be any more waits for them to copy it, and is
        // nowhere else.
        let mut rescued = self.rescued.iter();
        // The store in the memory has nothing, but signing out takes the one that didn't open too.
        let has_others = self.rooms.unopened.contains(&account)
            || !settings.changed_pages().is_empty()
            || !self.sections.setting.is_read(account)
            || self.sections.people.has_words(account) != Some(false)
            || self.sections.services.has_words(account) != Some(false)
            || comments
            || rescued.any(|(number, _)| *number == account);
        let kinds = [
            (Some(has_messages), Loss::Messages),
            (on_boards, Loss::Boards),
            (self.sections.notes.has_unsaved(account), Loss::Notes),
            (self.sections.drive.has_unsaved(account), Loss::Files),
        ];
        let is_unsure = kinds.iter().any(|(has, _)| has.is_none());
        let found = kinds.into_iter().filter(|(has, _)| *has == Some(true));
        let found: Vec<Loss> = found.map(|(_, loss)| loss).collect();
        match found[..] {
            // Several kinds, or nobody knows yet.
            _ if has_others || is_unsure => Loss::Perhaps,
            // What is found counts, whatever is still missing.
            [Loss::Messages] => Loss::Messages,
            [only] if has_none => only,
            [] if has_none => Loss::Nothing,
            _ => Loss::Perhaps,
        }
    }

    /// Shows what the server has now, for someone who comes back to a workspace.
    pub(crate) fn refresh_own(&mut self, account: u64, now: Now) -> Vec<Do> {
        let own = self.accounts.account(account);
        let Some((own, top)) = own.zip(self.panes.open(&account).last()) else {
            return vec![];
        };
        let mut out = vec![];
        for page in top.settings_pages(&own.kept.user) {
            out.extend(self.with_settings(account, now, |settings, accounts, now| {
                settings.refresh(accounts, &page, now)
            }));
        }
        out
    }

    pub(crate) fn own_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        self.notice = None;
        let security = Page::Security;
        match act {
            Act::Open(pane) => {
                // Such a list begins at the top each time that someone opens it.
                self.spots.remove(&Spot::Devices(account));
                self.spots.remove(&Spot::Notices(account));
                self.panes.push(account, crate::Pane::Own(pane.clone()));
                vec![]
            }
            Act::ChoosePicture => {
                self.hints.push(Hint::Picture(account));
                vec![]
            }
            Act::RemovePicture => self.with_settings(account, now, |settings, accounts, now| {
                settings.change(accounts, &Page::Profile, RemoveAvatar {}, now)
            }),
            Act::Connect(provider) => {
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.connect(accounts, provider, now)
                })
            }
            Act::Unlink(provider) => {
                let provider = provider.clone();
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.change(accounts, &security, Unlink { provider }, now)
                })
            }
            Act::StopWaiting => self.with_settings(account, now, |settings, accounts, now| {
                settings.forget_visit(false);
                settings.tick(accounts, now)
            }),
            Act::MailCode => self.with_settings(account, now, Settings::mail_code),
            Act::Enroll => self.with_settings(account, now, Settings::enroll),
            Act::RenewCodes => self.with_settings(account, now, Settings::renew_codes),
            Act::OpenAuthenticator | Act::CopyKey => {
                let settings = self.sections.setting.of(account);
                let own = settings.and_then(Settings::enrolling);
                // The server says it, so it can lead anywhere.
                let is_odd = own.is_some_and(|own| !is_authenticator(own.address.expose()));
                if *act == Act::OpenAuthenticator && is_odd {
                    self.tell(ODD_CODE);
                    return vec![];
                }
                self.hints.extend(own.map(|own| match act {
                    Act::CopyKey => Hint::CopySecret(own.key.clone()),
                    _ => Hint::Authenticator(own.address.clone()),
                }));
                vec![]
            }
            Act::CopyCodes => {
                let settings = self.sections.setting.of(account);
                let shown = settings.and_then(|settings| settings.revealed(&security));
                self.hints.extend(shown.map(|shown| {
                    let codes: Vec<&str> = shown.texts.iter().map(Secret::expose).collect();
                    Hint::CopySecret(Secret::new(codes.join("\n")))
                }));
                vec![]
            }
            Act::HideCodes => self.with_settings(account, now, |settings, accounts, now| {
                settings.hide(&security);
                settings.tick(accounts, now)
            }),
            Act::EndSession(session) => {
                self.ends(account, session);
                let session = session.clone();
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.change(accounts, &Page::Devices, RevokeSession { session }, now)
                })
            }
            Act::EndOthers => self.with_settings(account, now, |settings, accounts, now| {
                settings.change(accounts, &Page::Devices, RevokeOthers {}, now)
            }),
            Act::RemoveDevice(device) => {
                self.ends(account, device);
                let device = device.clone();
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.change(accounts, &Page::Devices, RevokeDevice { device }, now)
                })
            }
            // `aulora-account` knows it when it sees it, and the account leaves with everything.
            Act::Delete => self.with_settings(account, now, |settings, accounts, now| {
                settings.change(accounts, &security, DeleteAccount {}, now)
            }),
            Act::Turn(turn) => self.turn_notices(*turn, now),
            Act::Wish(wish) => self.choose_notices(account, &(*wish).into(), now),
            Act::CopyLog => {
                self.hints.push(Hint::Copy(self.log.report(now.unix)));
                vec![]
            }
            Act::ClearLog => {
                self.log.clear();
                vec![]
            }
            Act::Hide(on) => {
                self.hide_itself(*on);
                vec![]
            }
        }
    }

    fn ends(&mut self, account: u64, what: &Id) {
        if let Some(desk) = self.sections.setting.desk_mut(account) {
            desk.ending = Some(what.clone());
        }
    }

    /// The main button of a form of the account.
    pub(crate) fn own_go_on(
        &mut self,
        account: u64,
        pane: &Pane,
        typed: &Typed,
        now: Now,
    ) -> Vec<Do> {
        self.notice = None;
        let secret = |kind| Secret::new(typed.get(kind));
        let Some(desk) = self.sections.setting.desk_mut(account) else {
            return vec![];
        };
        // Such a form is done as soon as this has worked.
        let goes: Option<Fits> = match pane {
            Pane::Password => Some(|pane| *pane == crate::Pane::Own(Pane::Password)),
            Pane::Address => Some(|pane| *pane == crate::Pane::Own(Pane::Address)),
            Pane::FactorOff => Some(|pane| *pane == crate::Pane::Own(Pane::FactorOff)),
            _ => None,
        };
        // The answer to a question on the way doesn't change what waits for it.
        if *pane != Pane::Prove {
            desk.closes = goes;
        }
        match pane {
            Pane::Prove => {
                let proof = desk.settings.proof().and_then(|proof| proof.how);
                let kind = match proof {
                    Some(aulora_settings::How::Password) => Kind::Password,
                    _ => Kind::Code,
                };
                let typed = secret(kind);
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.confirm(accounts, &typed, now)
                })
            }
            Pane::Password => {
                let me = desk.settings.answer(&GetMe {}).value;
                let has_one = me.is_some_and(|me| me.has_password);
                let current = has_one.then(|| secret(Kind::CurrentPassword));
                let new = secret(Kind::ChangedPassword);
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.set_password(accounts, current.as_ref(), &new, now)
                })
            }
            Pane::Address => {
                let code = secret(Kind::Code);
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.verify(accounts, &code, now)
                })
            }
            Pane::Factor => {
                let code = secret(Kind::Code);
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.enable_factor(accounts, &code, now)
                })
            }
            Pane::FactorOff => {
                let code = secret(Kind::Code);
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.remove_factor(accounts, &code, now)
                })
            }
            Pane::Profile
            | Pane::Nickname
            | Pane::Security
            | Pane::Devices
            | Pane::Notices
            | Pane::Log => vec![],
        }
    }

    /// Someone chose a picture for their profile after [`Hint::Picture`], and
    /// [`chores::portrait`](crate::chores::portrait) made it ready, or said why not.
    pub fn portrait(
        &mut self,
        account: u64,
        picture: Result<Picture, String>,
        now: Now,
    ) -> Vec<Do> {
        self.notice = None;
        let mut out = self.with_settings(account, now, |settings, accounts, now| {
            settings.set_picture(accounts, &Page::Profile, picture, now)
        });
        self.settled(&mut out, now);
        out
    }
}
