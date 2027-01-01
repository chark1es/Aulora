//! One's own account, from a tap to the server and back. The server says what the test wants.

use aulora_account::Timer;
use aulora_settings::{Field, Page, Picture};

use super::*;
use crate::{
    account::{Act, Pane as Own},
    alerts::{Alert, Allowed},
    paper::{Paper, Typing},
    setting,
};

const ME: &str = "/v2/query/identity.me";
const METHODS: &str = "/v2/auth/methods";
const PROFILE: &str = "/v2/query/people.profile";
const CONFIRM: &str = "/v2/auth/confirm";

fn me(factor: bool) -> Value {
    json!({
        "user": "mira", "email": "mira@example.org", "emailVerified": true, "name": "Mira",
        "hasPassword": true, "providers": [], "factor": factor, "backupCodesLeft": 8,
    })
}

fn profile(bio: &str) -> Value {
    json!({"person": person("mira", "Mira", None), "bio": bio, "lastOnlineAt": null})
}

pub(super) fn failure(code: Code) -> Failure {
    Failure {
        code,
        message: "Not like this.".into(),
        retry_after_ms: None,
    }
}

impl Phone {
    /// At the first screen of the account.
    fn at_home() -> Self {
        let mut this = Self::new();
        this.act(&Action::OpenAccount(this.account));
        this.know(false);
        this
    }

    fn know(&mut self, factor: bool) {
        self.answer(ME, me(factor));
        let methods = json!({
            "local": true, "register": true, "minPasswordLength": 8,
            "providers": [{"id": "google", "name": "Google"}],
        });
        self.answer(METHODS, methods);
    }

    fn open(&mut self, pane: Own) {
        self.act(&Action::Own(self.account, Act::Open(pane)));
    }

    /// Everything that waits for an answer from there gets this one. False if nothing did.
    pub(super) fn answer(&mut self, path: &str, body: Value) -> bool {
        self.reply(path, 200, &body)
    }

    pub(super) fn reply(&mut self, path: &str, status: u16, body: &Value) -> bool {
        let is_one = |one: &Do| matches!(one, Do::Send { ask, .. } if ask.path == path);
        let mut found = false;
        while let Some(at) = self.out.iter().position(is_one) {
            let Do::Send { ticket, .. } = self.out.remove(at) else {
                panic!("not a request")
            };
            let event = super::super::reply(ticket, status, body.clone());
            self.call(|client, now| client.handle(event, now));
            found = true;
        }
        found
    }

    /// The body of the request that waits there.
    pub(super) fn body(&self, path: &str) -> Value {
        let found = self.body_of(path);
        found.unwrap_or_else(|| panic!("nothing went to {path}"))
    }

    /// The same, or nothing if there is none.
    pub(super) fn body_of(&self, path: &str) -> Option<Value> {
        let requests = sent(&self.out);
        let found = requests.into_iter().find(|(_, to, _)| *to == path);
        found.map(|(_, _, body)| body)
    }

    /// Presses the button or the row with these words.
    pub(super) fn press(&mut self, words: &str) {
        self.enter(words, &[]);
    }

    /// The same, with this in the fields.
    pub(super) fn enter(&mut self, words: &str, fields: &[(Kind, &str)]) {
        let shown = view(&mut self.client);
        let buttons = shown.shape.buttons.iter();
        let mut buttons = buttons.filter(|button| button.label == words);
        let rows = shown.rows.iter().filter(|row| row.title == words);
        let mut taps = rows.filter_map(|row| Some(row.tap.as_ref()?.0.clone()));
        let action = buttons.next().map(|button| button.action.clone());
        let action = action.or_else(|| taps.next());
        let action = action.unwrap_or_else(|| panic!("no {words} on {shown:?}"));
        let typed = typed(fields);
        self.call(|client, now| acts(client, &action, &typed, now));
    }

    pub(super) fn title(&mut self) -> String {
        view(&mut self.client).shape.title
    }

    pub(super) fn row(&mut self, title: &str) -> Row {
        let rows = view(&mut self.client).rows;
        let found = rows.into_iter().find(|row| row.title == title);
        found.unwrap_or_else(|| panic!("no row {title}"))
    }

    /// The server refuses the last command of this kind.
    pub(super) fn refuse(&mut self, name: &str, code: Code) {
        let call = self.left(name).pop().unwrap();
        let op = id(call["op"].as_str().unwrap());
        let error = failure(code);
        self.hear(Server::Failed { op, error });
    }

    /// The same without a connection: nothing comes from the server any more.
    pub(super) fn again_without_network(self) -> Self {
        let (client, out) = one_account();
        let stores = self.stores.into_iter();
        let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
        let mut this = Self::before(client, &out, stores.collect());
        this.settle(out);
        this
    }

    /// The system ends the app, and it starts again with what is on the phone.
    pub(super) fn again(self) -> Self {
        let stores = self.stores.into_iter();
        // Only the store itself outlives the app.
        let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
        Self::start(stores.collect())
    }

    fn fields(&self) -> Paper {
        Paper::Setting(Page::Profile, vec![Field::Name, Field::About])
    }

    fn page(&self) -> crate::paper::Page {
        let (paper, now) = (self.fields(), self.now());
        self.client.page(self.account, &paper, now).unwrap()
    }

    fn type_in(&mut self, field: usize, text: &str) {
        let (paper, account) = (self.fields(), self.account);
        let end = text.encode_utf16().count();
        let typing = Typing {
            text: text.into(),
            chosen: end..end,
            is_composing: false,
        };
        self.call(|client, now| client.wrote_page((account, &paper, field), typing, now));
    }
}

/// Presses through to the server, which wants the password first.
fn deleting(phone: &mut Phone) {
    let before = phone.left("identity.delete_account").len();
    phone.press("Delete account");
    assert_eq!(phone.title(), "Delete your account?");
    assert_eq!(phone.left("identity.delete_account").len(), before);
    phone.press("Delete account");
    phone.refuse("identity.delete_account", Code::ConfirmRequired);
}

#[test]
fn an_account_is_deleted_with_the_password_and_nothing_of_it_stays() {
    let mut phone = Phone::at_home();
    let account = phone.account;
    deleting(&mut phone);
    assert_eq!(phone.title(), "Confirm that it’s you");
    assert_eq!(view(&mut phone.client).shape.fields, [Kind::Password]);
    phone.enter("Go on", &[(Kind::Password, "wrong-wrong")]);
    let refused = serde_json::to_value(failure(Code::Invalid)).unwrap();
    phone.reply(CONFIRM, 400, &refused);
    assert_eq!(status(&mut phone.client), "Not like this.");
    phone.enter("Go on", &[(Kind::Password, "hunter-hunter")]);
    assert_eq!(phone.body(CONFIRM), json!({"password": "hunter-hunter"}));
    phone.answer(CONFIRM, Value::Null);
    // It goes on by itself, and says so.
    assert_eq!(phone.title(), "Account");
    assert_eq!(status(&mut phone.client), "Deleting your account…");
    let calls = phone.left("identity.delete_account");
    assert_eq!(calls.len(), 2);
    phone.done(&calls[1], Value::Null);
    assert!(!phone.client.has(account));
    assert_eq!(phone.errands.last(), Some(&format!("clear {account}")));
    assert!(status(&mut phone.client).contains("is deleted"));
}

#[test]
fn what_1x_has_of_an_account_goes_only_after_a_deletion() {
    use super::arriving::Left;
    let at_home = |left: &Left| {
        let mut phone = Phone::at_home();
        phone.call(|client, now| client.found_past(left.open(), now));
        phone.client.hints();
        assert_eq!(phone.client.signed_in(), Some(vec!["mira".to_owned()]));
        phone
    };
    let forgets = |phone: &mut Phone| {
        let hints = phone.client.hints().into_iter();
        let mut forgets = hints.filter(|hint| matches!(hint, Hint::Forget1x { .. }));
        forgets.next()
    };
    // Both can come back.
    let left = Left::new("out");
    let mut phone = at_home(&left);
    phone.act(&Action::SignOut(phone.account));
    assert!(!phone.client.has(phone.account));
    assert_eq!((forgets(&mut phone), left.count()), (None, 4));
    let left = Left::new("ended");
    let mut phone = at_home(&left);
    let reason = Some(SessionOver::Ended);
    phone.hear(Server::SignInRequired { reason });
    assert_eq!((forgets(&mut phone), left.count()), (None, 4));

    let left = Left::new("deleted");
    let mut phone = at_home(&left);
    phone.press("Delete account");
    phone.press("Delete account");
    phone.hear(Server::SignInRequired { reason: None });
    let forget = Hint::Forget1x {
        user: id("mira"),
        address: SERVER.into(),
    };
    assert_eq!(forgets(&mut phone), Some(forget));
    // Theo's is still there.
    assert_eq!(left.count(), 1);
    assert_eq!(phone.client.signed_in(), Some(vec![]));
    // Both are said.
    phone.client.say_left_behind("Something is left.");
    let said = status(&mut phone.client);
    assert!(said.contains("being deleted") && said.ends_with("Something is left."));
}

#[test]
fn the_session_can_end_before_the_answer_to_a_deletion() {
    let mut phone = Phone::at_home();
    let account = phone.account;
    phone.press("Delete account");
    phone.press("Delete account");
    phone.hear(Server::SignInRequired { reason: None });
    assert_eq!(phone.errands.last(), Some(&format!("clear {account}")));
    assert!(status(&mut phone.client).contains("while your account there was being deleted"));

    // The connection breaks first, and the phone hears it only when it comes back.
    let mut phone = Phone::at_home();
    let account = phone.account;
    phone.press("Delete account");
    phone.press("Delete account");
    phone.out.clear();
    let closed = Event::Closed {
        socket: phone.socket,
        refused: None,
    };
    phone.call(|client, now| client.handle(closed, now));
    assert!(phone.client.has(account));
    let mut wakes = phone.out.iter().filter_map(|one| match one {
        Do::Wake { timer, after } => Some((*timer, *after)),
        _ => None,
    });
    let is_live = |(timer, _): &(Timer, u64)| matches!(timer, Timer::Live(_));
    let (timer, after) = wakes.rfind(is_live).unwrap();
    phone.ticks += after;
    phone.out.clear();
    phone.call(|client, now| client.handle(Event::Woke(timer), now));
    let socket = socket(&phone.out);
    phone.call(|client, now| {
        let reason = None;
        client.handle(Event::Unauthorized { socket, reason }, now)
    });
    assert_eq!(phone.errands.last(), Some(&format!("clear {account}")));

    // While the question for the password is open, nothing was deleted.
    let mut phone = Phone::at_home();
    let account = phone.account;
    deleting(&mut phone);
    phone.hear(Server::SignInRequired { reason: None });
    // So its store stays for the next sign-in.
    assert_eq!(phone.errands, [format!("open {account}")]);
    assert!(!status(&mut phone.client).contains("deleted"));
}

#[test]
fn a_refused_deletion_says_why_and_the_account_stays() {
    let mut phone = Phone::at_home();
    phone.press("Delete account");
    phone.press("Delete account");
    phone.refuse("identity.delete_account", Code::Denied);
    assert_eq!(status(&mut phone.client), "Not like this.");
    assert!(phone.client.has(phone.account));
    // Whoever goes back from the question for the password has changed nothing either.
    deleting(&mut phone);
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "Account");
    assert!(status(&mut phone.client).contains("Nothing was changed"));
    assert_eq!(phone.left("identity.delete_account").len(), 2);
}

#[test]
fn someone_who_never_joined_can_delete_their_account() {
    let (client, out) = one_account();
    let mut phone = Phone::before(client, &out, BTreeMap::new());
    phone.settle(out);
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(false, &[], false)));
    phone.press("Account");
    phone.know(false);
    let titles = titles(&mut phone.client);
    assert!(!titles.contains(&"Nickname".to_owned()));
    phone.press("Delete account");
    phone.press("Delete account");
    assert_eq!(phone.left("identity.delete_account").len(), 1);
}

#[test]
fn a_profile_is_written_saved_and_never_lost() {
    let mut phone = Phone::at_home();
    phone.open(Own::Profile);
    // Nobody writes over what they haven't seen.
    assert!(phone.page().fields[1].is_locked);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Hello"));
    let page = phone.page();
    let fills: Vec<_> = page.fields.into_iter().map(|field| field.fill).collect();
    let fills: Vec<_> = fills.into_iter().map(|fill| fill.unwrap().text).collect();
    assert_eq!(fills, ["Mira", "Hello"]);
    assert!(page.buttons.is_empty());

    phone.type_in(1, "Maps and rope");
    let page = phone.page();
    // The keyboard is left alone.
    assert_eq!(page.fields[1].fill, None);
    assert_eq!(page.buttons[0].label, "Save");
    phone.pass(1_000);

    // The phone ends the app, and nothing is lost.
    let mut phone = phone.again();
    phone.act(&Action::OpenAccount(phone.account));
    phone.open(Own::Profile);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Hello"));
    let page = phone.page();
    let about = page.fields[1].fill.as_ref().unwrap();
    assert_eq!(about.text, "Maps and rope");
    let save = page.buttons[0].action.clone();
    phone.act(&save);
    let call = phone.left("people.set_bio").pop().unwrap();
    assert_eq!(call["args"], json!({"bio": "Maps and rope"}));
    phone.done(&call, Value::Null);
    phone.answer(PROFILE, profile("Maps and rope"));
    assert!(phone.page().buttons.is_empty());
    phone.pass(1_000);

    // What is saved isn't brought back.
    let mut phone = phone.again();
    phone.act(&Action::OpenAccount(phone.account));
    phone.open(Own::Profile);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Something newer"));
    let about = phone.page().fields.remove(1).fill.unwrap();
    assert_eq!(about.text, "Something newer");
}

#[test]
fn a_change_from_elsewhere_needs_a_choice() {
    let mut phone = Phone::at_home();
    phone.open(Own::Profile);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Hello"));
    phone.type_in(1, "Mine");
    // Whoever comes back to a workspace sees what is there now.
    phone.act(&Action::Switch);
    phone.act(&Action::OpenWorkspace(phone.account));
    assert!(phone.answer(PROFILE, profile("Theirs")));
    let page = phone.page();
    assert_eq!(page.fields[1].theirs.as_deref(), Some("Theirs"));
    let labels: Vec<_> = page.buttons.iter().map(|one| one.label.as_str()).collect();
    assert_eq!(labels, ["Use mine", "Use theirs"]);
    assert!(page.buttons.iter().all(|button| !button.main));
    let save = setting::Act::Save(Page::Profile, vec![Field::Name, Field::About]);
    phone.act(&Action::Setting(phone.account, save));
    assert!(phone.left("people.set_bio").is_empty());
    phone.act(&page.buttons[0].action);
    assert_eq!(phone.page().buttons[0].label, "Save");
}

#[test]
fn a_refusal_goes_with_the_words_that_it_was_about() {
    let mut phone = Phone::at_home();
    phone.open(Own::Profile);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Hello"));
    phone.type_in(1, "Mine");
    let save = phone.page().buttons[0].action.clone();
    phone.act(&save);
    phone.refuse("people.set_bio", Code::Invalid);
    assert_eq!(status(&mut phone.client), "Not like this.");
    let page = phone.page();
    let discard = page
        .buttons
        .iter()
        .find(|one| one.label == "Discard changes");
    phone.act(&discard.unwrap().action);
    assert_eq!(status(&mut phone.client), "");
}

#[test]
fn a_new_password_closes_its_form_and_is_never_kept() {
    let mut phone = Phone::at_home();
    phone.open(Own::Security);
    phone.press("Password");
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.fields, [Kind::CurrentPassword, Kind::ChangedPassword]);
    assert!(shape.text.unwrap().contains("at least 8"));
    let fields = [
        (Kind::CurrentPassword, "hunter-hunter"),
        (Kind::ChangedPassword, "newer-newer"),
    ];
    phone.enter("Change password", &fields);
    let body = json!({"current": "hunter-hunter", "password": "newer-newer"});
    assert_eq!(phone.body("/v2/auth/password"), body);
    assert!(view(&mut phone.client).busy);
    phone.answer("/v2/auth/password", Value::Null);
    assert_eq!(phone.title(), "Sign-in and security");
    assert!(status(&mut phone.client).contains("Your password is changed"));
}

#[test]
fn a_second_factor_is_set_up_and_its_codes_are_shown_once() {
    let mut phone = Phone::at_home();
    phone.open(Own::Security);
    phone.press("Second factor");
    phone.press("Set it up");
    let made = json!({"secret": "JBSWY3DP", "uri": "otpauth://totp/x?secret=JBSWY3DP"});
    phone.answer("/v2/auth/factor/enroll", made);
    let shape = view(&mut phone.client).shape;
    assert!(shape.text.unwrap().contains("JBSW Y3DP"));
    phone.client.hints();
    phone.press("Copy the key");
    phone.press("Open my authenticator app");
    let hints = phone.client.hints();
    assert!(matches!(&hints[0], Hint::CopySecret(key) if key.expose() == "JBSWY3DP"));
    assert!(matches!(&hints[1], Hint::Authenticator(_)));
    assert!(!format!("{hints:?}").contains("JBSWY3DP"));

    phone.enter("Turn on", &[(Kind::Code, "123 456")]);
    let codes = json!({"codes": ["one-two", "three-four"]});
    phone.answer("/v2/auth/factor/enable", codes);
    phone.know(true);
    assert_eq!(phone.title(), "Backup codes");
    phone.press("Copy all");
    let hints = phone.client.hints();
    assert!(matches!(&hints[..], [Hint::CopySecret(all)] if all.expose() == "one-two\nthree-four"));
    phone.press("They’re somewhere safe");
    assert_eq!(phone.title(), "Second factor");
    phone.press("Turn it off");
    phone.enter("Turn off", &[(Kind::Code, "three-four")]);
    phone.answer("/v2/auth/factor/remove", Value::Null);
    assert_eq!(phone.title(), "Second factor");
}

#[test]
fn the_way_back_from_a_provider_is_known_after_the_app_ended() {
    let mut phone = Phone::at_home();
    phone.open(Own::Security);
    phone.press("Google");
    let mut pages = phone.out.iter().filter_map(|one| match one {
        Do::Browse(page) => Some(page.clone()),
        _ => None,
    });
    let page = pages.next_back().unwrap();
    let tx = page.split("tx=").nth(1).unwrap().to_owned();
    let back =
        format!("aulora://auth/callback?code=abc&server=https%3A%2F%2Fchat.example.org&tx={tx}");
    let mut phone = phone.again();
    phone.call(|client, now| client.returned(back, now));
    assert_eq!(phone.body("/v2/auth/connect")["code"], "abc");
    phone.answer("/v2/auth/connect", Value::Null);
    assert!(status(&mut phone.client).contains("The provider is connected"));

    // Someone closes the page of the provider. Nobody is taken away from the screen.
    let mut phone = Phone::at_home();
    phone.open(Own::Security);
    phone.press("Google");
    assert!(titles(&mut phone.client).contains(&"Go on in your browser".to_owned()));
    phone.call(Client::visit_closed);
    assert_eq!(phone.title(), "Sign-in and security");
    assert!(!titles(&mut phone.client).contains(&"Go on in your browser".to_owned()));
}

#[test]
fn another_device_is_signed_out_after_a_question() {
    let mut phone = Phone::at_home();
    phone.open(Own::Devices);
    let device = |id: &str, name: &str, current: bool| {
        json!({"id": id, "device": {"name": name, "platform": "web"}, "createdAt": 0,
            "seenAt": NOW.unix - 7_200_000, "current": current})
    };
    let list = json!([
        device("s2", "Firefox on Linux", false),
        device("s1", "Pixel 8", true)
    ]);
    phone.answer("/v2/query/identity.sessions", list);
    let woken = json!([{
        "id": "d1", "platform": "ios", "name": null, "createdAt": 0, "seenAt": NOW.unix,
        "current": false, "push": false,
    }]);
    phone.answer("/v2/query/notifications.devices", woken);
    assert_eq!(phone.row("Pixel 8").spoken(), "Pixel 8, This phone");
    // This one has its own button, on the screen before.
    assert_eq!(phone.row("Pixel 8").tap, None);
    let spoken = phone.row("Firefox on Linux").spoken();
    assert_eq!(spoken, "Firefox on Linux, Browser, last used 2 hours ago");
    let quiet = phone.row("iPhone or iPad").detail;
    assert_eq!(quiet, "Last seen just now. Nothing can wake it now.");

    phone.press("Firefox on Linux");
    assert_eq!(phone.title(), "Sign out Firefox on Linux?");
    phone.press("Sign out");
    let call = phone.left("identity.revoke_session").pop().unwrap();
    assert_eq!(call["args"], json!({"session": "s2"}));
    assert_eq!(phone.row("Firefox on Linux").detail, "Signing out…");
    phone.done(&call, Value::Null);
    phone.answer(
        "/v2/query/identity.sessions",
        json!([device("s1", "Pixel 8", true)]),
    );
    assert!(!titles(&mut phone.client).contains(&"Firefox on Linux".to_owned()));

    phone.press("iPhone or iPad");
    phone.press("Remove");
    let call = phone.left("notifications.revoke_device").pop().unwrap();
    assert_eq!(call["args"], json!({"device": "d1"}));
}

#[test]
fn a_picture_that_cant_be_cleaned_says_so() {
    let mut phone = Phone::at_home();
    phone.open(Own::Profile);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Hello"));
    phone.client.hints();
    phone.press("Choose a picture");
    assert_eq!(phone.client.hints(), [Hint::Picture(phone.account)]);
    let account = phone.account;
    let refused = Picture::new("me.dng", b"II*\0 straight from a camera".to_vec());
    let refused = refused.map_err(str::to_owned);
    phone.call(|client, now| client.portrait(account, refused, now));
    assert_eq!(status(&mut phone.client), Picture::UNCLEANABLE);
    assert!(phone.left("attachments.start").is_empty());
}

#[test]
fn what_went_wrong_can_be_read_copied_and_cleared() {
    let mut phone = Phone::at_home();
    phone.press("Delete account");
    phone.press("Delete account");
    phone.refuse("identity.delete_account", Code::Denied);
    assert_eq!(phone.row("Error log").detail, "1 entry");
    phone.press("Error log");
    let row = phone.row("Not allowed");
    assert_eq!(
        (row.detail.as_str(), row.at),
        ("identity.delete_account", Some(NOW.unix))
    );
    phone.client.hints();
    phone.press("Copy");
    let hints = phone.client.hints();
    let [Hint::Copy(report)] = &hints[..] else {
        panic!("{hints:?}")
    };
    assert!(report.contains("Pixel 8") || report.contains("android"));
    // Neither the server's words nor its name.
    assert!(!report.contains("Not like this") && !report.contains("example.org"));
    phone.press("Clear");
    assert_eq!(status(&mut phone.client), "Nothing went wrong so far.");
}

#[test]
fn notices_are_chosen_for_this_phone_and_for_all_devices() {
    let mut phone = Phone::new();
    phone.act(&Action::OpenAccount(phone.account));
    phone.know(false);
    // An app that has none doesn't talk of them.
    assert!(!titles(&mut phone.client).contains(&"Notifications".to_owned()));

    phone.client.use_notices(None, 0);
    phone.call(|client, now| client.allowed(Allowed::NotAsked, now));
    assert_eq!(phone.row("Notifications").detail, "Not allowed yet");
    phone.press("Notifications");
    let titles_now = titles(&mut phone.client);
    assert!(titles_now.contains(&"Allow notifications".to_owned()));
    // There is nothing to try before they are allowed.
    assert!(!titles_now.contains(&"Try it".to_owned()));
    assert_eq!(status(&mut phone.client), "Loading…");

    phone.call(|client, now| client.allowed(Allowed::Yes, now));
    phone.press("Messages");
    assert_eq!(phone.row("Messages").check, Some(false));
    let settings = phone.client.notice_settings().unwrap();
    assert!(!settings.sounds.message && settings.sounds.mention);
    phone.press("Volume");
    phone.press("30%");
    assert_eq!(phone.title(), "Notifications");
    assert_eq!(phone.row("Volume").detail, "30%");
    phone.press("Quiet hours");
    phone.press("Sunday");
    assert_eq!(phone.row("Sunday").check, Some(false));

    phone.client.alerts();
    phone.press("Try it");
    phone.press("A mention");
    let alerts = phone.client.alerts();
    assert!(alerts.iter().any(|one| matches!(one, Alert::Show(_))));

    // These are the server's, and count at once.
    let chosen = json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
        "noConnections": false, "channels": [], "next": null});
    phone.answer("/v2/query/notifications.preferences", chosen);
    let own = json!({"choice": "automatic",
        "presence": {"user": "mira", "status": "online", "text": null, "version": 1}});
    phone.answer("/v2/query/people.status", own);
    let words = "Leave out @everyone and @here";
    assert_eq!(phone.row(words).check, Some(false));
    phone.press(words);
    assert_eq!(phone.row(words).check, Some(true));
}

#[test]
fn sounds_of_1x_are_taken_once_and_said_to_be_safe_only_when_they_are() {
    let text = r#"{"format": "aulora-choices-handoff", "version": 1, "sounds":
        {"enabled": true, "volume": 0.3, "events": {"message": false}}}"#;
    let kept = |phone: &mut Phone| {
        let alerts = phone.client.alerts().into_iter();
        let mut texts = alerts.filter_map(|one| match one {
            Alert::Keep(text) => Some(text),
            _ => None,
        });
        texts.next_back()
    };
    let start = |kept: Option<&str>| {
        let mut phone = Phone::new();
        phone.client.use_notices(kept, 0);
        phone
    };
    let sounds = |phone: &Phone| phone.client.notice_settings().unwrap().sounds;

    let mut phone = start(None);
    // Something else is no choice of 1.x, and may be better at the next start.
    for other in [
        "{",
        "{}",
        r#"{"format": "aulora-choices-handoff", "version": 2}"#,
    ] {
        phone.call(|client, now| client.sounds_from_1x(other, now));
    }
    phone.call(|client, now| client.sounds_from_1x(text, now));
    let taken = sounds(&phone);
    assert!(!taken.message && taken.mention && taken.volume == 30);
    // The app could end before that is written.
    assert!(!phone.client.has_sounds_of_1x());
    let file = kept(&mut phone).unwrap();

    let mut phone = start(Some(&file));
    assert!(phone.client.has_sounds_of_1x());
    assert_eq!(sounds(&phone), taken);
    // What someone chooses here stays, also the usual sounds.
    let usual = aulora_client_notices::Settings::default();
    phone.call(|client, now| client.set_notices(usual, now));
    phone.call(|client, now| client.sounds_from_1x(text, now));
    assert!(sounds(&phone).message);

    // They chose something before the file of 1.x was there.
    let mut phone = start(None);
    let mut own = aulora_client_notices::Settings::default();
    own.sounds.ring = false;
    phone.call(|client, now| client.set_notices(own.clone(), now));
    phone.call(|client, now| client.sounds_from_1x(text, now));
    assert_eq!(sounds(&phone), own.sounds);
}

/// What the question behind this button or row says, and goes back from it.
pub(super) fn asks(phone: &mut Phone, words: &str) -> String {
    phone.press(words);
    let text = view(&mut phone.client).shape.text.unwrap();
    phone.press("Cancel");
    text
}

#[test]
fn whoever_leaves_reads_first_that_something_is_half_written() {
    const LOST: &str = "Unsent messages will be lost.";
    let leaves = ["Sign out", "Delete account"];
    let mut phone = Phone::at_home();
    for words in leaves {
        assert!(!asks(&mut phone, words).contains("lost"), "{words}");
    }
    // What was there before can't be read, and it goes with the account all the same.
    let unopened = Stored::Unopened(phone.account);
    phone.call(|client, now| client.stored(unopened, now));
    for words in leaves {
        let text = asks(&mut phone, words);
        assert!(
            text.starts_with("Whatever you haven’t sent or saved"),
            "{text}"
        );
    }

    // They look at it, and then it isn't open any more.
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.write("Half a thought");
    phone.act(&Action::OpenAccount(phone.account));
    assert!(asks(&mut phone, "Sign out").starts_with(LOST));
    phone.act(&Action::Back);
    phone.pass(5_000);
    phone.act(&Action::Back);
    phone.pass(5_000);
    phone.act(&Action::OpenAccount(phone.account));
    assert!(phone.client.shown.is_empty());
    for words in leaves {
        assert!(asks(&mut phone, words).starts_with(LOST), "{words}");
    }

    let mut phone = phone.again();
    phone.act(&Action::OpenAccount(phone.account));
    for words in leaves {
        assert!(asks(&mut phone, words).starts_with(LOST), "{words}");
    }

    // It is found without a connection too, in the channels that the phone has kept.
    phone.pass(5_000);
    let mut phone = phone.again_without_network();
    phone.act(&Action::OpenAccount(phone.account));
    for words in leaves {
        assert!(asks(&mut phone, words).starts_with(LOST), "{words}");
    }

    // If nothing is found then, there can be a channel that this phone doesn't know of.
    let mut phone = Phone::at_home();
    phone.pass(5_000);
    let mut phone = phone.again_without_network();
    phone.act(&Action::OpenAccount(phone.account));
    for words in leaves {
        let text = asks(&mut phone, words);
        assert!(text.starts_with("Whatever you haven’t sent"), "{text}");
    }
}

#[test]
fn half_a_list_of_channels_doesnt_prove_that_nothing_is_lost() {
    let lists = |more: bool| {
        let mut general = channel("general", "text", 0);
        general["permissions"] = json!(Permissions::ALL.bits().to_string());
        let mut all = workspace(&[], &[general]);
        all["access"]["more"] = more.into();
        snapshot("workspace", all)
    };
    let perhaps = "Whatever you haven’t sent";
    let mut phone = Phone::at_home();
    phone.hear(lists(true));
    assert!(asks(&mut phone, "Sign out").starts_with(perhaps));
    phone.hear(lists(false));
    assert!(!asks(&mut phone, "Sign out").contains("lost"));

    // What is found counts, whatever is still missing.
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.write("Half a thought");
    phone.pass(5_000);
    phone.act(&Action::Back);
    phone.pass(5_000);
    phone.act(&Action::OpenAccount(phone.account));
    phone.hear(lists(true));
    assert!(phone.client.shown.is_empty());
    assert!(asks(&mut phone, "Sign out").starts_with("Unsent messages will be lost."));
}

#[test]
fn whoever_leaves_reads_about_a_profile_that_isnt_saved() {
    let mut phone = Phone::at_home();
    phone.open(Own::Profile);
    phone.answer(ME, me(false));
    phone.answer(PROFILE, profile("Hello"));
    phone.type_in(1, "Maps and rope");
    phone.act(&Action::Back);
    let text = asks(&mut phone, "Sign out");
    assert!(
        text.starts_with("Whatever you haven’t sent or saved"),
        "{text}"
    );
}

#[test]
fn whoever_hides_the_app_in_the_switcher_does_it_for_this_phone() {
    use crate::account::HIDING;
    let kept = |phone: &mut Phone| {
        let hints = phone.client.hints().into_iter();
        let mut kept = hints.filter_map(|hint| match hint {
            Hint::KeepHiding(text) => Some(text),
            _ => None,
        });
        let text = kept.next();
        assert_eq!(kept.next(), None, "only the last one matters");
        text
    };
    let mut phone = Phone::at_home();
    assert!(!phone.client.hides_itself());
    let row = phone.row(HIDING);
    assert_eq!((row.check, row.sign), (Some(false), Sign::Switch));
    phone.press(HIDING);
    assert!(phone.client.hides_itself());
    assert_eq!(phone.row(HIDING).check, Some(true));
    let on = kept(&mut phone).unwrap();
    phone.press(HIDING);
    phone.press(HIDING);
    phone.press(HIDING);
    let off = kept(&mut phone).unwrap();
    assert!(!phone.client.hides_itself());

    // It stays with the phone, also once nobody is signed in any more.
    let starts = |text: Option<&str>| {
        let mut phone = Phone::at_home();
        phone.client.use_hiding(text);
        assert_eq!(kept(&mut phone), None);
        phone
    };
    let mut phone = starts(Some(&on));
    assert_eq!(phone.row(HIDING).check, Some(true));
    phone.act(&Action::SignOut(phone.account));
    assert!(phone.client.hides_itself());
    assert!(!starts(Some(&off)).client.hides_itself());
    assert!(!starts(None).client.hides_itself());
    // They chose something, and nobody can read what.
    assert!(starts(Some("")).client.hides_itself());
}

fn lapses(phone: &mut Phone, reason: SessionOver) {
    let reason = Some(reason);
    phone.hear(Server::SignInRequired { reason });
}

impl Phone {
    /// The session ends, and the same person signs in again. The account has another number then.
    pub(super) fn signs_in_again(&mut self) {
        lapses(self, SessionOver::RanOut);
        self.out.clear();
        self.press("Sign in again");
        let is_check = |one: &Do| matches!(one, Do::Check { .. });
        let check = self.out.iter().position(is_check).expect("a question");
        let gate = open_gate(&[self.out.remove(check)]);
        self.call(|client, now| client.handle(gate, now));
        assert!(self.answer("/v2/setup", json!({"claimed": true, "complete": true})));
        let methods = json!({"local": true, "register": false, "minPasswordLength": 12,
            "providers": []});
        assert!(self.answer(METHODS, methods));
        let fields = [
            (Kind::Email, "mira@example.org"),
            (Kind::Password, "secret"),
        ];
        self.enter("Sign in", &fields);
        let session = json!({"type": "session", "user": "mira", "session": "s2",
            "token": "t0ken"});
        assert!(self.answer("/v2/auth/sign-in", session));
        self.account = self.client.accounts.all()[0].number;
    }
}

fn labels(phone: &mut Phone) -> Vec<String> {
    let buttons = view(&mut phone.client).shape.buttons.into_iter();
    buttons.map(|button| button.label).collect()
}

/// A new password ends the session on this phone too. Nobody loses what they were writing.
#[test]
fn whoever_has_to_sign_in_again_keeps_their_draft_and_sees_nothing_else() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let account = phone.account;
    phone.write("half a thought");
    phone.pass(1_000);
    lapses(&mut phone, SessionOver::PasswordChanged);
    let shown = view(&mut phone.client);
    assert!(shown.rows.is_empty() && shown.shape.fields.is_empty());
    let text = shown.shape.text.unwrap();
    assert!(text.contains("password of this account"), "{text}");
    assert!(text.contains("still on this phone"), "{text}");
    let both = ["Sign in again", "Remove from this phone"];
    assert_eq!(labels(&mut phone), both);
    let draft = phone.stores[&account].0.draft("chat:general", "").unwrap();
    assert_eq!(draft.text, "half a thought");

    // Nothing leads past that, such as an old notice or a link.
    phone.act(&Action::OpenChannel(account, id("general")));
    assert_eq!(labels(&mut phone), both);
    phone.pass(60_000);
    assert_eq!(labels(&mut phone), both);

    // The server is known already.
    phone.out.clear();
    phone.press("Sign in again");
    let asks = |one: &Do| matches!(one, Do::Check { origin, .. } if origin.as_str() == SERVER);
    assert!(phone.out.iter().any(asks), "{:?}", phone.out);
    phone.act(&Action::Back);
    assert_eq!(labels(&mut phone), both);
}

#[test]
fn removing_an_account_without_a_session_asks_first_and_clears_everything() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let account = phone.account;
    lapses(&mut phone, SessionOver::RanOut);
    phone.out.clear();
    phone.press("Remove from this phone");
    assert!(phone.client.has(account));
    assert_eq!(labels(&mut phone), ["Remove", "Cancel"]);
    phone.press("Remove");
    assert!(!phone.client.has(account));
    assert_eq!(phone.errands.last(), Some(&format!("clear {account}")));
    let paths: Vec<_> = sent(&phone.out).into_iter().map(|one| one.1).collect();
    assert!(!paths.contains(&"/v2/auth/sign-out"), "{paths:?}");
}

/// The account was deleted, or lost its place, after the password had changed.
#[test]
fn an_account_without_a_session_can_still_lose_everything() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let account = phone.account;
    lapses(&mut phone, SessionOver::PasswordChanged);
    phone.is_left();
    phone.out.clear();
    phone.call(|client, now| client.shown(true, now));
    let (ticket, _) = only(&phone.out, ME);
    let body = json!({"code": "sign_in_required", "message": "Sign in.", "reason": "ended"});
    phone.call(|client, now| client.handle(reply(ticket, 401, body), now));
    assert!(!phone.client.has(account));
    assert_eq!(phone.errands.last(), Some(&format!("clear {account}")));
}
