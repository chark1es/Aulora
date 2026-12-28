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

    fn places(&self) -> Places {
        Places {
            data: Some(self.0.join("theirs")),
            web: Some(self.0.join(places::ID)),
            cache: Some(self.0.join("Caches").join(places::ID)),
        }
    }

    fn open(&self) -> Past {
        Past::open(&self.0.join("ours"), &self.places()).unwrap()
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
    fs::create_dir_all(room.0.join(places::ID)).unwrap();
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
    let _ = fs::remove_dir_all(room.0.join(places::ID));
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
    assert!(!room.open().was_blurred());
    // This is about something that stayed there, so it holds after that too.
    for (effect, blurred) in [("blur", true), ("image", false), ("none", false)] {
        chose["voice"] = json!({"backgroundEffect": effect});
        room.leave("choices.json", chose.to_string());
        assert_eq!(room.open().was_blurred(), blurred, "{effect}");
    }
}

/// Where 1.x's web view keeps everything, with something in it.
fn fill_stores(room: &Room) -> Vec<PathBuf> {
    let stores = room.places().stores().into_iter();
    let stores: Vec<_> = stores.map(|one| one.path).collect();
    for store in &stores {
        fs::create_dir_all(store).unwrap();
        fs::write(store.join("messages"), "Slate").unwrap();
    }
    stores
}

fn theirs(room: &Room, name: &str) -> Value {
    let path = room.0.join("theirs/migration/v1").join(name);
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Mira and Theo used 1.x here, each in a workspace of their own, and somebody whose name it
/// didn't know.
fn two_people(room: &Room) {
    let mut list = list();
    list["profiles"].as_array_mut().unwrap().truncate(2);
    room.leave("profiles.json", list.to_string());
    let account = |user: Value, text: &str| {
        json!({"server": "https://api.example.com", "userId": user,
            "items": [item("draft:c1", "draft", text)]})
    };
    let accounts = [
        account(json!("mira"), "Slate"),
        account(json!("theo"), "Nails"),
        account(Value::Null, "Old"),
    ];
    room.leave("recovery.json", snapshot(json!(accounts)));
}

#[test]
fn a_deleted_account_goes_and_nobody_else_loses_anything() {
    let room = Room::new("gone");
    two_people(&room);
    // 1.x crashed while it wrote this.
    room.leave("recovery.json.new", "{\"accounts\": [\"Slate");
    let stores = fill_stores(&room);
    let mut past = room.open();
    let before = theirs(&room, "recovery.json");
    let how = past.forget(&id("mira"), "https://b.example.com", false);
    // Both have something in the one store, so it stays, and somebody hears that.
    assert_eq!(how.unwrap(), Removal::Shared);
    assert!(Removal::Shared.words().is_some());
    assert!(stores.iter().all(|store| store.join("messages").exists()));
    for past in [&past, &room.open()] {
        assert_eq!(texts(past.work()), ["Nails", "Old"]);
        assert_eq!(names(past), ["Acme"]);
    }
    let after = theirs(&room, "recovery.json");
    assert_eq!(after["accounts"][0], before["accounts"][1]);
    assert_eq!(after["accounts"][1], before["accounts"][2]);
    assert_eq!(after["accounts"].as_array().unwrap().len(), 2);
    let list = theirs(&room, "profiles.json");
    assert_eq!(list["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(list["profiles"][0]["name"], "Acme");
    assert_eq!(list["activeAddress"], Value::Null);
    let files = fs::read_dir(room.0.join("theirs/migration/v1")).unwrap();
    assert_eq!(files.count(), 2, "nothing unfinished is left");
    let ours = fs::read_to_string(room.0.join("ours").join(FILE)).unwrap();
    assert!(
        !ours.contains("mira") && !ours.contains("b.example"),
        "{ours}"
    );

    // Somebody opened 1.x again, which still has it all. It isn't offered, and goes again.
    two_people(&room);
    let mut past = room.open();
    assert_eq!(texts(past.work()), ["Nails", "Old"]);
    past.forget_again(false).unwrap();
    assert_eq!(theirs(&room, "recovery.json"), after);
}

#[test]
fn a_workspace_on_the_same_host_stays_after_a_deletion() {
    let room = Room::new("gone-host");
    let mut some = list();
    some["profiles"] = json!([
        {"address": "https://a.example.com", "name": "Acme"},
        {"address": "https://a.example.com/two", "name": "Two"}]);
    room.leave("profiles.json", some.to_string());
    room.leave("recovery.json", snapshot(json!([])));
    let stores = fill_stores(&room);
    let how = room
        .open()
        .forget(&id("mira"), "https://a.example.com", false);
    assert_eq!(how.unwrap(), Removal::Shared);
    assert!(stores.iter().all(|store| store.join("messages").exists()));
    let list = theirs(&room, "profiles.json");
    assert_eq!(list["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(list["profiles"][0]["name"], "Two");
}

/// The desktop removes them away from its window, so both can happen at once.
#[test]
fn an_account_that_is_deleted_during_a_removal_is_still_to_do() {
    let room = Room::new("gone-twice");
    two_people(&room);
    let mut past = room.open();
    past.leave(&id("mira"), "https://b.example.com").unwrap();
    let first = past.leftovers().unwrap();
    past.leave(&id("theo"), "https://a.example.com").unwrap();
    assert_eq!(first.remove(true), Removal::Later, "it runs");
    let how = first.remove(false);
    past.removed(&first, how).unwrap();
    assert_eq!(texts(room.open().work()), ["Old"]);
    let accounts = theirs(&room, "recovery.json");
    assert_eq!(accounts["accounts"].as_array().unwrap().len(), 2);
    let rest = past.leftovers().unwrap();
    assert_ne!(rest, first);
    let how = rest.remove(false);
    past.removed(&rest, how).unwrap();
    let accounts = theirs(&room, "recovery.json");
    assert_eq!(accounts["accounts"].as_array().unwrap().len(), 1);
    assert!(room.open().leftovers().is_none());
}

#[test]
fn what_nobody_may_remove_is_named_with_its_place() {
    let room = Room::new("gone-where");
    let leave = |room: &Room| {
        let mut past = room.open();
        past.leave(&id("mira"), "https://b.example.com").unwrap();
        past.leftovers().unwrap()
    };
    let folder = room.0.join("theirs/migration");
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(leave(&room).where_they_are(), None, "nothing is there");
    fs::create_dir_all(folder.join("v1")).unwrap();
    two_people(&room);
    let stores = fill_stores(&room);
    let words = leave(&room).where_they_are().unwrap();
    let files = room.0.join("theirs");
    assert!(words.contains(&format!("{}: migration", files.display())));
    for store in stores {
        let folder = store.parent().unwrap().display().to_string();
        let name = store.file_name().unwrap().to_string_lossy();
        assert!(words.contains(&folder) && words.contains(&*name), "{words}");
    }
    // Once it is known that 1.x doesn't run, its own files have nothing of Mira any more. The
    // store stays, since others have used it too.
    let left = leave(&room);
    assert_eq!(
        theirs(&room, "recovery.json")["accounts"][0]["userId"],
        "mira"
    );
    let how = left.remove(false);
    assert_eq!(how, Removal::Shared);
    let words = left.words(how).unwrap();
    assert!(!words.contains("migration"), "{words}");
    for store in room.places().stores() {
        let folder = store.folder.display().to_string();
        let name = store.path.file_name().unwrap().to_string_lossy();
        assert!(words.contains(&folder) && words.contains(&*name), "{words}");
    }
    assert!(words.contains("What others kept with it"), "{words}");
    let later = Removal::Later;
    assert_eq!(left.words(later).as_deref(), later.words());
    assert_eq!(left.words(Removal::Done), None);
}

#[test]
fn the_store_of_the_earlier_app_goes_with_its_last_account() {
    let room = Room::new("gone-alone");
    let list = json!({"format": "aulora-profile-handoff", "version": 1, "activeAddress": null,
        "profiles": [{"address": "https://a.example.com", "name": "Acme"}]});
    let mira = json!([{"server": "https://api.example.com", "userId": "mira",
        "items": [item("q1", "draft", "Slate")]}]);
    room.leave("profiles.json", list.to_string());
    room.leave("recovery.json", snapshot(mira));
    let stores = fill_stores(&room);
    // On Linux other files of 1.x are in the same folder, and those of 2.0 can be.
    let own = ["migration", "2"].map(|name| room.0.join(places::ID).join(name));
    if cfg!(target_os = "linux") {
        own.iter().for_each(|own| fs::create_dir_all(own).unwrap());
    }
    let mut past = room.open();
    let how = past.forget(&id("mira"), "https://a.example.com", true);
    assert_eq!(how.unwrap(), Removal::Later, "it runs");
    assert_eq!(past.work().count(), 0);
    assert!(stores.iter().all(|store| store.exists()));
    // At the next start it doesn't. An earlier try came only half way.
    let left = stores[0].with_file_name(format!(
        "{}.gone",
        stores[0].file_name().unwrap().to_string_lossy()
    ));
    fs::create_dir_all(left.join("part")).unwrap();
    room.open().forget_again(false).unwrap();
    assert!(stores.iter().all(|store| !store.exists()) && !left.exists());
    assert!(room.0.join(places::ID).is_dir(), "only what is in it goes");
    assert!(
        own.iter()
            .all(|own| own.exists() == cfg!(target_os = "linux"))
    );
    assert!(
        room.open().kept.gone.is_empty(),
        "there is nothing left to do"
    );
}

/// 1.x's lists name nobody any more, so nothing else keeps the stores.
fn nobody_left(room: &Room) {
    let nobody = json!({"format": "aulora-profile-handoff", "version": 1, "activeAddress": null,
        "profiles": []});
    room.leave("profiles.json", nobody.to_string());
    room.leave("recovery.json", snapshot(json!([])));
}

/// The names come from the system's web view, and a used app can have more of them.
#[test]
fn a_name_that_nobody_knows_keeps_everything_in_its_place() {
    let room = Room::new("gone-unseen");
    nobody_left(&room);
    let stores = fill_stores(&room);
    let forget = || {
        let mut past = room.open();
        past.forget(&id("mira"), "https://a.example.com", false)
            .unwrap()
    };
    let web = room.0.join(places::ID);
    for name in ["serviceworkers", "cookies", "Storage 2"] {
        let unknown = web.join(name);
        fs::write(&unknown, "Slate").unwrap();
        assert_eq!(forget(), Removal::Shared, "{name}");
        assert!(unknown.exists() && stores.iter().all(|store| store.join("messages").exists()));
        fs::remove_file(&unknown).unwrap();
    }
    assert_eq!(forget(), Removal::Done);
    assert!(stores.iter().all(|store| !store.exists()) && web.is_dir());
    // It can be all that is there.
    fs::write(web.join("cookies"), "Slate").unwrap();
    assert_eq!(forget(), Removal::Shared);
    assert!(web.join("cookies").exists());
    // Whoever deleted the account hears of it by its name.
    let words = room.open().leftovers().unwrap().words(Removal::Shared);
    let place = format!("{}: cookies", web.display());
    assert!(words.unwrap().contains(&place));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_store_or_inside_one_leads_nowhere() {
    use std::os::unix::fs::symlink;
    let room = Room::new("gone-links");
    nobody_left(&room);
    let elsewhere = room.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("photo"), "Nails").unwrap();
    let stores = fill_stores(&room);
    let forget = || {
        let mut past = room.open();
        past.forget(&id("mira"), "https://a.example.com", false)
            .unwrap()
    };
    for store in &stores {
        fs::remove_dir_all(store).unwrap();
        symlink(&elsewhere, store).unwrap();
        assert_eq!(forget(), Removal::Shared, "{store:?}");
        assert!(store.is_symlink() && elsewhere.join("photo").exists());
        let mut others = stores.iter().filter(|other| *other != store);
        assert!(others.all(|other| other.join("messages").exists()));
        fs::remove_file(store).unwrap();
        fs::create_dir(store).unwrap();
        fs::write(store.join("messages"), "Slate").unwrap();
    }
    // The web view is free to have one of its own. It goes, and not what it leads to.
    for store in &stores {
        symlink(&elsewhere, store.join("more")).unwrap();
    }
    assert_eq!(forget(), Removal::Done);
    assert!(stores.iter().all(|store| !store.exists()));
    assert_eq!(
        fs::read_to_string(elsewhere.join("photo")).unwrap(),
        "Nails"
    );
}

#[test]
fn what_nobody_can_read_or_whoever_comes_back_loses_nothing() {
    let room = Room::new("gone-damaged");
    two_people(&room);
    let stores = fill_stores(&room);
    room.leave("recovery.json", "{\"accounts\": [");
    let mut past = room.open();
    let how = past.forget(&id("mira"), "https://b.example.com", false);
    assert_eq!(how.unwrap(), Removal::Later);
    assert!(stores.iter().all(|store| store.exists()));
    let path = room.0.join("theirs/migration/v1/recovery.json");
    assert_eq!(fs::read_to_string(path).unwrap(), "{\"accounts\": [");
    // The account is still there after all, and 1.x can be read again.
    room.open().returned(&id("mira")).unwrap();
    two_people(&room);
    let mut past = room.open();
    past.forget_again(false).unwrap();
    assert_eq!(texts(past.work_of(&id("mira"))), ["Slate"]);
}

/// Somebody can keep these folders elsewhere and link to them. That isn't ours to remove.
#[cfg(unix)]
#[test]
fn a_link_is_neither_followed_nor_removed() {
    let room = Room::new("gone-link");
    let elsewhere = room.0.join("elsewhere");
    fs::create_dir_all(elsewhere.join("store")).unwrap();
    let web = room.0.join(places::ID);
    std::os::unix::fs::symlink(&elsewhere, &web).unwrap();
    let gone = [Gone::new("mira", "https://a.example.com")];
    nobody_left(&room);
    let files = room.0.join("theirs/migration/v1");
    for path in [web.clone(), web.join("store")] {
        let folder = web.clone();
        let store = Store {
            folder,
            path,
            beside: None,
        };
        assert_eq!(remove(&gone, Some(&files), &[store]), Removal::Shared);
        assert!(web.is_symlink() && elsewhere.join("store").is_dir());
    }
    // A folder of another name isn't theirs either.
    let store = Store {
        folder: elsewhere.clone(),
        path: elsewhere.join("store"),
        beside: None,
    };
    assert_eq!(remove(&gone, Some(&files), &[store]), Removal::Shared);
    assert!(elsewhere.join("store").is_dir());
}
