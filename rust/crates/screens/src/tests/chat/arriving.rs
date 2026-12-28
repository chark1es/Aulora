//! What 1.x has left, and links that open the app.

use std::path::PathBuf;

use aulora_api::chat::Located;
use aulora_from_1x::{Past, Places};

use super::*;
use crate::{
    alerts::Alert,
    arriving::{Does as Arrive, TITLE},
};

/// What 1.x left, in a folder for one test.
pub(super) struct Left(PathBuf);

impl Left {
    pub(super) fn new(test: &str) -> Self {
        let name = format!("aulora-screens-1x-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let theirs = folder.join("theirs/migration/v1");
        std::fs::create_dir_all(&theirs).unwrap();
        let profiles = json!({"format": "aulora-profile-handoff", "version": 1,
            "activeAddress": null, "profiles": [
                {"address": "https://tiles.example.com", "name": "Acme"},
                {"address": SERVER, "name": "Ridgeline"}]});
        let item = |id: &str, channel: Option<&str>, thread: Option<&str>, text: &str| {
            json!({"id": id, "state": if channel.is_some() { "uncertain" } else { "draft" },
                "text": text, "channelId": channel, "threadRootId": thread,
                "createdAt": 1_700_000_000_000_i64, "failureReason": null, "attachments": []})
        };
        let recovery = json!({"format": "aulora-recovery-snapshot", "version": 1, "accounts": [
            {"server": "https://api.example.com", "userId": "mira", "items": [
                item("q1", Some("general"), None, "Tiles at noon"),
                item("draft:thread:m1", None, Some("m1"), "At the boat house"),
                item("q2", Some("gone"), None, &"Slate. ".repeat(100))]},
            {"server": "https://api.example.org", "userId": "theo", "items": [
                item("q1", Some("general"), None, "Not for Mira")]}]});
        for (name, value) in [("profiles.json", profiles), ("recovery.json", recovery)] {
            std::fs::write(theirs.join(name), value.to_string()).unwrap();
        }
        Self(folder)
    }

    pub(super) fn open(&self) -> Past {
        let places = Places {
            data: Some(self.0.join("theirs")),
            web: None,
            cache: None,
        };
        Past::open(&self.0.join("ours"), &places).unwrap()
    }

    /// How many messages would be there after a restart.
    pub(super) fn count(&self) -> usize {
        self.open().work().count()
    }
}

impl Drop for Left {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn labels(client: &mut Client) -> Vec<String> {
    let buttons = view(client).shape.buttons;
    buttons.into_iter().map(|button| button.label).collect()
}

/// Taps on the button or the row that is called so.
fn tap(client: &mut Client, name: &str) -> Vec<Do> {
    let view = view(client);
    let buttons = view.shape.buttons.into_iter();
    let mut named = buttons
        .filter(|button| button.label == name)
        .map(|button| button.action)
        .chain(view.rows.into_iter().filter_map(|row| {
            let (action, _) = row.tap?;
            row.title.starts_with(name).then_some(action)
        }));
    let action = named.next().unwrap_or_else(|| panic!("no {name}"));
    client.act(&action, &Typed::default(), NOW)
}

fn text(client: &mut Client) -> String {
    view(client).shape.text.unwrap_or_default()
}

impl Phone {
    fn taps(&mut self, name: &str) {
        let out = tap(&mut self.client, name);
        self.settle(out);
    }

    fn with_past(left: &Left) -> Self {
        let mut phone = Self::with(vec![]);
        phone.act(&Action::Back);
        phone.call(|client, now| client.found_past(left.open(), now));
        phone.client.hints();
        phone
    }

    fn first_row(&mut self) -> String {
        view(&mut self.client).rows[0].title.clone()
    }
}

#[test]
fn someone_from_1x_finds_their_workspaces_and_messages_before_signing_in() {
    let left = Left::new("first");
    let (mut client, _) = started(Ok(Saved::default()));
    assert_eq!(labels(&mut client), ["Continue"]);
    client.found_past(left.open(), NOW);
    let messages = format!("{TITLE} (4)");
    assert_eq!(
        labels(&mut client),
        [
            "Continue",
            "Acme (tiles.example.com)",
            "Ridgeline (chat.example.org)",
            &messages
        ]
    );
    assert!(text(&mut client).contains("once more"));
    // Nobody has seen them, so nothing of 1.x goes yet.
    assert!(client.hints().is_empty());

    tap(&mut client, &messages);
    let list = view(&mut client);
    assert_eq!((list.shape.title.as_str(), list.rows.len()), (TITLE, 5));
    assert!(list.rows[0].detail.contains("never sends any of this"));
    assert_eq!(list.rows[1].title, "Tiles at noon");
    assert!(list.rows[1].detail.contains("may have arrived"));
    assert!(list.rows[1].detail.contains("api.example.com"));
    assert_eq!(list.rows[1].at, Some(1_700_000_000_000));
    assert!(list.rows[3].title.ends_with('…'));
    // One of them doesn't fit into its row.
    assert!(client.hints().is_empty());
    tap(&mut client, "Slate.");
    assert!(text(&mut client).ends_with("Slate. "));
    assert_eq!(client.hints(), [Hint::Leave1x { messages: false }]);
    // Without a workspace there is nowhere to put it.
    assert_eq!(labels(&mut client), ["Copy", "Don’t show again"]);
    tap(&mut client, "Copy");
    assert_eq!(client.hints(), [Hint::Copy("Slate. ".repeat(100))]);
    assert_eq!(status(&mut client), "Copied.");

    // It asks first, and back is always the way out.
    tap(&mut client, "Don’t show again");
    assert!(view(&mut client).shape.title.ends_with('?'));
    tap(&mut client, "Cancel");
    assert_eq!(left.count(), 4);
    tap(&mut client, "Don’t show again");
    tap(&mut client, "Don’t show it again");
    assert_eq!((view(&mut client).rows.len(), left.count()), (4, 3));
    for name in ["Tiles", "At the", "Not for"] {
        tap(&mut client, name);
        tap(&mut client, "Don’t show again");
        tap(&mut client, "Don’t show it again");
    }
    assert_eq!(status(&mut client), "There is nothing left here.");
    assert_eq!(client.hints(), [Hint::Leave1x { messages: true }]);
    assert!(client.back());
    assert_eq!(labels(&mut client).len(), 3);
    assert!(!client.back(), "it leaves the app");
}

#[test]
fn an_old_workspace_is_signed_in_to_again_and_then_not_offered_any_more() {
    let left = Left::new("again");
    let mut phone = Phone::with_past(&left);
    // It is there after a restart, and someone is signed in to it already.
    phone.act(&Action::Switch);
    assert_eq!(
        titles(&mut phone.client),
        [
            "Ridgeline",
            "From the earlier app",
            "Acme",
            &format!("{TITLE} (4)")
        ]
    );
    let out = tap(&mut phone.client, "Acme");
    let [Do::Check { origin, .. }] = &out[..] else {
        panic!("{out:?}")
    };
    assert_eq!(origin.as_str(), "https://tiles.example.com");
    assert_eq!(
        phone.client.typed(Kind::Address),
        "https://tiles.example.com"
    );
    assert_eq!(left.open().workspaces().len(), 1);
}

#[test]
fn an_unsent_message_goes_into_its_conversation_and_nobody_sends_it() {
    let left = Left::new("put");
    let mut phone = Phone::with_past(&left);
    let messages = format!("{TITLE} (3)");
    assert_eq!(phone.first_row(), messages);
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    phone.write("from before");
    phone.act(&Action::Back);
    phone.taps(&messages);
    assert!(!titles(&mut phone.client).contains(&"Not for Mira".to_owned()));
    phone.taps("Tiles");
    assert!(text(&mut phone.client).contains("general"));
    phone.taps("Put into the conversation");
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    let fill = phone.board().field.fill;
    assert_eq!(fill.as_deref(), Some("from before\nTiles at noon"));
    assert!(phone.left("chat.send").is_empty());
    assert!(phone.client.hints().contains(&Hint::Write(phone.room())));
    // The store has it, so 1.x's is done with, also after a restart.
    assert_eq!(left.count(), 3);
    phone.act(&Action::Back);
    assert_eq!(phone.first_row(), format!("{TITLE} (2)"));
}

#[test]
fn what_the_phone_can_not_keep_stays_in_the_list() {
    let left = Left::new("memory");
    let mut phone = Phone::with_past(&left);
    let account = phone.account;
    phone.call(|client, now| client.stored(Stored::Unopened(account), now));
    phone.taps(TITLE);
    phone.taps("Tiles");
    phone.taps("Put into the conversation");
    let fill = phone.board().field.fill;
    assert_eq!(fill.as_deref(), Some("Tiles at noon"));
    assert_eq!(left.count(), 4);
}

#[test]
fn a_conversation_that_is_gone_says_so_and_loses_nothing() {
    let left = Left::new("gone");
    let mut phone = Phone::with_past(&left);
    phone.taps(TITLE);
    phone.taps("Slate.");
    phone.taps("Put into the conversation");
    assert!(status(&mut phone.client).contains("can’t write in this conversation"));
    assert_eq!(left.count(), 4);
    phone.taps("Copy");
    assert_eq!(status(&mut phone.client), "Copied.");
}

#[test]
fn the_draft_of_a_reply_finds_its_thread() {
    let left = Left::new("thread");
    let mut phone = Phone::with_past(&left);
    let open = |phone: &mut Phone| {
        phone.out.clear();
        phone.taps(TITLE);
        phone.taps("At the");
        phone.taps("Put into the conversation");
        assert!(view(&mut phone.client).busy);
        // A second tap asks nothing more.
        let again = view(&mut phone.client).shape.buttons[0].action.clone();
        phone.act(&again);
        only(&phone.out, "/v2/query/chat.locate").0
    };
    let ticket = open(&mut phone);
    phone.call(|client, now| client.handle(silence(ticket), now));
    assert!(status(&mut phone.client).contains("still copy"));
    phone.act(&Action::Back);
    phone.act(&Action::Back);

    let ticket = open(&mut phone);
    let located = Located {
        message: message(1, "theo"),
        root: None,
        window: Window {
            messages: vec![message(1, "theo")],
            older: false,
            newer: false,
        },
    };
    let located = serde_json::to_value(located).unwrap();
    phone.call(|client, now| client.handle(reply(ticket, 200, located), now));
    let room = Room {
        thread: Some(id("m1")),
        ..phone.room()
    };
    assert_eq!(view(&mut phone.client).shape.room, Some(room.clone()));
    let now = phone.now();
    let board = phone.client.board(&room, now).unwrap();
    assert_eq!(board.field.fill.as_deref(), Some("At the boat house"));
    assert_eq!(left.count(), 3);
    assert!(phone.left("chat.send").is_empty());
}

#[test]
fn a_link_fills_in_a_server_and_goes_nowhere_by_itself() {
    let (mut client, _) = started(Ok(Saved::default()));
    let before = view(&mut client).shape;
    for nothing in [
        "aulora://connect?server=x%20y",
        "aulora://auth/callback?code=x&tx=y",
    ] {
        assert!(client.returned(nothing.into(), NOW).is_empty());
        assert_eq!(view(&mut client).shape, before);
    }
    let link = "aulora://connect?server=chat.example.org";
    assert!(client.returned(link.into(), NOW).is_empty());
    assert_eq!(client.typed(Kind::Address), SERVER);
    // The field is built again, or what is in it wouldn't be seen. Also by a second link.
    let filled = view(&mut client).shape.filled;
    assert_ne!(filled, before.filled);
    client.returned("aulora://connect?server=other.example.org".into(), NOW);
    assert_ne!(view(&mut client).shape.filled, filled);
    assert_eq!(client.typed(Kind::Address), "https://other.example.org");
    assert!(text(&mut client).contains("Go on only if you know it"));

    // Whoever is at a later step stays there.
    let mut client = at_the_ways();
    let other = "aulora://connect?server=other.example.org";
    assert!(client.returned(other.into(), NOW).is_empty());
    assert_eq!(
        view(&mut client).shape.fields,
        [Kind::Email, Kind::Password]
    );
    assert!(status(&mut client).contains("open the link again"));
    // Whoever is signed in there goes there.
    let (mut client, _) = one_account();
    client.act(&Action::Switch, &Typed::default(), NOW);
    client.returned(link.into(), NOW);
    assert!(client.panes.here().is_some() && client.accounts.enter().is_none());
}

#[test]
fn an_invite_waits_for_one_account_and_goes_to_no_other() {
    let link = || "aulora://invite/abcd-efgh".to_owned();
    // It comes while Mira is outside.
    let (mut client, out) = one_account();
    let socket = socket(&out);
    frame(&mut client, socket, welcome());
    frame(
        &mut client,
        socket,
        snapshot("user:mira", user(false, &[], false)),
    );
    let before = view(&mut client).shape;
    assert_eq!(client.typed(Kind::Invite), "");
    assert!(client.returned(link(), NOW).is_empty());
    assert_eq!(client.typed(Kind::Invite), "ABCDEFGH");
    assert_ne!(view(&mut client).shape.filled, before.filled);
    // She is in, so it is over.
    frame(
        &mut client,
        socket,
        snapshot("user:mira", user(true, &[], false)),
    );
    assert_eq!(client.typed(Kind::Invite), "");

    // It comes before anybody is signed in, and is for whoever signs in next.
    let mut client = at_the_ways();
    client.returned(link(), NOW);
    let fields = [
        (Kind::Email, "mira@example.org"),
        (Kind::Password, "secret"),
    ];
    let (ticket, _) = only(&go(&mut client, &fields), "/v2/auth/sign-in");
    let out = client.handle(reply(ticket, 200, session()), NOW);
    let number = client.accounts.all()[0].number;
    let socket = self::socket(&out);
    frame(&mut client, socket, welcome());
    frame(
        &mut client,
        socket,
        snapshot("user:mira", user(false, &[], false)),
    );
    assert_eq!(client.typed(Kind::Invite), "ABCDEFGH");
    // Whoever comes after her doesn't get it.
    client.act(&Action::SignOut(number), &Typed::default(), NOW);
    assert_eq!(client.typed(Kind::Invite), "");
    assert!(!text(&mut client).contains("invite"));
}

#[test]
fn a_server_that_wants_a_newer_app_leads_to_the_store() {
    let (mut client, _) = started(Ok(Saved::default()));
    let out = go(&mut client, &[(Kind::Address, "chat.example.org")]);
    let [Do::Check { ticket, .. }] = out[..] else {
        panic!("{out:?}")
    };
    let gate = Gate::OldClient {
        minimum: "2.4.0".into(),
    };
    let event = Event::Checked {
        ticket,
        gate,
        refused: None,
    };
    client.handle(event, NOW);
    assert!(status(&mut client).contains("newer version"));
    client.hints();
    tap(&mut client, "Update Aulora");
    assert_eq!(client.hints(), [Hint::Store]);
}

#[test]
fn a_new_server_gets_its_first_owner() {
    let (mut client, _) = started(Ok(Saved::default()));
    let out = go(&mut client, &[(Kind::Address, "chat.example.org")]);
    let gate = open_gate(&out);
    let (ticket, _) = only(&client.handle(gate, NOW), "/v2/setup");
    let setup = json!({"claimed": false, "complete": false});
    let out = client.handle(reply(ticket, 200, setup), NOW);
    let (ticket, _) = only(&out, "/v2/auth/methods");
    let methods = json!({"local": true, "register": false, "minPasswordLength": 12,
        "providers": []});
    client.handle(reply(ticket, 200, methods), NOW);
    assert_eq!(view(&mut client).shape.title, "Set up this server");
    let fields = [
        (Kind::SetupToken, "abcdefgh"),
        (Kind::Workspace, "Ridgeline"),
        (Kind::Name, "Mira"),
        (Kind::Email, "mira@example.org"),
        (Kind::NewPassword, "long enough pw"),
    ];
    assert_eq!(view(&mut client).shape.fields, fields.map(|(kind, _)| kind));
    let (ticket, body) = only(&go(&mut client, &fields), "/v2/setup/claim");
    assert_eq!(body["workspace"], "Ridgeline");
    // Neither secret comes back into its field after a rotation.
    assert_eq!(client.typed(Kind::SetupToken), "");
    assert_eq!(client.typed(Kind::Workspace), "Ridgeline");
    client.handle(reply(ticket, 200, session()), NOW);
    assert_eq!(client.accounts.all().len(), 1);
}

#[test]
fn a_tap_that_comes_too_late_does_nothing() {
    let left = Left::new("late");
    let mut phone = Phone::with_past(&left);
    let account = Some(phone.account);
    for does in [
        Arrive::Put("nothing".into()),
        Arrive::Copy("nothing".into()),
        Arrive::PutAway("nothing".into()),
    ] {
        phone.act(&Action::Arriving(account, does));
    }
    assert!(phone.client.hints().is_empty());
    assert_eq!(left.count(), 4);
}

/// The server says this about versions, to a phone that is signed in.
fn versions(phone: &mut Phone, gate: Gate) {
    let find = |one: &Do| match one {
        Do::Check { ticket, .. } => Some(*ticket),
        _ => None,
    };
    let ticket = phone.out.iter().rev().find_map(find).expect("a question");
    let event = Event::Checked {
        ticket,
        gate,
        refused: None,
    };
    phone.call(|client, now| client.handle(event, now));
}

fn recommends(version: &str) -> Gate {
    Gate::Open(Box::new(Config {
        api_version: 2,
        version: "2.3.0".into(),
        min_client_version: "2.0.0".into(),
        recommended_client_version: Some(version.into()),
        capabilities: vec![],
    }))
}

#[test]
fn a_server_can_ask_for_a_newer_app_while_someone_is_signed_in() {
    let mut phone = Phone::with(vec![]);
    phone.client.version("2.1.0");
    phone.write("half a thought");
    // Not again with every connection, but some time later.
    phone.out.clear();
    phone.hear(welcome());
    assert!(!phone.out.iter().any(|one| matches!(one, Do::Check { .. })));
    phone.ticks += 11 * 60 * 1000;
    phone.hear(welcome());
    let minimum = "2.4.0".to_owned();
    versions(&mut phone, Gate::OldClient { minimum });
    let page = view(&mut phone.client);
    assert_eq!(page.shape.title, "Update Aulora");
    assert!(
        page.shape
            .text
            .unwrap()
            .contains("Ridgeline needs version 2.4.0")
    );
    phone.client.hints();
    phone.taps("Open the store");
    assert_eq!(phone.client.hints(), [Hint::Store]);
    // The other workspaces are still there, and back leads to them too.
    assert!(phone.client.back());
    assert_eq!(titles(&mut phone.client), ["Ridgeline"]);
    phone.act(&Action::OpenWorkspace(phone.account));

    // Nothing answers, so it stays as it was. Then the operator went back.
    phone.taps("Try again");
    versions(&mut phone, Gate::Offline);
    assert_eq!(view(&mut phone.client).shape.title, "Update Aulora");
    phone.taps("Try again");
    versions(&mut phone, recommends("2.1.0"));
    // What was open and half written is still there.
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    let room = phone.room();
    let talk = phone.client.rooms.get(room.account, &room.channel).unwrap();
    assert_eq!(talk.draft(&Slot::Channel), "half a thought");
}

#[test]
fn a_recommended_version_is_a_row_and_stops_nobody() {
    let mut phone = Phone::with(vec![]);
    phone.client.version("2.1.0");
    phone.act(&Action::Back);
    let before = titles(&mut phone.client);
    phone.ticks += 11 * 60 * 1000;
    phone.hear(welcome());
    versions(&mut phone, recommends("2.2.0"));
    let row = view(&mut phone.client).rows.remove(0);
    assert_eq!(row.spoken(), "A newer Aulora is there, Version 2.2.0");
    assert_eq!(titles(&mut phone.client)[1..], before);
    phone.client.hints();
    phone.taps("A newer Aulora");
    assert_eq!(phone.client.hints(), [Hint::Store]);
}

#[test]
fn an_address_on_the_list_is_confirmed_with_a_code_and_then_joins() {
    let (mut client, out) = one_account();
    let socket = socket(&out);
    frame(&mut client, socket, welcome());
    let out = frame(
        &mut client,
        socket,
        snapshot("user:mira", user(false, &[], false)),
    );
    let (ticket, _) = only(&out, "/v2/query/access.joining");
    let joining = json!({"workspace": "Ridgeline", "member": false, "inviteOnly": true,
        "banned": false, "allowlisted": true, "emailVerified": false,
        "emailHint": "m***@example.org"});
    client.handle(reply(ticket, 200, joining), NOW);
    assert!(text(&mut client).contains("m***@example.org"));

    // The server can refuse it, such as after too many mails.
    let (ticket, _) = only(&tap(&mut client, "Confirm by mail"), "/v2/auth/verify/own");
    assert!(view(&mut client).busy);
    let refused = json!({"code": "invalid", "message": "Too many mails."});
    client.handle(reply(ticket, 400, refused), NOW);
    assert_eq!(status(&mut client), "Too many mails.");
    let (ticket, _) = only(&tap(&mut client, "Confirm by mail"), "/v2/auth/verify/own");
    let mailed = json!({"proof": "p1", "email": "mira@example.org", "expiresAt": NOW.unix});
    client.handle(reply(ticket, 200, mailed), NOW);
    let page = view(&mut client).shape;
    assert_eq!(page.fields, [Kind::Code]);
    assert!(page.text.unwrap().contains("mira@example.org"));

    let confirm = page.buttons[0].action.clone();
    assert!(client.act(&confirm, &Typed::default(), NOW).is_empty());
    assert_eq!(status(&mut client), "Enter the code.");
    let code = typed(&[(Kind::Code, "123 456")]);
    let (ticket, body) = only(&client.act(&confirm, &code, NOW), "/v2/auth/verify");
    assert_eq!(
        (&body["proof"], &body["code"]),
        (&json!("p1"), &json!("123456"))
    );
    // The second of two taps sends nothing.
    assert!(client.act(&confirm, &code, NOW).is_empty());
    let out = client.handle(reply(ticket, 200, Value::Null), NOW);
    let joins = |one: &Do| matches!(one, Do::Frame { text, .. } if text.contains("access.join"));
    assert!(out.iter().any(joins), "{out:?}");
}

#[test]
fn what_has_no_owner_can_be_copied_and_goes_out_in_nobodys_name() {
    let left = Left::new("unowned");
    let item = json!({"id": "draft:general", "state": "draft", "text": "Whose is it?",
        "channelId": "general", "threadRootId": null, "createdAt": null, "failureReason": null,
        "attachments": []});
    let recovery = json!({"format": "aulora-recovery-snapshot", "version": 1, "accounts": [
        {"server": null, "userId": null, "items": [item]}]});
    let file = left.0.join("theirs/migration/v1/recovery.json");
    std::fs::write(file, recovery.to_string()).unwrap();
    let key = left.open().work().next().unwrap().key.clone();
    let mut phone = Phone::with_past(&left);
    // It isn't among those of whoever is signed in.
    let is_named = |title: &String| title.starts_with(TITLE);
    assert!(!titles(&mut phone.client).iter().any(is_named));
    // Not even a tap that nobody could make puts it into a conversation.
    phone.act(&Action::Arriving(Some(phone.account), Arrive::Put(key)));
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    assert_eq!(phone.board().field.fill.unwrap_or_default(), "");
    assert_eq!(left.count(), 1);

    phone.act(&Action::Switch);
    phone.taps(TITLE);
    phone.taps("Whose");
    assert!(text(&mut phone.client).contains("didn’t note who wrote this"));
    assert_eq!(labels(&mut phone.client), ["Copy", "Don’t show again"]);
}

#[test]
fn a_notice_leads_past_the_list_of_earlier_messages() {
    let left = Left::new("notice");
    let mut phone = Phone::with_past(&left);
    phone.client.use_notices(None, 0);
    phone.act(&Action::Arriving(None, Arrive::Open));
    assert_eq!(view(&mut phone.client).shape.title, TITLE);
    phone.call(|client, now| client.tapped_push("ridge", None, now));
    assert_ne!(view(&mut phone.client).shape.title, TITLE);
    // They only looked at the list, so all of it is still there.
    assert_eq!(left.count(), 4);
}

#[test]
fn the_choices_of_1x_count_and_stay_until_everyone_has_them() {
    let text = r#"{"format": "aulora-choices-handoff", "version": 1, "voice": {"joinMuted": true},
        "sounds": {"enabled": true, "volume": 0.3, "events": {"message": false}}}"#;
    let mut phone = Phone::new();
    phone.client.use_notices(None, 0);
    let mut is_done = false;
    phone.call(|client, now| {
        let (out, done) = client.choices_from_1x(Some(text), now);
        is_done = done;
        out
    });
    let sounds = phone.client.notice_settings().unwrap().sounds;
    assert!(!sounds.message && sounds.mention && sounds.volume == 30);
    assert!(phone.client.call_settings().join_muted);
    // The app can end before any of that is on its disk.
    assert!(!is_done);

    // Another start. Either of the two can be missing there, and then it takes its part again.
    let mut alerts = phone.client.alerts().into_iter().rev();
    let sounds = alerts.find_map(|alert| match alert {
        Alert::Keep(text) => Some(text),
        _ => None,
    });
    let mut hints = phone.client.hints().into_iter().rev();
    let calls = hints.find_map(|hint| match hint {
        Hint::KeepCalls(text) => Some(text),
        _ => None,
    });
    assert!(sounds.is_some() && calls.is_some());
    for (has_sounds, has_calls) in [(true, false), (false, true), (true, true)] {
        let mut phone = Phone::new();
        phone
            .client
            .use_notices(sounds.as_deref().filter(|_| has_sounds), 0);
        phone
            .client
            .use_call_settings(calls.as_deref().filter(|_| has_calls));
        let mut is_done = false;
        phone.call(|client, now| {
            let (out, done) = client.choices_from_1x(Some(text), now);
            is_done = done;
            out
        });
        assert_eq!(is_done, has_sounds && has_calls);
        let sounds = phone.client.notice_settings().unwrap().sounds;
        assert!(!sounds.message && phone.client.call_settings().join_muted);
    }
}

#[test]
fn a_workspace_that_this_version_cannot_open_is_not_lost_without_a_word() {
    let left = Left::new("elsewhere");
    let profiles = json!({"format": "aulora-profile-handoff", "version": 1,
        "activeAddress": null, "profiles": [
            {"address": "https://tiles.example.com", "name": "Acme"},
            {"address": "https://tiles.example.com/team", "name": "Boats"}]});
    let file = left.0.join("theirs/migration/v1/profiles.json");
    std::fs::write(file, profiles.to_string()).unwrap();
    let (mut client, _) = started(Ok(Saved::default()));
    client.found_past(left.open(), NOW);
    assert!(text(&mut client).contains("Boats was at https://tiles.example.com/team."));
    let buttons = labels(&mut client);
    assert!(buttons.contains(&"Acme (tiles.example.com)".to_owned()));
    assert!(!buttons.iter().any(|label| label.contains("Boats")));
}
