//! One's own account: profile, password, second factor and providers.

use aulora_api::identity::path;

use super::*;
use crate::picture::tests::{photo, plain};

fn profile(bio: &str) -> Value {
    json!({
        "person": fixtures::person("mira", "Mira", None), "bio": bio, "lastOnlineAt": null,
    })
}

fn status(text: Option<&str>) -> Value {
    let text = text.map(|text| json!({"text": text, "until": null}));
    json!({
        "choice": "automatic",
        "presence": {"user": "mira", "status": "online", "text": text, "version": 1},
    })
}

fn at_profile() -> App {
    let mut app = App::member(false, &[]);
    app.server.insert("people.profile", profile("Hello"));
    app.server.insert("people.status", status(Some("Out")));
    app.open(&Page::Profile);
    app
}

fn renew_codes(app: &mut App) {
    app.call(|settings, accounts, now| settings.renew_codes(accounts, now));
}

#[test]
fn each_text_of_a_profile_is_saved_by_itself() {
    let mut app = at_profile();
    assert_eq!(app.field(&Page::Profile, &Field::Status).text, "Out");
    app.write(&Page::Profile, Field::Name, "Mira K");
    app.write(&Page::Profile, Field::Status, " ");
    app.save(&Page::Profile);
    assert_eq!(app.last("people.set_name").1["name"], "Mira K");
    assert_eq!(app.last("people.set_status_text").1["text"], Value::Null);
    assert_eq!(app.count("people.set_bio"), 0);

    // One works and the other doesn't.
    app.server.insert("people.status", status(None));
    app.done("people.set_status_text", Value::Null);
    app.fail("people.set_name", Code::Invalid);
    assert_eq!(app.settings.changed(&Page::Profile), [Field::Name]);
    assert_eq!(app.field(&Page::Profile, &Field::Status).text, "");
    assert!(app.settings.problem(&Page::Profile).is_some());
}

#[test]
fn a_text_about_oneself_is_never_replaced_before_it_was_there_to_read() {
    for there in ["Hello", ""] {
        let mut app = App::member(false, &[]);
        app.open(&Page::Profile);
        app.write(&Page::Profile, Field::About, "Mine");
        app.save(&Page::Profile);
        assert_eq!(app.count("people.set_bio"), 0);
        assert!(app.settings.problem(&Page::Profile).is_some());
        app.reply("people.profile", 200, &profile(there));
        let about = app.field(&Page::Profile, &Field::About);
        assert_eq!(about.text, "Mine");
        // With something there, they choose. Otherwise nobody has to.
        assert_eq!(
            about.meanwhile.as_deref(),
            Some(there).filter(|text| !text.is_empty())
        );
        app.save(&Page::Profile);
        assert_eq!(app.count("people.set_bio"), usize::from(there.is_empty()));
    }
}

#[test]
fn a_proof_is_asked_for_once_and_the_change_goes_on_by_itself() {
    let mut app = App::member(false, &[]);
    renew_codes(&mut app);
    app.refuse(path::FACTOR_CODES, Code::ConfirmRequired);
    assert_eq!(app.says, [Say::Prove]);
    let proof = app.settings.proof().unwrap();
    assert_eq!(
        (proof.how, proof.page),
        (Some(How::Password), Page::Security)
    );
    assert!(app.settings.is_busy(&Page::Security));

    app.confirm("");
    assert!(app.settings.proof().unwrap().problem.is_some());
    app.confirm("wrong-wrong");
    assert_eq!(
        app.body(path::CONFIRM),
        json!({"password": "wrong-wrong"}).to_string()
    );
    app.refuse(path::CONFIRM, Code::Invalid);
    let proof = app.settings.proof().unwrap();
    assert_eq!(proof.problem.as_deref(), Some("Not like this."));
    assert!(!proof.is_busy);

    app.confirm("owner-owner");
    app.reply(path::CONFIRM, 200, &Value::Null);
    assert!(app.settings.proof().is_none());
    app.reply(path::FACTOR_CODES, 200, &json!({"codes": ["one", "two"]}));
    let shown = app.settings.revealed(&Page::Security).unwrap();
    assert_eq!(shown.texts.len(), 2);
    assert_eq!(app.says, [Say::Prove, Say::Reveal(Page::Security)]);
}

#[test]
fn whoever_has_a_second_factor_confirms_with_a_code() {
    let mut app = App::member(false, &[]);
    app.server.insert("identity.me", me(true, true));
    renew_codes(&mut app);
    app.refuse(path::FACTOR_CODES, Code::ConfirmRequired);
    assert_eq!(app.settings.proof().unwrap().how, Some(How::Code));
    app.confirm(" 123456 ");
    assert_eq!(
        app.body(path::CONFIRM),
        json!({"code": "123456"}).to_string()
    );

    // Someone gives up, and nothing that waited happens. Nor does a late answer matter.
    app.call(Settings::dismiss_proof);
    app.reply(path::CONFIRM, 200, &Value::Null);
    assert_eq!(app.count(path::FACTOR_CODES), 1);
    let problem = app.settings.problem(&Page::Security).unwrap();
    assert!(problem.contains("Nothing was changed"));

    let mut app = App::member(false, &[]);
    app.server.insert("identity.me", me(false, false));
    renew_codes(&mut app);
    app.refuse(path::FACTOR_CODES, Code::ConfirmRequired);
    assert_eq!(app.settings.proof().unwrap().how, Some(How::SignInAgain));
}

#[test]
fn a_password_is_nowhere_but_in_its_request() {
    let mut app = App::member(false, &[]);
    app.server.insert(
        "/v2/auth/methods",
        json!({
            "local": true, "register": true, "minPasswordLength": 8, "providers": [],
        }),
    );
    app.open(&Page::Security);
    assert!(app.settings.methods().value.is_some());
    let (old, new) = (Secret::new("owner-owner"), Secret::new("newer-newer"));
    let now = app.now();
    let accounts = &mut app.accounts;
    let step = app.settings.set_password(accounts, Some(&old), &new, now);
    assert_eq!(step.dos.len(), 1);
    let printed = format!("{step:?}");
    assert!(!printed.contains("owner-owner") && !printed.contains("newer-newer"));
    app.take(step);
    assert_eq!(app.settings.keep(&Page::Security), None);
    app.reply(path::PASSWORD, 200, &Value::Null);
    assert!(matches!(
        &app.says[..],
        [Say::Tell { .. }, Say::Done { .. }]
    ));
}

#[test]
fn a_second_factor_is_on_only_after_the_first_code() {
    let mut app = App::member(false, &[]);
    app.open(&Page::Security);
    app.call(|settings, accounts, now| settings.enroll(accounts, now));
    let enrollment = json!({"secret": "ABCD", "uri": "otpauth://totp/x"});
    app.reply(path::FACTOR_ENROLL, 200, &enrollment);
    assert_eq!(app.settings.enrolling().unwrap().key, Secret::new("ABCD"));
    let code = Secret::new("000 000");
    app.call(|settings, accounts, now| settings.enable_factor(accounts, &code, now));
    app.refuse(path::FACTOR_ENABLE, Code::Invalid);
    assert!(app.settings.enrolling().is_some());
    app.call(|settings, accounts, now| settings.enable_factor(accounts, &code, now));
    app.reply(path::FACTOR_ENABLE, 200, &json!({"codes": ["one"]}));
    assert!(app.settings.enrolling().is_none());
    assert!(app.settings.revealed(&Page::Security).is_some());
    // Whoever comes back finds neither.
    app.close(&Page::Security);
    assert!(app.settings.revealed(&Page::Security).is_none());
}

#[test]
fn only_the_way_back_from_the_provider_connects_it() {
    let mut app = App::member(false, &[]);
    app.open(&Page::Security);
    app.call(|settings, accounts, now| settings.connect(accounts, "google", now));
    let page = app.pages.last().unwrap().clone();
    assert!(page.starts_with("https://chat.example.org/v2/auth/start?provider=google"));
    let tx = page.split("tx=").nth(1).unwrap().to_owned();
    let back = |app: &mut App, tx: &str| {
        let address = format!(
            "aulora://auth/callback?code=abc&server=https%3A%2F%2Fchat.example.org&tx={tx}"
        );
        let now = app.now();
        let dos = app.accounts.returned(&address, now);
        app.carry(dos);
        app.settle();
    };
    back(&mut app, "somebody-elses-visit-123");
    assert_eq!(app.count(path::CONNECT), 0);
    assert!(app.settings.visit().is_some());
    // The phone had put the app to sleep, so there is no connection yet.
    app.cut();
    back(&mut app, &tx);
    assert_eq!(app.count(path::CONNECT), 1);
    assert!(app.settings.visit().is_none());
    app.reply(path::CONNECT, 200, &Value::Null);
    assert!(matches!(
        &app.says[..],
        [Say::Tell { .. }, Say::Done { .. }]
    ));
    back(&mut app, &tx);
    assert_eq!(app.count(path::CONNECT), 1);
}

#[test]
fn a_picture_goes_up_and_then_onto_the_profile() {
    let mut app = at_profile();
    let set = |app: &mut App, bytes| {
        let picture = Picture::new("me.jpg", bytes).map_err(Into::into);
        app.call(|settings, accounts, now| {
            settings.set_picture(accounts, &Page::Profile, picture, now)
        });
    };
    // One that nobody could make a picture of says why, and nothing leaves.
    set(&mut app, b"II*\0 straight from a camera".to_vec());
    let problem = app.settings.problem(&Page::Profile);
    assert_eq!(problem, Some(Picture::UNCLEANABLE));
    assert!(app.sent.is_empty());

    // It goes without the place that was in it.
    let size = plain(9).len();
    assert!(photo(9).len() > size);
    set(&mut app, photo(9));
    let start = app.last("attachments.start").1;
    assert_eq!(
        (&start["size"], &start["mime"]),
        (&json!(size), &json!("image/jpeg"))
    );
    assert_eq!(
        app.last("attachments.start").1["place"],
        json!({"kind": "profile"})
    );
    let started = json!({"id": "a1", "partSize": 4_194_304, "parts": 1});
    app.done("attachments.start", started.clone());
    let (ticket, path, length) = app.puts.pop().unwrap();
    assert_eq!(
        (path.as_str(), length),
        ("/v2/attachments/a1/original/0", size)
    );
    assert!(app.settings.is_busy(&Page::Profile));
    app.replied(ticket, 204, String::new());
    app.settle();
    app.done("attachments.finish", json!("a1"));
    assert_eq!(app.last("attachments.setAvatar").1["attachment"], "a1");
    app.done("attachments.setAvatar", Value::Null);
    assert_eq!(
        app.says.last(),
        Some(&Say::Done {
            page: Page::Profile
        })
    );

    // The server has no place for the bytes. That is no failure, however often it says so.
    set(&mut app, photo(9));
    app.done("attachments.start", started.clone());
    let busy = json!({"code": "unavailable", "message": "Busy.", "retryAfterMs": 2_000});
    for _ in 0..8 {
        let (ticket, ..) = app.puts.pop().unwrap();
        app.replied(ticket, 503, busy.to_string());
        app.settle();
        assert!(app.puts.is_empty(), "not at once");
        assert!(app.settings.is_busy(&Page::Profile));
        assert_eq!(app.settings.problem(&Page::Profile), None);
        app.pass(4_000);
        assert_eq!(app.puts.len(), 1);
    }
    let (ticket, ..) = app.puts.pop().unwrap();
    app.replied(ticket, 204, String::new());
    app.settle();
    app.done("attachments.finish", json!("a1"));
    app.done("attachments.setAvatar", Value::Null);

    // The bytes don't arrive, and nobody says why. What had begun is given up at the server too.
    set(&mut app, photo(9));
    app.done("attachments.start", started);
    for _ in 0..4 {
        let (ticket, ..) = app.puts.pop().unwrap();
        app.replied(ticket, 503, String::new());
        app.settle();
        app.pass(4_000);
    }
    assert!(app.puts.is_empty());
    assert_eq!(app.last("attachments.discard").1["id"], "a1");
    assert!(app.settings.problem(&Page::Profile).is_some());
    assert!(!app.settings.is_busy(&Page::Profile));
}
