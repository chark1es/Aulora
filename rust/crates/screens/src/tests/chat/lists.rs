//! The pinned messages of a channel, and the threads that someone follows.

use super::*;
use crate::view::Badge;

const PINS: &str = "/v2/query/chat.pins";
const THREADS: &str = "/v2/query/chat.threads";

fn pinned(seq: i64, author: &str) -> Message {
    Message {
        pinned_at: Some(seq),
        ..message(seq, author)
    }
}

fn thread(seq: i64, mentioned: bool) -> Value {
    let mut root = message(seq, "theo");
    let replies = json!({"count": 3, "lastAt": 7, "people": ["mira"]});
    root.replies = serde_json::from_value(replies).unwrap();
    json!({"root": root, "mentioned": mentioned, "replied": true})
}

#[test]
fn pinned_messages_lead_back_into_the_conversation() {
    let mut phone = Phone::with(vec![message(1, "theo"), message(9, "mira")]);
    phone.press("More");
    phone.press("Pinned messages");
    assert_eq!(phone.title(), "Pinned messages");
    assert_eq!(status(&mut phone.client), "Loading…");
    assert_eq!(phone.body(PINS)["channel"], "general");
    let next = json!({"at": 1, "id": "m1"});
    let items = [pinned(2, "mira"), pinned(1, "theo")];
    phone.answer(PINS, json!({"items": items, "next": next}));
    let list = view(&mut phone.client);
    assert_eq!(list.status, None);
    let shown: Vec<_> = list.rows.iter().map(|row| row.detail.as_str()).collect();
    assert_eq!(shown, ["text 2", "text 1", ""]);
    assert_eq!(list.rows[0].title, "You");
    assert!(list.rows[0].face.is_some());
    phone.press("Show more");
    assert_eq!(phone.body(PINS)["before"], next);
    phone.answer(PINS, json!({"items": [pinned(0, "theo")], "next": null}));
    let list = view(&mut phone.client);
    assert_eq!(list.rows.len(), 3);

    // The list and the menu are closed, and the conversation isn't there twice.
    phone.act(&list.rows[1].tap.as_ref().unwrap().0);
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "Ridgeline");
}

#[test]
fn pinned_messages_open_from_the_list_of_channels_too() {
    let mut phone = Phone::new();
    phone.act(&Action::OpenPins(phone.account, id("general")));
    phone.answer(PINS, json!({"items": [], "next": null}));
    assert!(status(&mut phone.client).starts_with("Nothing is pinned"));
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "Ridgeline");
}

#[test]
fn threads_are_loaded_again_after_one_was_read() {
    let mut phone = Phone::new();
    phone.press("Threads");
    assert_eq!(status(&mut phone.client), "Loading…");
    let next = json!({"mentioned": false, "last": {"at": 7, "id": "m2"}});
    let items = [thread(1, true), thread(2, false)];
    phone.answer(THREADS, json!({"items": items, "next": next}));
    let list = view(&mut phone.client);
    assert_eq!(list.status, None);
    assert!(list.rows[0].title.ends_with(" · general"));
    assert_eq!(list.rows[0].detail, "text 1\n3 replies · Mentioned you");
    assert!(matches!(
        list.rows[0].badge,
        Some(Badge { count: None, .. })
    ));
    assert_eq!((list.rows[1].at, &list.rows[1].badge), (Some(7), &None));
    phone.press("Show more");
    assert_eq!(phone.body(THREADS)["before"], next);
    // One of them has moved between the two pages, and is there once.
    let items = [thread(2, false), thread(3, false)];
    phone.answer(THREADS, json!({"items": items, "next": null}));
    let list = view(&mut phone.client);
    assert_eq!(list.rows.len(), 3);

    phone.act(&list.rows[0].tap.as_ref().unwrap().0);
    let room = view(&mut phone.client).shape.room.unwrap();
    assert_eq!(room.thread, Some(id("m1")));
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "Threads");
    // What was there stays until the answer comes.
    assert_eq!(view(&mut phone.client).rows.len(), 3);
    let items = [thread(1, false)];
    phone.answer(THREADS, json!({"items": items, "next": null}));
    let list = view(&mut phone.client);
    assert_eq!((list.rows.len(), &list.rows[0].badge), (1, &None));
}

#[test]
fn threads_say_why_they_are_missing_and_forget_a_channel_that_is_gone() {
    let mut phone = Phone::new();
    phone.press("Threads");
    let failure = serde_json::to_value(own::failure(Code::Unavailable)).unwrap();
    phone.reply(THREADS, 503, &failure);
    assert_eq!(status(&mut phone.client), "Not like this.");
    phone.press("Try again");
    phone.answer(THREADS, json!({"items": [thread(1, false)], "next": null}));
    assert_eq!(view(&mut phone.client).rows.len(), 1);
    phone.may(&[], &[]);
    let list = view(&mut phone.client);
    assert!(list.rows.is_empty());
    assert!(list.status.unwrap().starts_with("No threads yet."));
}

/// Someone listens to what was written, and not to whether its author is there now.
#[test]
fn a_message_says_nothing_of_where_its_author_is_now() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.pass(100);
    let theo = json!([person("theo", "Theo Park", None)]);
    assert!(phone.answer("/v2/query/people.by_id", theo));
    let face = phone.client.face(phone.account, &id("theo")).unwrap();
    assert!(face.status.is_some());

    phone.act(&Action::OpenPins(phone.account, id("general")));
    phone.answer(PINS, json!({"items": [pinned(1, "theo")], "next": null}));
    let pins = view(&mut phone.client).rows;
    phone.act(&Action::OpenThreads(phone.account));
    phone.answer(THREADS, json!({"items": [thread(1, false)], "next": null}));
    let threads = view(&mut phone.client).rows;
    for row in [&pins[0], &threads[0]] {
        assert_eq!(row.spoken(), format!("{}, {}", row.title, row.detail));
        // The picture stays.
        assert!(row.face.is_some());
    }
}

#[test]
fn a_start_without_a_connection_shows_what_the_phone_knows() {
    let has = |phone: &mut Phone, title: &str| {
        let rows = view(&mut phone.client).rows;
        rows.iter().any(|row| row.title == title)
    };
    let mut phone = Phone::new();
    phone.pass(5_000);
    let mut phone = phone.again_without_network();
    assert_eq!(phone.title(), "Ridgeline");
    assert!(has(&mut phone, "general") && has(&mut phone, "Drive"));

    // The server says that this person has left meanwhile, and nothing of it is kept.
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(false, &[], false)));
    assert!(!has(&mut phone, "general"));
    phone.pass(5_000);
    let mut phone = phone.again_without_network();
    assert!(!has(&mut phone, "general") && !has(&mut phone, "Drive"));
}
