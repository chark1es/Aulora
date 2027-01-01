//! What a changed message goes over. The rest of the crate needs a browser, and this part doesn't.
use aulora_api::{Id, chat::Message};
use correct::{Base, Sent, Text};

#[path = "../src/correct.rs"]
mod correct;

fn text(revision: i64, body: &str) -> Text {
    Text {
        revision,
        body: body.into(),
    }
}

fn sent(over: i64, body: &str, is_saved: bool) -> Sent {
    Sent {
        message: Id::new("m1").unwrap(),
        over,
        body: body.into(),
        is_saved,
    }
}

#[test]
fn what_someone_else_wrote_is_shown_before_anything_goes_over_it() {
    let mut base = Base::new(text(0, "at ten"));
    assert!(!base.is_changed(None, "at ten "));
    assert!(base.is_changed(None, "At ten"));
    let now = text(5, "at eleven");
    let theirs = base.theirs(Some(&now), None, "At ten");
    assert_eq!(theirs.as_deref(), Some("at eleven"));
    // Both wrote the same.
    assert_eq!(base.theirs(Some(&now), None, "at eleven"), None);
    assert!(!base.hears(Some(&now), None));
    assert_eq!(base.words(None), "at ten");

    base.accepts(now.clone());
    assert_eq!(base.theirs(Some(&now), None, "At ten"), None);
    assert_eq!((base.words(None), base.over(Some(&now))), ("at eleven", 5));
    // Somebody took their change back. That is nothing to ask about.
    assert!(base.hears(Some(&text(6, "at eleven")), None));
    assert_eq!(base.over(None), 6);
}

#[test]
fn an_editor_that_was_opened_again_knows_what_is_on_its_way() {
    // The first editor sent B over A, and the person wrote A again. This is the second one.
    let mut base = Base::new(text(0, "A"));
    let (way, saved) = (sent(0, "B", false), sent(0, "B", true));
    assert!(base.is_changed(Some(&way), "A"), "A is a change of B");
    // B isn't safe yet either.
    assert!(base.is_changed(Some(&way), "B"));
    // The answer comes before the message.
    assert!(base.is_changed(Some(&saved), "A"));
    assert!(!base.is_changed(Some(&saved), "B"));
    assert_eq!(base.words(Some(&saved)), "B", "what Discard goes back to");

    // And now the message, which is their own and no conflict.
    let now = text(5, "B");
    assert_eq!(base.theirs(Some(&now), Some(&saved), "A"), None);
    assert!(base.hears(Some(&now), Some(&saved)));
    assert_eq!((base.words(Some(&saved)), base.over(None)), ("B", 5));
    assert!(base.is_changed(Some(&saved), "A"));

    // Somebody else came after that.
    let now = text(6, "C");
    let theirs = base.theirs(Some(&now), Some(&saved), "A");
    assert_eq!(theirs.as_deref(), Some("C"));
}

#[test]
fn what_the_server_refused_leaves_the_text_as_it_was() {
    let base = Base::new(text(0, "A"));
    assert!(!base.is_changed(None, "A"));
    assert!(base.is_changed(None, "B"));
    assert_eq!(base.words(None), "A");
}

#[test]
fn a_deleted_message_says_nothing() {
    let message = |deleted_at: Option<i64>| {
        let message = serde_json::json!({
            "id": "m1", "channel": "c", "seq": 1, "author": "mira", "at": 1, "body": "A",
            "thread": null, "replyTo": null, "attachments": [], "mentions": {},
            "mentionsMe": false, "reactions": [], "replies": null, "editedAt": 7,
            "deletedAt": deleted_at, "pinnedAt": null, "system": null,
        });
        serde_json::from_value::<Message>(message).unwrap()
    };
    assert_eq!(Text::of(&message(None)), Some(text(7, "A")));
    assert_eq!(Text::of(&message(Some(8))), None);
}
