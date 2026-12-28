//! What a tap on the parts of a message does, and the ways through a conversation.

use super::*;
use crate::{chat::Jump, view::Button};

fn tap(action: Option<&Action>) -> Does {
    match action {
        Some(Action::Message(_, _, does)) => does.clone(),
        other => panic!("not a message's: {other:?}"),
    }
}

fn answered() -> Message {
    let mut second = message(2, "mira");
    second.reply_to = Some(
        serde_json::from_value(json!({"id": "m1", "author": "theo", "excerpt": "text 1"})).unwrap(),
    );
    second.reactions = serde_json::from_value(json!([
        {"emoji": "👍", "count": 2, "mine": true, "users": []},
        {"emoji": "🎉", "count": 1, "mine": false, "users": []},
    ]))
    .unwrap();
    let replies = json!({"count": 3, "lastAt": 0, "people": ["theo"]});
    second.replies = serde_json::from_value(replies).unwrap();
    second
}

#[test]
fn each_part_of_a_message_says_what_a_tap_on_it_does() {
    let mut phone = Phone::with(vec![message(1, "theo"), answered()]);
    let said = phone.rows().remove(1);
    let quote = said.quote.clone().unwrap();
    assert_eq!(quote.text, "text 1");
    assert_eq!(tap(quote.tap.as_ref()), Does::GoTo(id("m1")));
    // Not "the other way round", so that a second tap can't undo the first.
    let does: Vec<Does> = said
        .reactions
        .iter()
        .map(|one| tap(one.tap.as_ref()))
        .collect();
    let expected = [
        Does::React("👍".into(), false),
        Does::React("🎉".into(), true),
    ];
    assert_eq!(does, expected);
    let (words, open) = said.replies.clone().unwrap();
    assert!(words.starts_with("3 replies from "), "{words}");
    assert_eq!(tap(Some(&open)), Does::Thread);
    // Whoever can't see it hears all of that, without an emoji that a phone may not name.
    let spoken = said.spoken(None);
    assert!(spoken.contains("2 reactions, with yours"), "{spoken}");
    assert!(
        spoken.contains("3 replies from ") && !spoken.contains('👍'),
        "{spoken}"
    );
    // And finds what only a finger reaches in the row.
    phone.does("m2", Does::Choose);
    let menu = titles(&mut phone.client);
    for title in ["Go to the message it replies to", "Open thread"] {
        assert!(menu.contains(&title.to_owned()), "{menu:?}");
    }
}

#[test]
fn a_quote_of_a_deleted_message_leads_nowhere() {
    let mut second = answered();
    second.reply_to.as_mut().unwrap().excerpt = None;
    let mut phone = Phone::with(vec![message(1, "theo"), second]);
    assert_eq!(phone.rows()[1].quote.as_ref().unwrap().tap, None);
}

#[test]
fn far_above_the_end_there_is_a_way_to_it() {
    let messages = (1..=30).map(|seq| message(seq, "theo")).collect();
    let mut phone = Phone::with(messages);
    let room = phone.room();
    let labels = |phone: &mut Phone| {
        let jumps = phone.board().jumps;
        jumps
            .into_iter()
            .map(|one: Button| one.label)
            .collect::<Vec<_>>()
    };
    phone.call(|client, now| client.look(&room, Some(28), now));
    assert!(labels(&mut phone).is_empty());
    phone.call(|client, now| client.look(&room, Some(12), now));
    assert_eq!(labels(&mut phone), ["Newest messages"]);
    phone.client.hints();
    phone.act(&Action::Jump(room.clone(), Jump::Newest));
    assert_eq!(phone.client.hints(), [Hint::End(room)]);
}

#[test]
fn a_reply_can_go_to_the_channel_too_and_only_that_one() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    // There is no such choice outside of a thread.
    assert_eq!(phone.board().field.also, None);
    phone.does("m1", Does::Thread);
    let thread = Room {
        thread: Some(id("m1")),
        ..phone.room()
    };
    assert_eq!(phone.client.also_there(&thread, phone.now()), Some(false));
    phone.client.also(&thread, true);
    for both in [true, false] {
        phone.out.clear();
        phone.call(|client, now| client.write(&thread, "see you".into(), now));
        phone.call(|client, now| client.send(&thread, now));
        let sent = phone.left("chat.send");
        // One operation, which has the message for the channel with it.
        let waits = phone.client.rooms.talks(phone.account).unwrap().unsent();
        assert_eq!(waits.len(), 1, "{sent:?}");
        assert_eq!(waits[0].copy.is_some(), both, "{sent:?}");
        phone.out.clear();
        for call in sent {
            phone.done(&call, json!({"id": "m9", "seq": 9, "at": 0}));
        }
        phone.pass(10);
        // The one for the channel leaves once the server has the reply.
        let copies = phone.left("chat.send");
        assert_eq!(copies.len(), usize::from(both));
        for call in copies {
            assert_eq!(call["args"]["thread"], Value::Null);
            phone.done(&call, json!({"id": "m8", "seq": 8, "at": 0}));
        }
    }
}
