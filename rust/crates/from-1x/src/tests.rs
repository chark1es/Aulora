use super::*;
use serde_json::{Value, json};

/// A folder for one test.
struct Room(PathBuf);

impl Room {
    fn new(test: &str) -> Self {
        let name = format!("aulora-from-1x-{test}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("theirs/migration/v1")).unwrap();
        Self(path)
    }

    fn leave(&self, name: &str, text: impl AsRef<[u8]>) {
        fs::write(self.0.join("theirs/migration/v1").join(name), text).unwrap();
    }

    fn open(&self) -> Past {
        let places = Places {
            data: Some(self.0.join("theirs")),
            web: Some(self.0.join("web")),
        };
        Past::open(&self.0.join("ours"), &places).unwrap()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn list() -> Value {
    json!({"format": "aulora-profile-handoff", "version": 1,
        "activeAddress": "https://b.example.com", "profiles": [
            {"address": "https://a.example.com", "name": "Acme"},
            {"address": "https://b.example.com", "name": " "},
            {"address": "https://a.example.com", "name": "Twice"},
            {"address": "javascript:alert(1)", "name": "Not an address"},
            "nothing"]})
}

fn item(id: &str, state: &str, text: &str) -> Value {
    json!({"id": id, "state": state, "text": text, "channelId": "c1", "threadRootId": null,
        "replyToId": null, "createdAt": 1_700_000_000_000_i64, "failureReason": null,
        "attachments": []})
}

fn snapshot(accounts: Value) -> String {
    json!({"format": "aulora-recovery-snapshot", "version": 1, "accounts": accounts}).to_string()
}

fn names(past: &Past) -> Vec<&str> {
    past.workspaces().iter().map(|one| &*one.name).collect()
}

fn texts<'a>(work: impl Iterator<Item = &'a Work>) -> Vec<&'a str> {
    work.map(|one| &*one.text).collect()
}

fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

#[test]
fn the_workspaces_are_read_once() {
    let room = Room::new("list");
    room.leave("profiles.json", list().to_string());
    let mut past = room.open();
    assert_eq!(names(&past), ["https://b.example.com", "Acme"]);
    assert!(!past.is_unlisted());
    assert!(past.arrived("https://b.example.com").unwrap());
    assert!(!past.arrived("https://c.example.com").unwrap());
    // Whatever 1.x writes later is its own.
    room.leave("profiles.json", list().to_string());
    assert_eq!(names(&room.open()), ["Acme"]);
}

#[test]
fn no_workspace_is_lost_without_a_word() {
    let room = Room::new("elsewhere");
    let address = |address: &str, name: &str| json!({"address": address, "name": name});
    let mut some = list();
    some["activeAddress"] = json!("https://a.example.com/two");
    some["profiles"] = json!([
        address("https://a.example.com/one", "One"),
        address("https://a.example.com/two", "Two"),
        address("https://a.example.com/two", "Twice"),
        address("https://a.example.com", "Three"),
        address("http://192.168.1.5:8080", ""),
        address("http://localhost:8080", "Here")
    ]);
    room.leave("profiles.json", some.to_string());
    let mut past = room.open();
    assert_eq!(names(&past), ["Three", "Here"]);
    let words = |past: &Past| -> Vec<String> {
        let all = past.elsewhere().iter();
        all.map(Elsewhere::words).collect()
    };
    let all = words(&past);
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(all[0].starts_with("One was at https://a.example.com/one. The new servers have no"));
    assert!(all[1].starts_with("Two was at https://a.example.com/two."));
    assert!(all[2].starts_with("A workspace was at http://192.168.1.5:8080. This app connects"));
    // The same host is another workspace, and the next start still knows of them.
    past.arrived("https://a.example.com").unwrap();
    assert_eq!(words(&room.open()), all);
    assert!(!past.is_unlisted());
}

#[test]
fn unsent_messages_come_back_for_whoever_wrote_them() {
    let room = Room::new("work");
    let mut reply = item("q2", "uncertain", "Tiles");
    reply["threadRootId"] = json!("m1");
    reply["attachments"] = json!([{"fileId": "f", "name": "plan.pdf", "mime": "", "size": 1}]);
    let mut refused = item("q3", "rejected", "");
    refused["failureReason"] = json!("Too long.");
    refused["attachments"] = reply["attachments"].clone();
    let old =
        json!({"server": null, "userId": null, "items": [item("draft:legacy", "draft", "Old")]});
    let text = snapshot(json!([
        {"server": "https://api.example.com", "userId": "mira",
            "items": [item("draft:c1", "draft", "Slate"), reply, refused, item("q4", "draft", " ")]},
        {"server": "https://api.example.org", "userId": "theo", "items": [item("q1", "later", "Nails")]},
        old]));
    room.leave("recovery.json", &text);
    let mut past = room.open();
    // Without anybody signed in all of it is there, to copy.
    assert_eq!(texts(past.work()), ["Slate", "Tiles", "", "Nails", "Old"]);
    assert_eq!(texts(past.work_of(&id("mira"))), ["Slate", "Tiles", ""]);
    // Nobody gets what has no name on it.
    assert_eq!(texts(past.unowned()), ["Old"]);
    let all: Vec<Work> = past.work().cloned().collect();
    assert_eq!(
        (all[1].state, all[3].state),
        (State::Uncertain, State::Uncertain)
    );
    assert_eq!(
        (&all[1].channel, &all[1].thread),
        (&Some(id("c1")), &Some(id("m1")))
    );
    assert_eq!(all[1].for_copying(), "Tiles\n\nFiles: plan.pdf");
    assert_eq!(all[2].for_copying(), "Files: plan.pdf");
    assert_eq!(all[2].reason.as_deref(), Some("Too long."));
    assert_eq!(
        (all[0].host(), all[4].host()),
        (Some("api.example.com"), None)
    );
    // Nobody left a list, so somebody has to know the address.
    assert!(past.is_unlisted());

    past.done(&all[0].key).unwrap();
    let past = room.open();
    assert_eq!(texts(past.work_of(&id("mira"))), ["Tiles", ""]);
    // Ours names no word of it, and theirs is as it was.
    let ours = fs::read_to_string(room.0.join("ours").join(FILE)).unwrap();
    assert!(!ours.contains("Slate") && !ours.contains("mira"), "{ours}");
    let theirs = room.0.join("theirs/migration/v1/recovery.json");
    assert_eq!(fs::read_to_string(theirs).unwrap(), text);
    // Somebody went back and wrote something else there.
    let changed = text.replace("Slate", "Slate and nails");
    room.leave("recovery.json", changed);
    assert_eq!(texts(room.open().work())[0], "Slate and nails");
}

#[test]
fn damage_costs_only_itself() {
    let room = Room::new("damage");
    let whole = snapshot(json!([{"server": 7, "userId": ["x"], "items": [
        null, {"state": "draft"}, {"text": "no state"}, item("q", "draft", "Slate")]}, 5]));
    room.leave("recovery.json", &whole);
    let past = room.open();
    assert_eq!(texts(past.work()), ["Slate"]);
    assert!(past.work().all(|work| work.user.is_none()) && !past.is_unreadable());

    // Cut off at any place, it is unreadable and nothing else happens.
    for end in 0..whole.len() {
        room.leave("recovery.json", &whole[..end]);
        assert!(room.open().is_unreadable(), "{end}");
    }
    room.leave("recovery.json.new", &whole);
    assert_eq!(texts(room.open().work()), ["Slate"]);
    // One from later than this version.
    let _ = fs::remove_file(room.0.join("theirs/migration/v1/recovery.json.new"));
    room.leave(
        "recovery.json",
        whole.replace("\"version\":1", "\"version\":2"),
    );
    assert!(room.open().is_unreadable());
}

#[test]
fn an_older_app_without_files_is_noticed() {
    let room = Room::new("older");
    let past = room.open();
    assert!(!past.is_unlisted() && past.workspaces().is_empty());
    assert_eq!(past.work().count(), 0);
    let _ = fs::remove_dir_all(room.0.join("ours"));
    fs::create_dir_all(room.0.join("web")).unwrap();
    let mut past = room.open();
    assert!(past.is_unlisted() && past.is_older());
    // Nobody is told for ever.
    past.arrived("https://a.example.com").unwrap();
    assert!(!past.is_older() && !room.open().is_older());
    let _ = fs::remove_dir_all(room.0.join("ours"));
    // 1.9.2 has been here since, so whatever was unsent is in its file.
    room.leave("recovery.json", snapshot(json!([])));
    assert!(room.open().is_unlisted() && !room.open().is_older());
    fs::remove_file(room.0.join("theirs/migration/v1/recovery.json")).unwrap();
    // Somebody went back, and 1.x was updated there. Its first list was cut off.
    room.leave("profiles.json", "{");
    assert!(room.open().is_unlisted());
    room.leave("profiles.json", list().to_string());
    let past = room.open();
    assert_eq!(names(&past), ["https://b.example.com", "Acme"]);
    assert!(!past.is_unlisted());
    // A list that can't be read says that 1.x was here, too.
    let _ = fs::remove_dir_all(room.0.join("ours"));
    let _ = fs::remove_dir_all(room.0.join("web"));
    room.leave("profiles.json", "{");
    let mut past = room.open();
    assert!(past.is_unlisted());
    past.arrived("https://a.example.com").unwrap();
    assert!(!room.open().is_unlisted());
    // An empty list says that there was nothing.
    let _ = fs::remove_dir_all(room.0.join("ours"));
    let mut none = list();
    none["profiles"] = json!([]);
    room.leave("profiles.json", none.to_string());
    assert!(!room.open().is_unlisted());
}

#[test]
fn what_somebody_chose_is_offered_once() {
    let room = Room::new("choices");
    assert_eq!(room.open().theme(), None, "an older 1.x wrote no such file");
    // The full example that the tests of 1.x compare with has the same form.
    let mut chose = json!({"format": "aulora-choices-handoff", "version": 1, "theme": "light",
        "messageAlignment": "right",
        "voice": {"inputVolume": 1.4, "pushToTalk": true, "videoResolution": "1080p"},
        "sounds": {"enabled": true, "volume": 0.5,
            "events": {"message": true, "call-ring": false, "odd": "yes"}}});
    room.leave("choices.json", chose.to_string());
    let mut past = room.open();
    assert_eq!(past.theme(), Some(Theme::Light));
    let voice: Value = serde_json::from_str(past.voice().unwrap()).unwrap();
    assert_eq!(voice, chose["voice"]);
    assert_eq!(past.sounds(), Some(&chose["sounds"]));
    // Taken over, one part is over, and the others wait for whoever has them.
    past.chosen(Part::Theme).unwrap();
    let mut past = room.open();
    assert!(past.theme().is_none() && past.voice().is_some() && past.sounds().is_some());
    past.chosen(Part::Voice).unwrap();
    past.chosen(Part::Sounds).unwrap();
    let past = room.open();
    assert!(past.voice().is_none() && past.sounds().is_none());

    // What nobody changed is null, and what makes no sense counts as that.
    let _ = fs::remove_dir_all(room.0.join("ours"));
    chose["theme"] = json!("purple");
    chose["voice"] = Value::Null;
    chose["sounds"] = Value::Null;
    room.leave("choices.json", chose.to_string());
    let past = room.open();
    assert!(past.theme().is_none() && past.voice().is_none());
    assert!(past.sounds().is_none());
    chose["sounds"] = json!("loud");
    room.leave("choices.json", chose.to_string());
    assert!(room.open().sounds().is_none());
    room.leave("choices.json", "{");
    assert!(room.open().sounds().is_none() && !room.open().is_unreadable());
    // Somebody can have hidden their room, and that must not be taken for nothing.
    assert_eq!(room.open().voice(), Some(""));
    room.leave("choices.json", [0xff, 0xfe, 0x00]);
    assert_eq!(room.open().voice(), Some(""));
    room.leave(
        "choices.json",
        r#"{"format": "aulora-choices-handoff", "version": 2, "voice": null}"#,
    );
    assert_eq!(room.open().voice(), Some(""));
    room.leave(
        "choices.json",
        r#"{"format": "aulora-choices-handoff", "version": 1}"#,
    );
    assert_eq!(room.open().voice(), Some(""), "1.x always says it");
    chose["voice"] = json!("quiet");
    room.leave("choices.json", chose.to_string());
    assert_eq!(room.open().voice(), Some(""));
    let mut past = room.open();
    past.chosen(Part::Voice).unwrap();
    assert_eq!(room.open().voice(), None, "it is asked once");
}
