use aulora_api::people::{Section, Status};

use super::*;

/// The rows as a view would show them, with their sections.
fn rows(app: &App, of: Of) -> Vec<String> {
    let mut rows = vec![];
    for group in app.people.listed(of).groups {
        rows.push(format!("# {:?} {:?}", group.section, group.count));
        rows.extend(group.people.iter().map(|person| {
            let status = words::status(person.presence.status);
            format!("{} {status}", name(person))
        }));
    }
    rows
}

fn counts(list: &[(Value, i64)]) -> Value {
    let one = |(section, count): &(Value, i64)| json!({"section": section, "count": count});
    list.iter().map(one).collect()
}

fn online() -> Value {
    json!({"type": "online"})
}

fn offline() -> Value {
    json!({"type": "offline"})
}

/// Mira looks at two people who are there, and at one who isn't.
fn looking() -> App {
    let mut app = App::new();
    app.call(|people, accounts, now| people.open(accounts, Of::Members, now));
    assert!(app.people.listed(Of::Members).loading);
    app.answer(
        "people.sections",
        200,
        &counts(&[(online(), 2), (offline(), 1)]),
    );
    let there = [person("ana", "online", 1), person("theo", "idle", 1)];
    let asked = app.answer("people.directory", 200, &page(&there, None));
    assert_eq!(asked["section"], online());
    let asked = app.answer(
        "people.directory",
        200,
        &page(&[person("sam", "offline", 1)], None),
    );
    assert_eq!(asked["section"], offline());
    app
}

#[test]
fn everybody_stands_in_the_section_that_the_server_says() {
    let mut app = App::new();
    app.call(|people, accounts, now| people.open(accounts, Of::Members, now));
    let role = json!({"type": "role", "id": "lead"});
    app.answer(
        "people.sections",
        200,
        &counts(&[(role.clone(), 1), (offline(), 1)]),
    );
    let asked = app.answer(
        "people.directory",
        200,
        &page(&[person("ana", "dnd", 1)], None),
    );
    assert_eq!(asked["section"], role);
    // Nothing half-read is shown.
    assert!(rows(&app, Of::Members).is_empty());
    app.answer(
        "people.directory",
        200,
        &page(&[person("sam", "offline", 1)], None),
    );
    assert_eq!(
        rows(&app, Of::Members),
        [
            "# Role(Id(\"lead\")) Some(1)",
            "ana Do not disturb",
            "# Offline Some(1)",
            "sam Offline",
        ]
    );
    let listed = app.people.listed(Of::Members);
    assert!(!listed.loading && !listed.old && !listed.more);
    assert!(app.waiting.is_empty());
}

#[test]
fn a_long_list_goes_on_where_it_ended() {
    let mut app = App::new();
    app.call(|people, accounts, now| people.open(accounts, Of::Members, now));
    app.answer(
        "people.sections",
        200,
        &counts(&[(online(), 101), (offline(), 1)]),
    );
    let many: Vec<Value> = (0..100)
        .map(|n| person(&format!("p{n:03}"), "online", 1))
        .collect();
    app.answer("people.directory", 200, &page(&many, Some("p099")));
    assert!(app.people.listed(Of::Members).more);
    assert!(app.waiting.is_empty());

    app.call(|people, accounts, now| people.more(accounts, Of::Members, now));
    // Another tap meanwhile asks nothing twice.
    app.call(|people, accounts, now| people.more(accounts, Of::Members, now));
    assert_eq!(app.asked(), ["people.directory"]);
    // Somebody who changed their name comes again, and stands there once.
    let rest = [person("p005", "online", 1), person("zoe", "online", 1)];
    let asked = app.answer("people.directory", 200, &page(&rest, None));
    assert_eq!(asked["after"], json!({"label": "p099", "user": "p099"}));
    let listed = app.people.listed(Of::Members);
    assert_eq!(listed.groups[0].people.len(), 101);
    // The next section is still to come.
    assert!(listed.more);
}

#[test]
fn who_comes_or_goes_shows_at_once_and_moves_soon() {
    let mut app = looking();
    let presence = json!([{"user": "sam", "status": "online", "text": null, "version": 2}]);
    app.event("people", "presence", presence);
    assert_eq!(rows(&app, Of::Members)[4], "sam Online");
    // Several within a moment are one question.
    let presence = json!([{"user": "ana", "status": "offline", "text": null, "version": 2}]);
    app.event("people", "presence", presence);
    assert!(app.waiting.is_empty());
    app.pass(2_000);
    assert_eq!(app.asked(), ["people.sections"]);
    app.answer(
        "people.sections",
        200,
        &counts(&[(online(), 2), (offline(), 1)]),
    );
    let there = [person("sam", "online", 2), person("theo", "idle", 1)];
    app.answer("people.directory", 200, &page(&there, None));
    // What was there stays until the new list is whole.
    assert_eq!(rows(&app, Of::Members)[1], "ana Offline");
    app.answer(
        "people.directory",
        200,
        &page(&[person("ana", "offline", 2)], None),
    );
    assert_eq!(
        rows(&app, Of::Members),
        [
            "# Online Some(2)",
            "sam Online",
            "theo Away",
            "# Offline Some(1)",
            "ana Offline",
        ]
    );
    // Someone who only goes away for a while stays in their section.
    let presence = json!([{"user": "sam", "status": "idle", "text": null, "version": 3}]);
    app.event("people", "presence", presence);
    app.pass(10_000);
    assert!(app.waiting.is_empty());
}

#[test]
fn an_older_answer_doesnt_bring_an_old_presence_back() {
    let mut app = looking();
    let presence = json!([{"user": "ana", "status": "dnd", "text": null, "version": 5}]);
    app.event("people", "presence", presence);
    let old = serde_json::from_value(person("ana", "online", 4)).unwrap();
    app.people.meet(old);
    let ana = app.people.presence(&id("ana")).unwrap();
    assert_eq!(ana.status, Status::Dnd);
}

#[test]
fn a_search_waits_for_a_pause_and_shows_nothing_else() {
    let mut app = looking();
    for name in ["t", "th", "the"] {
        app.call(|people, accounts, now| people.search(accounts, Of::Members, name, now));
        app.pass(100);
    }
    assert!(app.waiting.is_empty());
    assert_eq!(app.people.searched(Of::Members), "the");
    app.pass(250);
    assert!(rows(&app, Of::Members).is_empty());
    assert!(app.people.listed(Of::Members).loading);
    // Something else is typed before the answer comes, which then says nothing.
    app.call(|people, accounts, now| people.search(accounts, Of::Members, "sam", now));
    app.pass(250);
    app.answer(
        "people.directory",
        200,
        &page(&[person("theo", "online", 1)], None),
    );
    assert!(rows(&app, Of::Members).is_empty());
    let asked = app.answer(
        "people.directory",
        200,
        &page(&[person("sam", "offline", 1)], None),
    );
    assert_eq!(asked["search"], "sam");
    assert_eq!(asked["section"], json!({"type": "all"}));
    assert_eq!(rows(&app, Of::Members), ["# All None", "sam Offline"]);
    // The other list has a search of its own.
    app.call(|people, accounts, now| people.open(accounts, Of::Choice, now));
    assert_eq!(app.people.searched(Of::Choice), "");
}

#[test]
fn a_server_that_cant_answer_is_asked_again_and_the_list_stays() {
    let mut app = looking();
    app.event("people", "profile", person("ana", "online", 1));
    app.pass(2_000);
    app.refuse("people.sections", Code::Unavailable);
    let listed = app.people.listed(Of::Members);
    assert_eq!(listed.problem, Some("Not like this."));
    assert!(listed.old && !listed.loading);
    assert_eq!(listed.groups.len(), 2);
    assert!(app.waiting.is_empty());
    app.pass(5_000);
    assert_eq!(app.asked(), ["people.sections"]);
}

#[test]
fn offline_the_list_is_old_and_nobody_is_said_to_be_there() {
    let mut app = looking();
    app.cut();
    assert!(app.people.listed(Of::Members).old);
    assert_eq!(app.people.presence(&id("ana")), None);
    app.reconnect(&[]);
    assert!(app.asked().contains(&"people.sections"));
}

#[test]
fn whoever_leaves_is_gone_at_once_and_so_is_everybody_for_someone_outside() {
    let mut app = looking();
    app.event(
        "workspace",
        "member",
        json!({"user": "ana", "member": null}),
    );
    assert_eq!(
        rows(&app, Of::Members)[..2],
        ["# Online Some(1)", "theo Away"]
    );
    assert_eq!(app.people.person(&id("ana")), None);

    app.leave();
    assert!(rows(&app, Of::Members).is_empty());
    assert_eq!(app.people.person(&id("theo")), None);
}

#[test]
fn people_beside_messages_are_asked_for_once() {
    let mut app = App::new();
    let shown = || [id("ana"), id("gone")];
    app.call(|people, accounts, now| people.show(accounts, [id("ana")], now));
    app.call(|people, accounts, now| people.show(accounts, shown(), now));
    assert!(app.waiting.is_empty());
    app.pass(100);
    assert_eq!(app.asked(), ["people.by_id"]);
    // Something stands for them until then.
    let drawn = Picture::Drawn("aulora:user:ana".into());
    assert_eq!(app.people.picture(&id("ana")), drawn);
    let mut ana = person("ana", "online", 1);
    ana["avatar"] = "file1".into();
    app.answer("people.by_id", 200, &json!([ana]));
    assert_eq!(
        app.people.picture(&id("ana")),
        Picture::Uploaded(id("file1"))
    );
    // The server doesn't know the other one, and isn't asked again.
    app.call(|people, accounts, now| people.show(accounts, shown(), now));
    app.pass(1_000);
    assert!(app.waiting.is_empty());
}

#[test]
fn what_someone_says_ends_when_they_said() {
    let mut app = App::new();
    app.call(|people, accounts, now| people.show(accounts, [id("ana")], now));
    app.pass(100);
    let mut ana = person("ana", "idle", 1);
    ana["presence"]["text"] = json!({"text": " At lunch ", "until": START + 10_000});
    app.answer("people.by_id", 200, &json!([ana]));
    let shown = |app: &App| {
        let presence = app.people.presence(&id("ana")).unwrap();
        words::presence(presence, app.now().unix)
    };
    assert_eq!(shown(&app), "Away · At lunch");
    assert_eq!(app.wake, Some(10_000));
    app.pass(9_900);
    assert_eq!(shown(&app), "Away");
}

#[test]
fn a_section_that_nobody_has_seen_yet_is_left_out() {
    let app = looking();
    let listed = app.people.listed(Of::Members);
    let sections: Vec<_> = listed.groups.iter().map(|group| group.section).collect();
    assert_eq!(sections, [&Section::Online, &Section::Offline]);
}
