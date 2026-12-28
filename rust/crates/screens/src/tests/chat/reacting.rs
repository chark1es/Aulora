//! All emojis, for a message and while someone writes.

use super::*;
use crate::reacting::{Support, Tone};

impl Phone {
    /// What the server was asked to do with reactions, since someone looked.
    fn reactions(&mut self) -> Vec<Value> {
        let left = self.left("chat.react");
        self.out.clear();
        left.into_iter().map(|call| call["args"].clone()).collect()
    }

    fn pick(&mut self, emoji: &str) {
        self.call(|client, now| client.pick_emoji(emoji, now));
    }

    fn opens_picker(&mut self) {
        self.does("m1", Does::Choose);
        assert!(titles(&mut self.client).contains(&"More emojis…".into()));
        self.does("m1", Does::PickEmoji);
        assert!(view(&mut self.client).shape.emojis);
    }

    /// Someone types this text at the end, a letter at a time, as a field reports it.
    fn types(&mut self, text: &str) {
        let room = self.room();
        for (at, letter) in text.char_indices() {
            let text = &text[..at + letter.len_utf8()];
            self.write(text);
            let caret = text.encode_utf16().count();
            if self.board().field.fill.is_none() {
                self.call(|client, now| client.caret(&room, Some(caret), now));
            }
        }
    }
}

#[test]
fn someone_reacts_with_any_emoji_and_finds_it_again() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.opens_picker();
    let now = phone.now();
    phone.client.find_emoji("rocket", now);
    assert_eq!(phone.client.picker().unwrap().cells()[0].text, "🚀");
    // What was found is said once, after a moment.
    assert!(phone.client.hints().is_empty() && phone.client.wake().is_some());
    phone.pass(1_000);
    let hints = phone.client.hints();
    assert!(matches!(&hints[..], [Hint::Say(found)] if found.ends_with("found")));
    phone.pass(1_000);
    assert!(phone.client.hints().is_empty());

    phone.out.clear();
    phone.pick("🚀");
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    assert!(phone.client.picker().is_none());
    let sent = phone.reactions();
    assert_eq!(
        (sent[0]["emoji"].as_str(), sent[0]["on"].as_bool()),
        (Some("🚀"), Some(true))
    );
    // Now it is the first in the menu, and has a name.
    phone.does("m1", Does::Choose);
    let rows = view(&mut phone.client).rows;
    let first = rows
        .iter()
        .find(|row| row.title.starts_with("React"))
        .unwrap();
    assert_eq!(first.title, "React with 🚀");
    assert_eq!(first.spoken(), "React with rocket");
}

#[test]
fn the_picker_never_takes_a_reaction_back() {
    let mut own = message(1, "theo");
    let reactions = json!([
        {"emoji": "👍", "count": 1, "mine": false, "users": []},
        {"emoji": "👍🏽", "count": 2, "mine": true, "users": []},
    ]);
    own.reactions = serde_json::from_value(reactions).unwrap();
    let mut phone = Phone::with(vec![own]);
    let said = phone.rows()[0].spoken(None);
    let words = "thumbs up 1 reaction. thumbs up, medium skin tone 2 reactions, with yours";
    assert!(said.ends_with(words), "{said}");
    phone.opens_picker();
    phone.out.clear();
    phone.pick("👍🏽");
    assert!(phone.client.picker().is_none() && phone.reactions().is_empty());
    phone.does("m1", Does::Choose);
    assert!(titles(&mut phone.client).contains(&"Take back 👍🏽".into()));
}

#[test]
fn a_picker_closes_with_its_message() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.opens_picker();
    let gone = Message {
        body: None,
        deleted_at: Some(1),
        ..message(1, "theo")
    };
    phone.event(2, &gone);
    assert!(phone.client.picker().is_none());
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    // And whoever goes back finds nothing of it.
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.opens_picker();
    phone.act(&Action::Back);
    assert!(phone.client.picker().is_none());
}

#[test]
fn the_skin_tone_and_the_width_stay() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.client.draws_emojis(Support::default());
    phone.opens_picker();
    phone.client.emoji_columns(6);
    phone.call(|client, now| client.emoji_tone(Some(Tone::Medium), now));
    phone.act(&Action::Back);
    phone.opens_picker();
    let picker = phone.client.picker().unwrap();
    assert_eq!((picker.columns(), picker.tone()), (6, Some(Tone::Medium)));
    phone.act(&Action::Back);
    phone.types("so :+1:");
    assert_eq!(phone.board().field.fill.as_deref(), Some("so 👍🏽"));
}

#[test]
fn a_code_is_offered_like_a_name_and_becomes_an_emoji() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.types("we did it :tad");
    let offers = phone.board().field.offers;
    let at = offers.iter().position(|offer| offer.name == "🎉 tada");
    let at = at.expect("the party popper");
    assert_eq!(offers[at].kind, "party popper");
    let room = phone.room();
    phone.call(|client, now| client.complete(&room, at, now));
    let field = phone.board().field;
    assert_eq!(field.fill.as_deref(), Some("we did it 🎉"));
    assert_eq!(field.caret, Some("we did it ".len() + 2));
    assert!(field.offers.is_empty());

    // Written to its end, nobody has to choose.
    phone.write("");
    phone.types(":tada:");
    assert_eq!(phone.board().field.fill.as_deref(), Some("🎉"));
    // But not if it comes all at once, such as from somewhere else.
    phone.write("");
    phone.write("a :tada: b");
    assert_eq!(phone.board().field.fill, None);
}
