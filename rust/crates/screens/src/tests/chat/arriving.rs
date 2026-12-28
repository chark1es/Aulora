//! What 1.x has left, and links that open the app.

use std::path::PathBuf;

use aulora_api::chat::Located;
use aulora_from_1x::{Past, Places};

use super::*;
use crate::arriving::{Does as Arrive, TITLE};

/// What 1.x left, in a folder for one test.
struct Left(PathBuf);

impl Left {
    fn new(test: &str) -> Self {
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

    fn open(&self) -> Past {
        let places = Places {
            data: Some(self.0.join("theirs")),
            web: None,
        };
        Past::open(&self.0.join("ours"), &places).unwrap()
    }

    /// How many messages would be there after a restart.
    fn count(&self) -> usize {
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
    fn tap(&mut self, name: &str) {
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
    assert!(list.rows[0].detail.contains("never sends it"));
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
    phone.tap(&messages);
    assert!(!titles(&mut phone.client).contains(&"Not for Mira".to_owned()));
    phone.tap("Tiles");
    assert!(text(&mut phone.client).contains("general"));
    phone.tap("Put into the conversation");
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
    phone.tap(TITLE);
    phone.tap("Tiles");
    phone.tap("Put into the conversation");
    let fill = phone.board().field.fill;
    assert_eq!(fill.as_deref(), Some("Tiles at noon"));
    assert_eq!(left.count(), 4);
}

#[test]
fn a_conversation_that_is_gone_says_so_and_loses_nothing() {
    let left = Left::new("gone");
    let mut phone = Phone::with_past(&left);
    phone.tap(TITLE);
    phone.tap("Slate.");
    phone.tap("Put into the conversation");
    assert!(status(&mut phone.client).contains("can’t write in this conversation"));
    assert_eq!(left.count(), 4);
    phone.tap("Copy");
    assert_eq!(status(&mut phone.client), "Copied.");
}

#[test]
fn the_draft_of_a_reply_finds_its_thread() {
    let left = Left::new("thread");
    let mut phone = Phone::with_past(&left);
    let open = |phone: &mut Phone| {
        phone.out.clear();
        phone.tap(TITLE);
        phone.tap("At the");
        phone.tap("Put into the conversation");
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
    // The field is built again, or what is in it wouldn't be seen.
    assert_ne!(view(&mut client).shape, before);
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
    assert_ne!(view(&mut client).shape, before);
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
