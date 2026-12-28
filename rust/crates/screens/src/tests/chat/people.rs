//! People on the phone, from a tap to the server and back. The server says what the test wants.

use aulora_api::people::Status;

use super::*;
use crate::{
    paper::{Paper, Typing},
    people::{Act, Pane as Of, Text},
};

const SECTIONS: &str = "/v2/query/people.sections";
const DIRECTORY: &str = "/v2/query/people.directory";
const PROFILE: &str = "/v2/query/people.profile";
const NOTE: &str = "/v2/query/people.note";
const STATUS: &str = "/v2/query/people.status";
const BANS: &str = "/v2/query/access.bans";

fn theo() -> Value {
    person("theo", "Theo Park", None)
}

impl Phone {
    /// Mira's rights in the workspace from now on, with these channels.
    pub(super) fn may(&mut self, list: &[Permission], channels: &[Value]) {
        let mut access = access(channels, false);
        access["me"]["permissions"] = json!(Permissions::of(list));
        access["me"]["roles"] = json!(["lead"]);
        let role = |id: &str, position: i32| {
            json!({"id": id, "name": id, "color": null, "position": position,
                "permissions": "0", "hoisted": false, "mentionable": false})
        };
        let roles = json!([role("lead", 2), role("guest", 1), role("everyone", 0)]);
        self.tell("workspace", "roles", roles);
        self.tell("workspace", "access", access);
    }

    /// Something happened, on any stream.
    pub(super) fn tell(&mut self, stream: &str, kind: &str, data: Value) {
        let seq = self.seqs.entry(stream.to_owned()).or_insert(1);
        *seq += 1;
        let seq = *seq;
        self.hear(Server::Event {
            stream: stream.into(),
            seq,
            kind: kind.into(),
            data: Some(data),
        });
    }

    fn people(&mut self, pane: Of) {
        self.act(&Action::People(self.account, Act::Open(pane)));
    }

    pub(super) fn put(&mut self, paper: &Paper, field: usize, text: &str) {
        let account = self.account;
        let end = text.encode_utf16().count();
        let typing = Typing {
            text: text.into(),
            chosen: end..end,
            is_composing: false,
        };
        self.call(|client, now| client.wrote_page((account, paper, field), typing, now));
    }

    pub(super) fn sheet(&self, paper: &Paper) -> crate::paper::Page {
        self.client.page(self.account, paper, self.now()).unwrap()
    }

    /// Presses a button below the fields.
    pub(super) fn button(&mut self, paper: &Paper, label: &str) {
        let buttons = self.sheet(paper).buttons;
        let found = buttons.iter().find(|button| button.label == label);
        let found = found.unwrap_or_else(|| panic!("no {label} in {buttons:?}"));
        self.act(&found.action.clone());
    }

    /// The arguments of the last command of this kind.
    pub(super) fn args(&mut self, name: &str) -> Value {
        let call = self.left(name).pop();
        call.unwrap_or_else(|| panic!("{name} wasn't sent"))["args"].clone()
    }

    pub(super) fn finish(&mut self, name: &str, output: Value) {
        let call = self.left(name).pop().unwrap();
        self.done(&call, output);
    }

    /// At the profile of Theo.
    fn at_theo(&mut self) {
        self.people(Of::Person(id("theo")));
        let profile = json!({"person": theo(), "bio": "Knows the huts", "lastOnlineAt": null});
        assert!(self.answer(PROFILE, profile));
        self.pass(100);
        self.answer("/v2/query/people.by_id", json!([theo()]));
    }
}

#[test]
fn the_members_stand_in_sections_and_lead_to_their_profiles() {
    let mut phone = Phone::new();
    phone.press("Members");
    assert_eq!(status(&mut phone.client), "Loading…");
    let counts = json!([
        {"section": {"type": "online"}, "count": 1},
        {"section": {"type": "offline"}, "count": 1},
    ]);
    phone.answer(SECTIONS, counts);
    // One page for each section, one after the other.
    let page = |person: Value| json!({"items": [person], "next": null});
    let mut ana = person("ana", "Ana", None);
    ana["presence"]["status"] = "offline".into();
    let is_one = |one: &Do| matches!(one, Do::Send { ask, .. } if ask.path == DIRECTORY);
    for found in [theo(), ana] {
        let at = phone.out.iter().position(is_one).unwrap();
        let Do::Send { ticket, .. } = phone.out.remove(at) else {
            panic!("not a request")
        };
        let event = super::super::reply(ticket, 200, page(found));
        phone.call(|client, now| client.handle(event, now));
    }
    assert_eq!(
        titles(&mut phone.client),
        ["Here now, 1", "Theo Park", "Offline, 1", "Ana"]
    );
    let row = phone.row("Theo Park");
    assert_eq!(row.face.as_ref().unwrap().status, Some(Status::Online));
    assert_eq!(row.spoken().matches("nline").count(), 1);
    phone.press("Theo Park");
    assert_eq!(phone.title(), "Theo Park");
}

#[test]
fn a_conversation_leads_to_its_own_members() {
    const MEMBERS: &str = "/v2/query/access.channel_members";
    const BY_ID: &str = "/v2/query/people.by_id";
    let mut phone = Phone::new();
    let mut huts = channel("huts", "text", 1);
    huts["private"] = true.into();
    phone.may(&[], &[channel("general", "text", 0), huts]);
    let account = phone.account;
    phone.client.hints();
    phone.act(&Action::OpenMembers(account, id("huts")));
    assert_eq!(phone.client.hints(), [Hint::Tick]);
    assert_eq!(phone.title(), "Members");
    assert_eq!(status(&mut phone.client), "Loading…");
    assert_eq!(phone.body(MEMBERS)["channel"], "huts");
    let next = json!({"at": 5, "id": "theo"});
    phone.answer(MEMBERS, json!({"items": ["theo", "mira"], "next": next}));
    // Their names are here before anyone knows whether they are.
    assert_eq!(phone.row("Show more").detail, "");
    phone.press("Show more");
    assert_eq!(phone.body(MEMBERS)["before"], next);
    // One of them came again meanwhile.
    phone.answer(MEMBERS, json!({"items": ["theo", "ana"], "next": null}));
    phone.pass(100);
    let mut ana = person("ana", "Ana", None);
    ana["presence"]["status"] = "offline".into();
    let mira = person("mira", "Mira", None);
    assert!(phone.answer(BY_ID, json!([theo(), ana, mira])));
    let shown = titles(&mut phone.client);
    let wanted = [
        "Here now, 2",
        "Mira (you)",
        "Theo Park",
        "Offline, 1",
        "Ana",
    ];
    assert_eq!(shown, wanted);

    // A conversation knows its people, so nobody is asked.
    phone.act(&Action::Back);
    phone.out.clear();
    phone.tell("user:mira", "direct", direct("d1", &["mira", "theo"]));
    phone.act(&Action::OpenMembers(account, id("d1")));
    assert!(phone.body_of(MEMBERS).is_none());
    phone.pass(100);
    phone.answer(BY_ID, json!([theo()]));
    assert!(titles(&mut phone.client).contains(&"Theo Park".to_owned()));
    phone.act(&Action::Back);

    // Everybody can read in a public channel. Its menu leads there too, and is gone then.
    phone.act(&crate::channels::menu_of(account, &id("general")));
    phone.press("Members");
    assert!(phone.body_of(MEMBERS).is_none() && phone.body_of(SECTIONS).is_some());
    let open = phone.client.panes.open(&account);
    assert_eq!(open, [crate::Pane::People(Of::Members)]);
}

#[test]
fn someone_writes_to_a_person_from_their_profile() {
    let mut phone = Phone::new();
    phone.at_theo();
    let shown = titles(&mut phone.client);
    assert!(shown.contains(&"Private note".to_owned()));
    // Mira has no right to moderate anybody.
    assert!(!shown.contains(&"Moderation".to_owned()));
    phone.press("Message");
    let args = phone.args("access.open_direct");
    assert_eq!(args, json!({"users": ["theo"], "group": false}));
    assert!(view(&mut phone.client).busy);
    phone.finish("access.open_direct", json!("d1"));
    phone.tell("user:mira", "direct", direct("d1", &["mira", "theo"]));
    let room = view(&mut phone.client).shape.room.unwrap();
    assert_eq!(room.channel, id("d1"));
}

#[test]
fn a_group_is_chosen_by_name_and_stays_chosen() {
    let mut phone = Phone::new();
    phone.press("New conversation");
    let mut bot = person("bot", "Helper", None);
    bot["member"]["bot"] = true.into();
    let everybody = [
        theo(),
        person("ana", "Ana", None),
        person("mira", "Mira", None),
        bot,
    ];
    phone.answer(DIRECTORY, json!({"items": everybody, "next": null}));
    assert_eq!(titles(&mut phone.client), ["Theo Park", "Ana"]);
    assert!(view(&mut phone.client).shape.buttons.is_empty());
    phone.press("Ana");
    // The search finds somebody else, and Ana is still chosen.
    phone.call(|client, now| client.search("the", now));
    assert_eq!(phone.client.searched(), "the");
    phone.pass(300);
    assert_eq!(phone.body(DIRECTORY)["search"], "the");
    phone.answer(DIRECTORY, json!({"items": [theo()], "next": null}));
    assert_eq!(titles(&mut phone.client), ["Ana", "Theo Park"]);
    assert_eq!(phone.row("Ana").check, Some(true));
    phone.press("Theo Park");
    phone.press("Start a group of 3");
    let args = phone.args("access.open_direct");
    assert_eq!(args, json!({"users": ["ana", "theo"], "group": true}));
    // A refusal is said, and nobody has to choose again.
    phone.refuse("access.open_direct", Code::Denied);
    assert_eq!(status(&mut phone.client), "Not like this.");
    assert_eq!(phone.row("Theo Park").check, Some(true));
}

#[test]
fn a_note_survives_the_end_of_the_app() {
    let paper = Paper::People(Text::Note(id("theo")));
    let mut phone = Phone::new();
    phone.people(Of::Note(id("theo")));
    phone.answer(NOTE, Value::Null);
    phone.put(&paper, 0, "Moves in May");
    phone.pass(400);
    let mut phone = phone.again();
    phone.people(Of::Note(id("theo")));
    phone.answer(NOTE, Value::Null);
    let field = phone.sheet(&paper).fields.remove(0);
    assert_eq!(field.fill.unwrap().text, "Moves in May");
    // Whoever leaves now reads first that it goes too.
    phone.act(&Action::OpenAccount(phone.account));
    let text = super::own::asks(&mut phone, "Sign out");
    assert!(
        text.starts_with("Whatever you haven’t sent or saved"),
        "{text}"
    );
    phone.act(&Action::Back);
    phone.button(&paper, "Save");
    assert_eq!(phone.args("people.write_note")["body"], "Moves in May");
    phone.finish("people.write_note", json!(1));
    assert!(status(&mut phone.client).contains("saved"));
    assert!(phone.sheet(&paper).buttons.is_empty());
}

#[test]
fn a_note_from_another_device_is_never_replaced_by_a_key() {
    let paper = Paper::People(Text::Note(id("theo")));
    let mut phone = Phone::new();
    phone.people(Of::Note(id("theo")));
    phone.answer(NOTE, Value::Null);
    phone.put(&paper, 0, "Moves in May");
    phone.pass(400);
    let mut phone = phone.again();
    phone.people(Of::Note(id("theo")));
    let other = json!({"about": "theo", "body": "Moves in June", "updatedAt": 5});
    phone.answer(NOTE, other);
    let page = phone.sheet(&paper);
    assert_eq!(page.fields[0].theirs.as_deref(), Some("Moves in June"));
    let labels: Vec<_> = page.buttons.iter().map(|one| one.label.as_str()).collect();
    assert_eq!(labels, ["Use mine", "Use the other one"]);
    assert!(page.buttons.iter().all(|button| !button.main));
}

#[test]
fn a_ban_asks_first_and_takes_the_reason_along() {
    let mut phone = Phone::new();
    phone.may(&[Permission::Ban], &[]);
    phone.at_theo();
    let shown = titles(&mut phone.client);
    assert!(shown.contains(&"Ban".to_owned()));
    assert!(!shown.contains(&"Remove from the workspace".to_owned()));
    phone.press("Ban");
    phone.put(&Paper::People(Text::Reason(id("theo"))), 0, " Spam ");
    phone.press("1 day");
    assert!(phone.left("access.ban").is_empty());
    assert_eq!(phone.title(), "Ban Theo Park?");
    phone.press("Ban");
    let args = phone.args("access.ban");
    assert_eq!(
        args,
        json!({"user": "theo", "reason": "Spam", "durationMs": 86_400_000})
    );
    // The profile below says what came of it.
    phone.refuse("access.ban", Code::Denied);
    assert_eq!(phone.title(), "Theo Park");
    assert_eq!(status(&mut phone.client), "Not like this.");
}

#[test]
fn a_right_that_is_gone_meanwhile_is_looked_at_again() {
    let mut phone = Phone::new();
    phone.may(&[Permission::Kick], &[]);
    phone.at_theo();
    phone.press("Remove from the workspace");
    phone.may(&[], &[]);
    phone.press("Remove");
    assert!(phone.left("access.kick").is_empty());
    assert!(status(&mut phone.client).contains("Remove people"));
}

#[test]
fn a_ban_is_lifted_after_a_question() {
    let mut phone = Phone::new();
    phone.may(&[Permission::Ban], &[]);
    phone.people(Of::Bans);
    let ban = json!({"user": "sam", "actor": "mira", "reason": "Spam", "at": 1, "expiresAt": null});
    phone.answer(BANS, json!({"items": [ban], "next": null}));
    phone.answer(
        "/v2/query/people.by_id",
        json!([person("sam", "Sam", None)]),
    );
    assert_eq!(
        phone.row("Sam").detail,
        "Spam · By You · Until someone lifts it"
    );
    phone.press("Sam");
    phone.press("Lift the ban");
    assert_eq!(phone.args("access.unban"), json!({"user": "sam"}));
}

#[test]
fn a_ban_of_a_deleted_account_can_be_lifted_too() {
    let mut phone = Phone::new();
    phone.may(&[Permission::Ban], &[]);
    phone.people(Of::Bans);
    let ban = json!({"user": "sam", "actor": "mira", "reason": null, "at": 1, "expiresAt": null,
        "deleted": true});
    phone.answer(BANS, json!({"items": [ban], "next": null}));
    phone.press("A deleted account");
    phone.press("Lift the ban");
    assert_eq!(phone.args("access.unban"), json!({"user": "sam"}));
}

#[test]
fn ones_own_status_is_chosen_and_its_words_can_end() {
    let mut phone = Phone::new();
    phone.people(Of::Status);
    let own = json!({"choice": "automatic", "presence": {"user": "mira", "status": "online",
        "text": {"text": "At lunch", "until": null}, "version": 1}});
    phone.answer(STATUS, own);
    assert_eq!(phone.row("Follow my devices").check, Some(true));
    phone.press("Do not disturb");
    assert_eq!(phone.args("people.set_status"), json!({"choice": "dnd"}));
    phone.press("How long they stay");
    phone.press("1 hour");
    let args = phone.args("people.set_status_text");
    assert_eq!(args["text"], "At lunch");
    assert_eq!(args["until"], NOW.unix + 3_600_000);
}

#[test]
fn an_invite_is_made_and_handed_to_another_app() {
    let mut phone = Phone::new();
    phone.may(&[Permission::CreateInvites], &[]);
    phone.people(Of::Invite);
    phone.press("For 7 days");
    let args = phone.args("access.create_invite");
    assert_eq!(args["expires"], json!({"type": "week"}));
    phone.finish("access.create_invite", json!("i1"));
    let link = phone.row("Share").detail;
    let code = args["code"].as_str().unwrap();
    assert_eq!(link, format!("https://chat.example.org/invite/{code}"));
    phone.press("Share");
    let hints = phone.client.hints();
    assert!(matches!(&hints[..], [Hint::Share(shared)] if shared.expose() == link));
}

#[test]
fn whoever_is_taken_out_sees_nobody_any_more() {
    let mut phone = Phone::new();
    phone.at_theo();
    let mut nobody = access(&[], false);
    nobody["me"] = Value::Null;
    phone.tell("workspace", "access", nobody);
    assert!(!format!("{:?}", view(&mut phone.client)).contains("Theo"));
    assert!(phone.client.panes.open(&phone.account).is_empty());
}

#[test]
fn whoever_wrote_something_gets_a_picture_and_a_color() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, user) = (phone.account, id("theo"));
    let before = phone.client.look_of(account, &user);
    let unknown = phone.client.face(account, &user).unwrap();
    assert_eq!((unknown.picture, unknown.status), (None, None));
    assert_eq!(phone.client.ink(account, &user), None);

    let role = |id: &str, position: i32, color: Value| {
        json!({"id": id, "name": id, "color": color, "position": position,
            "permissions": "0", "hoisted": false, "mentionable": false})
    };
    // The highest one has no color.
    let roles = json!([
        role("chief", 3, Value::Null),
        role("lead", 2, json!("#ffff00")),
        role("guest", 1, json!("#0000ff")),
    ]);
    phone.tell("workspace", "roles", roles);
    let mut theo = theo();
    theo["avatar"] = "file1".into();
    theo["member"]["roles"] = json!(["guest", "chief", "lead"]);
    phone.pass(100);
    assert!(phone.answer("/v2/query/people.by_id", json!([theo])));
    let face = phone.client.face(account, &user).unwrap();
    assert_eq!(face.picture, Some((account, id("file1"))));
    assert_eq!(face.status, Some(Status::Online));
    // Yellow can't be read on a light page, so names get a darker one there.
    let ink = phone.client.ink(account, &user).unwrap();
    assert_eq!(ink.dark.as_deref(), Some("#ffff00"));
    let light = aulora_people::colors::parse(&ink.light.unwrap()).unwrap();
    for page in crate::channels::backgrounds(aulora_tokens::Scheme::Light) {
        assert!(aulora_people::colors::is_readable(light, page));
    }
    assert_ne!(phone.client.look_of(account, &user), before);
}

#[test]
fn whoever_comes_back_to_a_conversation_sees_its_people_again() {
    const BY_ID: &str = "/v2/query/people.by_id";
    let mut phone = Phone::with(vec![message(1, "theo")]);
    let (account, user) = (phone.account, id("theo"));
    let mut theo = theo();
    theo["avatar"] = "file1".into();
    let picture = |phone: &Phone| phone.client.face(account, &user).unwrap().picture;
    phone.pass(100);
    phone.answer(BY_ID, json!([theo]));
    assert_eq!(picture(&phone), Some((account, id("file1"))));

    let mut nobody = access(&[], false);
    nobody["me"] = Value::Null;
    phone.tell("workspace", "access", nobody);
    assert_eq!(picture(&phone), None);

    let mut general = channel("general", "text", 0);
    general["permissions"] = json!(Permissions::ALL);
    phone.tell("user:mira", "access", access(&[general], false));
    phone.pass(100);
    phone.answer(BY_ID, json!([theo]));
    assert_eq!(picture(&phone), Some((account, id("file1"))));
}
