use aulora_api::access::{ChannelKind, Override};

use super::*;

fn chosen(users: &[&str]) -> Choosing {
    let mut who = Choosing::default();
    for user in users {
        who.toggle(id(user));
    }
    who
}

fn has(app: &App, channel: &str) -> Vec<Offer> {
    offers(app.account(), &id(channel), app.now().unix)
}

fn act(app: &mut App, channel: &str, offer: Offer) {
    app.call(|people, accounts, now| people.act(accounts, &id(channel), offer, now));
}

fn preference(channel: &str, pinned: Option<i64>, hidden: bool) -> Value {
    json!({"channel": channel, "pinnedAt": pinned, "hidden": hidden})
}

fn group(name: &str, people: &[&str]) -> Value {
    let mut group = fixtures::direct(name, people);
    group["kind"] = "group_dm".into();
    group
}

#[test]
fn a_conversation_opens_once_it_is_really_there() {
    let mut app = App::new();
    let who = chosen(&["theo"]);
    app.call(|people, accounts, now| people.talk_to(accounts, &who, now));
    app.call(|people, accounts, now| people.talk_to(accounts, &who, now));
    assert_eq!(app.sent.len(), 1);
    let (_, args) = app.last("access.open_direct");
    assert_eq!(args, json!({"users": ["theo"], "group": false}));
    app.done("access.open_direct", json!("d1"));
    assert!(app.said().is_empty() && app.people.is_starting());
    app.event(
        "user:mira",
        "direct",
        fixtures::direct("d1", &["mira", "theo"]),
    );
    assert_eq!(app.said(), [Say::Open(id("d1"))]);
    assert!(!app.people.is_starting());
}

#[test]
fn a_hidden_conversation_comes_back_with_the_people_in_it() {
    let mut app = App::with(&[], &[group("g1", &["mira", "theo", "ana"])]);
    app.event("user:mira", "preference", preference("g1", None, true));
    let who = chosen(&["theo", "ana"]);
    app.call(|people, accounts, now| people.talk_to(accounts, &who, now));
    let (_, args) = app.last("access.open_direct");
    assert_eq!(args, json!({"users": ["ana", "theo"], "group": true}));
    app.done("access.open_direct", json!("g1"));
    assert_eq!(app.said(), [Say::Open(id("g1"))]);
    let (_, args) = app.last("access.hide_channel");
    assert_eq!(args, json!({"channel": "g1", "hidden": false}));
}

#[test]
fn nobody_and_too_many_arent_a_conversation() {
    let mut app = App::new();
    app.call(|people, accounts, now| people.talk_to(accounts, &chosen(&[]), now));
    let many = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    app.call(|people, accounts, now| people.talk_to(accounts, &chosen(&many), now));
    assert!(chosen(&many[..9]).problem().is_none());
    assert!(app.sent.is_empty());
    assert_eq!(app.said().len(), 2);
    app.cut();
    app.call(|people, accounts, now| people.talk_to(accounts, &chosen(&["theo"]), now));
    assert!(app.sent.is_empty());
    assert!(matches!(&app.said()[..], [Say::Tell(why)] if why.contains("offline")));
}

#[test]
fn a_choice_can_be_taken_back_and_leaves_out_bots_and_oneself() {
    let mut who = chosen(&["theo", "ana", "theo"]);
    assert_eq!(who.chosen(), [id("ana")]);
    assert_eq!(who.label(), "Start the conversation");
    who.toggle(id("sam"));
    assert_eq!(who.label(), "Start a group of 3");
    who.keep(|user| *user != id("ana"));
    assert_eq!(who.chosen(), [id("sam")]);

    let mut bot = person("helper", "online", 1);
    bot["member"]["bot"] = true.into();
    let one = |person: Value| serde_json::from_value(person).unwrap();
    assert!(!Choosing::offers(&one(bot), &id("mira")));
    assert!(!Choosing::offers(
        &one(person("mira", "online", 1)),
        &id("mira")
    ));
    assert!(Choosing::offers(
        &one(person("theo", "online", 1)),
        &id("mira")
    ));
}

#[test]
fn a_menu_offers_what_can_be_done_now() {
    let mut open = fixtures::channel("open", "text", 0);
    open["joined"] = false.into();
    let mut old = fixtures::channel("old", "text", 1);
    old["archived"] = true.into();
    let general = fixtures::channel("general", "text", 2);
    let directs = [
        fixtures::direct("d1", &["mira", "theo"]),
        group("g1", &["mira", "theo", "ana"]),
    ];
    let mut app = App::with(&[open, old, general], &directs);
    assert_eq!(has(&app, "general"), [Offer::Hide, Offer::Leave]);
    assert_eq!(has(&app, "open"), [Offer::Hide, Offer::Join]);
    assert_eq!(has(&app, "old"), [Offer::Leave]);
    assert_eq!(has(&app, "d1"), [Offer::Pin, Offer::Hide]);
    assert_eq!(has(&app, "g1"), [Offer::Pin, Offer::Hide, Offer::Leave]);
    assert!(has(&app, "gone").is_empty());

    app.event("user:mira", "preference", preference("d1", Some(5), true));
    assert_eq!(has(&app, "d1"), [Offer::Unpin, Offer::Show]);
    app.leave();
    assert!(has(&app, "general").is_empty());
}

#[test]
fn in_a_timeout_nobody_joins() {
    let mut open = fixtures::channel("open", "text", 0);
    open["joined"] = false.into();
    let mut app = App::with(std::slice::from_ref(&open), &[]);
    let mut access = fixtures::access(&[open], false);
    access["me"]["timeoutUntil"] = (START + 60_000).into();
    app.event("workspace", "access", access);
    assert_eq!(has(&app, "open"), [Offer::Hide]);
}

#[test]
fn only_what_cant_be_undone_is_asked_first() {
    let channel = |kind: &str, private: bool| {
        let mut channel = fixtures::channel("c", kind, 0);
        channel["private"] = private.into();
        serde_json::from_value(channel).unwrap()
    };
    assert_eq!(Offer::Leave.question(&channel("text", false), "c"), None);
    assert_eq!(Offer::Hide.question(&channel("text", true), "c"), None);
    let question = Offer::Leave.question(&channel("text", true), "plans");
    assert_eq!(question.unwrap().title, "Leave plans?");
    assert!(
        Offer::Leave
            .question(&channel("group_dm", false), "Theo")
            .is_some()
    );
    assert_eq!(Offer::Leave.label(ChannelKind::GroupDm), "Leave group");
}

#[test]
fn each_change_goes_out_once_and_a_refusal_is_said() {
    let mut app = App::with(&[], &[fixtures::direct("d1", &["mira", "theo"])]);
    act(&mut app, "d1", Offer::Pin);
    act(&mut app, "d1", Offer::Pin);
    assert_eq!(app.sent.len(), 1);
    assert!(app.people.is_acting(&id("d1")) && app.people.is_busy());
    let (_, args) = app.last("access.pin_direct");
    assert_eq!(args, json!({"channel": "d1", "pinned": true}));
    app.fail("access.pin_direct", Code::Denied);
    assert_eq!(app.said(), [Say::Tell("Not like this.".into())]);
    assert!(!app.people.is_acting(&id("d1")));

    app.cut();
    act(&mut app, "d1", Offer::Hide);
    assert_eq!(app.sent.len(), 1);
    assert!(matches!(&app.said()[..], [Say::Tell(why)] if why.contains("offline")));
}

#[test]
fn blocking_someone_keeps_the_others_as_they_are() {
    let mut app = App::with(&[fixtures::channel("general", "text", 0)], &[]);
    let view = serde_json::to_value(aulora_api::access::Permissions::of(&[
        aulora_api::access::Permission::ViewChannel,
    ]))
    .unwrap();
    let one = |kind: &str, who: &str, deny: &Value| json!({"target": {"type": kind, "id": who}, "allow": "0", "deny": deny});
    let list = json!([
        one("member", "sam", &view),
        one("member", "ana", &json!("0")),
        one("role", "guest", &view),
    ]);
    let list: Vec<Override> = serde_json::from_value(list).unwrap();
    assert_eq!(blocked(&list), [id("sam")]);
    let block = |app: &mut App, user: &str, blocks: bool| {
        app.call(|people, accounts, now| {
            people.block(accounts, &id("general"), &id(user), blocks, now)
        });
        app.last("access.block_users").1
    };
    let args = block(&mut app, "theo", true);
    assert_eq!(
        args,
        json!({"channel": "general", "block": ["theo"], "unblock": []})
    );
    // The same again waits until the server has said what became of it, and nobody else does.
    block(&mut app, "theo", false);
    assert_eq!(app.sent.len(), 1);
    let args = block(&mut app, "sam", false);
    assert_eq!(
        args,
        json!({"channel": "general", "block": [], "unblock": ["sam"]})
    );
    assert_eq!(app.sent.len(), 2);
}
