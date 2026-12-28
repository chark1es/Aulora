use super::*;
use aulora_from_1x::Removal;
use rusqlite::Connection;
use serde_json::{Value, json};

/// A phone for one test.
struct Phone(PathBuf);

impl Phone {
    fn new(test: &str) -> Self {
        let name = format!("aulora-1x-phone-{test}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn ours(&self) -> PathBuf {
        self.0.join("ours")
    }

    fn hand_over(&self, store: &Store) -> io::Result<Found> {
        hand_over(store, &self.0.join("theirs"), &self.ours())
    }

    /// What 1.9.2 writes by itself.
    fn leave(&self, name: &str, text: &str) {
        let folder = self.0.join("theirs/migration/v1");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), text).unwrap();
    }

    /// As 1.x leaves it on Android. The connection is 1.x while it still runs.
    fn android(&self, entries: &[(&str, &str)]) -> (Store, Connection) {
        let folder = self.0.join("databases");
        fs::create_dir_all(&folder).unwrap();
        let store = Connection::open(folder.join("RKStorage")).unwrap();
        store
            .execute_batch(
                "CREATE TABLE catalystLocalStorage (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            )
            .unwrap();
        for (key, value) in entries {
            store
                .execute(
                    "INSERT INTO catalystLocalStorage VALUES (?1, ?2)",
                    [key, value],
                )
                .unwrap();
        }
        (Store::of_android(&folder), store)
    }

    fn iphone(&self, entries: &[(&str, &str)]) -> Store {
        let folder = self.0.join("support/RCTAsyncLocalStorage_V1");
        fs::create_dir_all(&folder).unwrap();
        let mut manifest = serde_json::Map::new();
        for (key, value) in entries {
            let kept = if value.encode_utf16().count() > 1024 {
                fs::write(folder.join(iphone::name(key)), value).unwrap();
                Value::Null
            } else {
                Value::from(*value)
            };
            manifest.insert((*key).to_owned(), kept);
        }
        fs::write(
            folder.join("manifest.json"),
            Value::from(manifest).to_string(),
        )
        .unwrap();
        Store::of_iphone(&self.0.join("support"))
    }

    fn file(&self, name: &str) -> Value {
        let text = fs::read_to_string(self.ours().join("migration/v1").join(name)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// Whether any file on it has these words.
    fn has(&self, words: &str) -> bool {
        fn look(folder: &Path, words: &[u8]) -> bool {
            fs::read_dir(folder).unwrap().any(|entry| {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    return look(&path, words);
                }
                let bytes = fs::read(path).unwrap();
                bytes.windows(words.len()).any(|some| some == words)
            })
        }
        look(&self.0, words.as_bytes())
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const TOKEN: &str = "made-up-token";

/// What someone has in 1.9.1, with a value that needs a file of its own on an iPhone.
fn everything() -> Vec<(String, String)> {
    let long = "Slate and nails. ".repeat(200_000);
    let profiles = json!([
        {"id": "p1", "baseUrl": "https://a.example.com", "name": "Acme"},
        {"id": "p2", "baseUrl": "https://b.example.com", "name": "Boats"},
        {"id": "p3", "name": "No address"}, 7]);
    let outbox = json!([
        {"id": "q1", "channelId": "c1", "text": long, "mentionUserIds": [], "createdAt": 1_700_000_000_000_i64,
            "attempts": 0, "nextAttemptAt": 0, "status": "pending", "threadRootId": "m1",
            "attachments": [{"fileId": "f1", "name": "plan.pdf", "mime": "application/pdf", "size": 7}, {"name": "x"}]},
        {"id": "q2", "channelId": "c1", "text": "Too long", "attempts": 1, "status": "failed",
            "failureReason": "The server refused it."},
        {"id": "q3", "channelId": "c1", "text": "Given up", "attempts": 5, "status": "failed"},
        {"id": "q4", "channelId": "c1", "text": "  ", "status": "pending"},
        {"text": "without a number"}]);
    let own = |key: &str, value: String| (key.to_owned(), value);
    vec![
        own("aulora.profiles.v1", profiles.to_string()),
        own("aulora.activeProfile.v1", "p2".into()),
        own(
            "aulora/outbox/https%3A%2F%2Fapi.example.com/mira",
            outbox.to_string(),
        ),
        own(
            "aulora/draft/https%3A%2F%2Fapi.example.com%2F/mira/thread%3Am2",
            "At the boat house".into(),
        ),
        own(
            "aulora/draft/https%3A%2F%2Fapi.example.com%2F/mira/c%C3%B6",
            "Tiles".into(),
        ),
        own("aulora/draft/%zz/mira/c1", "Whose is it?".into()),
        own(
            "aulora/outbox/https%3A%2F%2Fapi.example.org/theo",
            "[{\"text\":\"Hal".into(),
        ),
        own("aulora.auth.cookie", format!("session={TOKEN}")),
        own("aulora.auth.token:https://a.example.com", TOKEN.repeat(200)),
        own("aulora.soundSettings.v1", "{\"volume\":1}".into()),
    ]
}

fn borrowed(all: &[(String, String)]) -> Vec<(&str, &str)> {
    all.iter().map(|(key, value)| (&**key, &**value)).collect()
}

fn check(phone: &Phone) {
    let profiles = phone.file("profiles.json");
    assert_eq!(
        profiles,
        json!({"format": "aulora-profile-handoff", "version": 1,
            "activeAddress": "https://b.example.com", "profiles": [
                {"address": "https://a.example.com", "name": "Acme"},
                {"address": "https://b.example.com", "name": "Boats"}]})
    );
    let recovery = phone.file("recovery.json");
    assert_eq!(recovery["format"], "aulora-recovery-snapshot");
    let accounts = recovery["accounts"].as_array().unwrap();
    let of = |user: Value| {
        let found = accounts.iter().find(|account| account["userId"] == user);
        found.unwrap()["items"].as_array().unwrap()
    };
    assert_eq!(accounts.len(), 3);
    let mira = of(json!("mira"));
    let states = |id: &str| {
        let item = mira.iter().find(|item| item["id"] == id);
        item.map(|item| item["state"].as_str().unwrap().to_owned())
    };
    assert_eq!(states("q1").as_deref(), Some("uncertain"));
    assert_eq!(states("q2").as_deref(), Some("rejected"));
    assert_eq!(states("q3").as_deref(), Some("uncertain"));
    assert_eq!((states("q4"), mira.len()), (None, 5));
    let long = mira.iter().find(|item| item["id"] == "q1").unwrap();
    assert_eq!(long["text"].as_str().unwrap().len(), 17 * 200_000);
    assert_eq!(
        (&long["threadRootId"], &long["createdAt"]),
        (&json!("m1"), &json!(1_700_000_000_000_i64))
    );
    assert_eq!(long["attachments"].as_array().unwrap().len(), 1);
    let reply = mira
        .iter()
        .find(|item| item["id"] == "draft:thread:m2")
        .unwrap();
    assert_eq!(
        (&reply["channelId"], &reply["threadRootId"]),
        (&Value::Null, &json!("m2"))
    );
    assert!(
        mira.iter()
            .any(|item| item["channelId"] == "cö" && item["text"] == "Tiles")
    );
    // Nobody can say what these are, and nobody loses them.
    assert_eq!(of(json!("theo"))[0]["text"], "[{\"text\":\"Hal");
    assert_eq!(of(Value::Null)[0]["text"], "Whose is it?");
    let folder = phone.ours().join("migration/v1");
    for file in ["profiles.json", "recovery.json"] {
        let text = fs::read_to_string(folder.join(file)).unwrap();
        assert!(!text.contains(TOKEN), "{file}");
        assert!(!folder.join(format!("{file}.new")).exists());
    }
}

#[test]
fn an_android_phone_hands_over_what_1_9_1_kept() {
    let phone = Phone::new("android");
    let all = everything();
    let (store, running) = phone.android(&borrowed(&all));
    // It was ended before SQLite had tidied up.
    running.pragma_update(None, "journal_mode", "wal").unwrap();
    running
        .execute(
            "UPDATE catalystLocalStorage SET value = value || ' ' WHERE key = 'aulora.auth.cookie'",
            [],
        )
        .unwrap();
    assert_eq!(phone.hand_over(&store).unwrap(), Found::HandedOver);
    check(&phone);
    assert!(store.trace().is_some());
    drop(running);

    assert!(phone.has(TOKEN));
    assert!(forget_sign_ins(&store).unwrap());
    assert!(!phone.has(TOKEN), "a token is still on the phone");
    // Everything else is, so the same files come from it.
    fs::remove_dir_all(phone.ours()).unwrap();
    assert_eq!(phone.hand_over(&store).unwrap(), Found::HandedOver);
    check(&phone);
    assert!(phone.has("volume"));
    assert!(forget_sign_ins(&store).unwrap());
}

#[test]
fn an_older_token_leaves_no_trace_either() {
    let phone = Phone::new("traces");
    let long = format!("{TOKEN}{}", "x".repeat(20_000));
    let (store, running) = phone.android(&[("aulora.auth.cookie", &long)]);
    running
        .execute("UPDATE catalystLocalStorage SET value = 'short'", [])
        .unwrap();
    drop(running);
    assert!(phone.has(TOKEN), "the test shows nothing without this");
    assert!(forget_sign_ins(&store).unwrap());
    assert!(!phone.has(TOKEN));
}

#[test]
fn an_iphone_hands_over_what_1_9_1_kept() {
    let phone = Phone::new("iphone");
    let all = everything();
    let store = phone.iphone(&borrowed(&all));
    assert_eq!(phone.hand_over(&store).unwrap(), Found::HandedOver);
    check(&phone);
    assert!(store.trace().is_some());

    assert!(phone.has(TOKEN));
    assert!(forget_sign_ins(&store).unwrap());
    assert!(!phone.has(TOKEN), "a token is still on the phone");
    fs::remove_dir_all(phone.ours()).unwrap();
    assert_eq!(phone.hand_over(&store).unwrap(), Found::HandedOver);
    check(&phone);
    assert!(phone.has("volume"));
    assert!(forget_sign_ins(&store).unwrap());
}

#[test]
fn the_files_are_named_as_1x_names_them() {
    assert_eq!(iphone::name("hello"), "5d41402abc4b2a76b9719d911017c592");
}

#[test]
fn what_1_9_2_left_counts_where_the_store_says_less() {
    let phone = Phone::new("less");
    phone.leave("profiles.json", "{\"half");
    phone.leave("profiles.json.new", "{\"kept\":true}");
    phone.leave("recovery.json", "{\"kept\":true}");
    let store = phone.iphone(&[
        ("aulora.profiles.v1", "[{\"id\":"),
        ("aulora.auth.cookie", "x"),
    ]);
    assert_eq!(phone.hand_over(&store).unwrap(), Found::HandedOver);
    let ours = phone.ours().join("migration/v1");
    let text = |name: &str| fs::read_to_string(ours.join(name)).unwrap();
    assert_eq!(text("profiles.json"), "{\"half");
    assert_eq!(text("profiles.json.new"), "{\"kept\":true}");
    assert_eq!(phone.file("recovery.json"), json!({"kept": true}));
    // The store is newer, because 1.9.2 can have ended before it wrote its files.
    let outbox = "[{\"id\":\"q1\",\"text\":\"Newer\"}]";
    let store = phone.iphone(&[("aulora/outbox/https%3A%2F%2Fa.example.com/mira", outbox)]);
    phone.hand_over(&store).unwrap();
    assert_eq!(
        phone.file("recovery.json")["accounts"][0]["items"][0]["text"],
        "Newer"
    );
    // 1.x's own files are as they were, also once ours are gone.
    tidy_up(&phone.ours()).unwrap();
    tidy_up(&phone.ours()).unwrap();
    assert!(!ours.exists());
    let theirs = phone.0.join("theirs/migration/v1/recovery.json");
    assert_eq!(fs::read_to_string(theirs).unwrap(), "{\"kept\":true}");
}

#[test]
fn a_phone_without_1x_gets_nothing() {
    let phone = Phone::new("nothing");
    for store in [Store::of_android(&phone.0), Store::of_iphone(&phone.0)] {
        assert_eq!(phone.hand_over(&store).unwrap(), Found::Nothing);
        assert_eq!(store.trace(), None);
        assert!(forget_sign_ins(&store).unwrap());
    }
}

#[test]
fn a_store_that_nobody_can_read_is_told_from_one_that_is_locked() {
    let phone = Phone::new("damage");
    let android = Store::of_android(&phone.0);
    fs::write(
        phone.0.join("RKStorage"),
        format!("no database {TOKEN}").repeat(100),
    )
    .unwrap();
    assert_eq!(phone.hand_over(&android).unwrap(), Found::Damaged);
    let iphone = phone.iphone(&[]);
    let manifest = phone
        .0
        .join("support/RCTAsyncLocalStorage_V1/manifest.json");
    fs::write(&manifest, format!("{{\"aulora.auth.cookie\":\"{TOKEN}")).unwrap();
    assert_eq!(phone.hand_over(&iphone).unwrap(), Found::Damaged);
    // Nobody has seen what is in there, so it stays.
    for store in [&android, &iphone] {
        assert!(!forget_sign_ins(store).unwrap());
    }
    assert!(phone.0.join("RKStorage").exists() && manifest.exists());

    // It is there and can't be read now. A folder in its place says the same on every system.
    let locked = phone.iphone(&[]);
    fs::remove_file(&manifest).unwrap();
    fs::create_dir_all(&manifest).unwrap();
    let _ = fs::remove_dir_all(phone.ours());
    assert!(phone.hand_over(&locked).is_err());
    assert!(!phone.ours().exists());
}

#[test]
fn an_update_from_1_9_1_offers_everything_and_ends_without_a_token() {
    let phone = Phone::new("whole");
    let all = everything();
    let (store, running) = phone.android(&borrowed(&all));
    drop(running);
    let (theirs, ours) = (phone.0.join("theirs"), phone.ours());
    let past = find(&store, &theirs, &ours).unwrap().past;
    let names: Vec<_> = past.workspaces().iter().map(|one| &*one.name).collect();
    assert_eq!(names, ["Boats", "Acme"]);
    assert!(!past.is_unlisted() && !past.is_unreadable());
    let keys: Vec<String> = past.work().map(|work| work.key.clone()).collect();
    assert_eq!(keys.len(), 7);

    // The store is read only once, and what is done with stays done with.
    let mut past = find(&store, &theirs, &ours).unwrap().past;
    past.done(&keys[0]).unwrap();
    assert_eq!(find(&store, &theirs, &ours).unwrap().past.work().count(), 6);
    assert!(phone.has(TOKEN));
    // They have seen them all.
    leave(&store, &ours, false).unwrap();
    assert!(!phone.has(TOKEN));
    let mut past = find(&store, &theirs, &ours).unwrap().past;
    assert_eq!(past.work().count(), 6);
    for key in &keys {
        past.done(key).unwrap();
    }
    leave(&store, &ours, true).unwrap();
    leave(&store, &ours, true).unwrap();
    assert!(!ours.join("migration").exists());
    let past = find(&store, &theirs, &ours).unwrap().past;
    assert_eq!((past.work().count(), past.workspaces().len()), (0, 2));
}

#[test]
fn someone_new_hears_nothing_of_1x_and_a_damaged_store_says_so() {
    let phone = Phone::new("new");
    let (theirs, ours) = (phone.0.join("theirs"), phone.ours());
    let store = Store::of_iphone(&phone.0);
    let past = find(&store, &theirs, &ours).unwrap().past;
    assert!(!past.is_unlisted() && !past.is_unreadable());
    assert_eq!((past.work().count(), past.workspaces().len()), (0, 0));

    let phone = Phone::new("broken");
    let (theirs, ours) = (phone.0.join("theirs"), phone.ours());
    let store = phone.iphone(&[]);
    let manifest = phone
        .0
        .join("support/RCTAsyncLocalStorage_V1/manifest.json");
    fs::write(&manifest, "{\"half").unwrap();
    for _ in 0..2 {
        let past = find(&store, &theirs, &ours).unwrap().past;
        assert!(past.is_unlisted() && past.is_unreadable());
    }
    leave(&store, &ours, false).unwrap();
    assert!(find(&store, &theirs, &ours).unwrap().past.is_unreadable());
    leave(&store, &ours, true).unwrap();
    assert!(!find(&store, &theirs, &ours).unwrap().past.is_unreadable());
    assert!(manifest.exists());
}

#[test]
fn a_locked_phone_is_asked_again() {
    let phone = Phone::new("locked");
    let (theirs, ours) = (phone.0.join("theirs"), phone.ours());
    let store = phone.iphone(&[]);
    let manifest = phone
        .0
        .join("support/RCTAsyncLocalStorage_V1/manifest.json");
    fs::remove_file(&manifest).unwrap();
    fs::create_dir_all(&manifest).unwrap();
    assert!(find(&store, &theirs, &ours).is_err());
    fs::remove_dir(&manifest).unwrap();
    let outbox = "[{\"id\":\"q1\",\"text\":\"Slate\"}]";
    let store = phone.iphone(&[("aulora/outbox/https%3A%2F%2Fa.example.com/mira", outbox)]);
    assert_eq!(find(&store, &theirs, &ours).unwrap().past.work().count(), 1);
}

#[test]
fn whoever_hid_their_room_keeps_it_hidden() {
    let chosen = |voice: Option<Value>| {
        let mut entries = vec![(
            SOUNDS.to_owned(),
            json!({"volume": 0.5, "other": 1,
            "events": {"mention": false, "later": true}})
            .to_string(),
        )];
        entries.extend(voice.map(|voice| (VOICE.to_owned(), voice.to_string())));
        let text = choices::file(&entries).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let effect = |voice: Option<Value>| chosen(voice)["voice"]["backgroundEffect"].clone();
    let own = json!({"backgroundEffect": "image", "backgroundImage": "custom",
        "inputDeviceId": "made-up", "joinMuted": true});
    let file = chosen(Some(own));
    assert_eq!(
        (&file["format"], &file["version"]),
        (&json!("aulora-choices-handoff"), &json!(1))
    );
    // No ID of a device, and not the picture that stays behind.
    assert_eq!(
        file["voice"],
        json!({"backgroundEffect": "blur", "joinMuted": true})
    );
    assert_eq!(
        file["sounds"],
        json!({"volume": 0.5, "events": {"mention": false}})
    );
    let theirs = json!({"backgroundEffect": "image", "backgroundImage": "forest"});
    assert_eq!(chosen(Some(theirs.clone()))["voice"], theirs);
    // Whoever never touched it isn't asked for anything.
    assert_eq!(effect(None), "none");
    assert_eq!(effect(Some(json!({"joinMuted": true}))), "none");
    for odd in ["{\"backgroundEffect\":\"bl", "7"] {
        assert_eq!(choices::file(&vec![(VOICE.into(), odd.into())]), None);
    }
}

#[test]
fn the_choices_come_at_every_start_until_somebody_has_them() {
    let phone = Phone::new("choices");
    let (theirs, ours) = (phone.0.join("theirs"), phone.ours());
    let choices = |store: &Store| find(store, &theirs, &ours).unwrap().choices;
    let store = phone.iphone(&[(VOICE, "{\"backgroundEffect\":\"blur\"}")]);
    let first = choices(&store).unwrap();
    assert!(first.contains("blur"));
    // The messages of 1.x are over long before that.
    leave(&store, &ours, true).unwrap();
    assert_eq!(choices(&store), Some(first));
    took_choices(&ours).unwrap();
    took_choices(&ours).unwrap();
    assert_eq!(choices(&store), None);
}

#[test]
fn choices_that_nobody_can_read_are_told_from_none() {
    let choices = |phone: &Phone, store: &Store| {
        let left = find(store, &phone.0.join("theirs"), &phone.ours());
        left.unwrap().choices
    };
    let phone = Phone::new("no-choices");
    assert_eq!(choices(&phone, &Store::of_iphone(&phone.0)), None);
    // Only 1.x's own file is there.
    let phone = Phone::new("their-choices");
    phone.leave("choices.json", "{\"kept\":true}");
    let found = choices(&phone, &Store::of_iphone(&phone.0));
    assert_eq!(found.as_deref(), Some("{\"kept\":true}"));
    // The store is damaged, or what is in it.
    let phone = Phone::new("odd-choices");
    let store = phone.iphone(&[(VOICE, "{\"backgr")]);
    assert_eq!(choices(&phone, &store).as_deref(), Some(""));
    // A longer value has a file of its own, and that one is gone.
    let phone = Phone::new("gone-choices");
    let long = json!({"backgroundEffect": "blur", "other": "x".repeat(2000)}).to_string();
    let store = phone.iphone(&[(VOICE, &long)]);
    let folder = phone.0.join("support/RCTAsyncLocalStorage_V1");
    fs::remove_file(folder.join(iphone::name(VOICE))).unwrap();
    assert_eq!(choices(&phone, &store).as_deref(), Some(""));
    let phone = Phone::new("lost-choices");
    let store = Store::of_android(&phone.0);
    fs::write(phone.0.join("RKStorage"), "no database".repeat(100)).unwrap();
    assert_eq!(choices(&phone, &store).as_deref(), Some(""));
}

/// Mira and Theo used 1.x on one phone, each in a workspace of their own. It keeps `Slate` only
/// for Mira, and `Nails` only for Theo.
fn two_people() -> Vec<(String, String)> {
    let long = |word: &str| format!("{word} {}", "and more ".repeat(400));
    let profile = |id: &str, name: &str| {
        json!({"id": id, "name": long(name), "baseUrl": format!("https://{id}.example.com/"),
            "siteUrl": format!("https://{id}.example.com/site"),
            "convexUrl": format!("https://api.{id}.example.com")})
    };
    let queue = |word: &str, file: &str| {
        json!([{"id": "q1", "text": long(word), "status": "pending",
            "attachments": [{"fileId": file, "name": "plan.pdf"}]}])
        .to_string()
    };
    let unread = json!({"serverIds": {"p1": "Slate", "p2": "Nails"}, "unread": {"p1": 3}});
    [
        (
            PROFILES,
            json!([profile("p1", "Slate"), profile("p2", "Nails")]).to_string(),
        ),
        (ACTIVE, "p1".into()),
        ("aulora.workspaceNotifications.v1", unread.to_string()),
        (
            "aulora/outbox/https%3A%2F%2Fapi.p1.example.com/mira",
            queue("Slate", "f1"),
        ),
        (
            "aulora/outbox/https%3A%2F%2Fapi.p2.example.com/theo",
            queue("Nails", "f2"),
        ),
        (
            "aulora/draft/https%3A%2F%2Fapi.p1.example.com/mira/c1",
            "Slate".into(),
        ),
        ("aulora/draft/%zz/mira/c1", "Whose is it?".into()),
        (
            "aulora.search.recent:https://p1.example.com:mira",
            "[\"Slate\"]".into(),
        ),
        (
            "aulora.search.recent:https://p2.example.com:theo",
            "[\"Nails\"]".into(),
        ),
        ("aulora.auth.token:https://p1.example.com", "Slate".into()),
        ("aulora.auth.token:https://p2.example.com", TOKEN.into()),
        ("aulora.auth.cookie", "for everybody".into()),
        (VOICE, "{\"joinMuted\":true}".into()),
    ]
    .map(|(key, value)| (key.to_owned(), value))
    .into()
}

impl Phone {
    fn open_files(&self, names: &[&str]) {
        for folder in ["shared-attachments", "shared-thumbnails"] {
            for name in names {
                let folder = self.0.join("cache").join(folder).join(name);
                fs::create_dir_all(&folder).unwrap();
                fs::write(folder.join("plan.pdf"), "a plan").unwrap();
            }
        }
    }

    fn is_open(&self, name: &str) -> bool {
        self.0.join("cache/shared-attachments").join(name).exists()
    }

    fn forget(&self, store: &Store, user: &str, workspace: &str) -> Removal {
        let address = format!("https://{workspace}.example.com");
        let (theirs, cache) = (self.0.join("theirs"), self.0.join("cache"));
        forget(store, &theirs, &self.ours(), &cache, user, &address).unwrap()
    }

    fn forget_again(&self, store: &Store) {
        let (theirs, cache) = (self.0.join("theirs"), self.0.join("cache"));
        forget_again(store, &theirs, &self.ours(), &cache).unwrap();
    }
}

fn check_one_goes(phone: &Phone, store: &Store) {
    let own = |user: &str, text: &str| json!({"server": null, "userId": user, "items": [{"id": "q1", "text": text}]});
    let theirs = json!({"format": "aulora-recovery-snapshot", "version": 1,
        "accounts": [own("mira", "Slate"), own("theo", "Nails")]});
    phone.leave("recovery.json", &theirs.to_string());
    phone.open_files(&["f1", "f2", "f3"]);
    let everything = |key: &str| !key.is_empty();
    let read = || store.read(everything).ok().flatten().unwrap();
    let before = read();
    assert!(phone.has("Slate"), "the test shows nothing without this");

    assert_eq!(phone.forget(store, "mira", "p1"), Removal::Done);
    for word in ["Slate", "p1.example"] {
        assert!(!phone.has(word), "{word} is still on the phone");
    }
    assert!(!phone.is_open("f1") && phone.is_open("f2") && !phone.is_open("f3"));
    let after = read();
    // All that is Theo's or nobody's is as it was.
    for (key, was) in &before {
        if key.contains("theo") || key.contains("p2") || key.contains("%zz") || key == VOICE {
            assert_eq!(value(&after, key), Some(&**was), "{key}");
        }
    }
    assert_eq!(value(&after, "aulora.auth.cookie"), Some("for everybody"));
    assert_eq!(value(&after, ACTIVE), None);
    let list: Value = serde_json::from_str(value(&after, PROFILES).unwrap()).unwrap();
    assert_eq!(
        (list.as_array().unwrap().len(), &list[0]["id"]),
        (1, &json!("p2"))
    );
    let unread: Value =
        serde_json::from_str(value(&after, "aulora.workspaceNotifications.v1").unwrap()).unwrap();
    assert_eq!(unread, json!({"serverIds": {"p2": "Nails"}, "unread": {}}));
    assert!(!phone.ours().join("1x-gone.json").exists());

    // The last one takes the sign-ins along, and nobody else's words.
    assert_eq!(phone.forget(store, "theo", "p2"), Removal::Done);
    assert!(!phone.has("Nails") && !phone.has(TOKEN) && !phone.has("for everybody"));
    assert!(!phone.is_open("f2"));
    assert!(phone.has("Whose is it?") && phone.has("joinMuted"));
}

#[test]
fn a_deleted_account_goes_from_an_android_phone_and_the_others_stay() {
    let phone = Phone::new("gone-android");
    let (store, running) = phone.android(&borrowed(&two_people()));
    // An older text of hers is in a page that nobody uses.
    running
        .execute(
            "UPDATE catalystLocalStorage SET value = 'Tiles' WHERE key GLOB 'aulora/draft/*/mira/c1'
             AND value = 'Slate'",
            [],
        )
        .unwrap();
    drop(running);
    check_one_goes(&phone, &store);
}

#[test]
fn a_deleted_account_goes_from_an_iphone_and_the_others_stay() {
    let phone = Phone::new("gone-iphone");
    let store = phone.iphone(&borrowed(&two_people()));
    check_one_goes(&phone, &store);
}

#[test]
fn what_cannot_be_removed_now_goes_at_the_next_start() {
    let phone = Phone::new("gone-later");
    let store = phone.iphone(&borrowed(&two_people()));
    phone.open_files(&["f1", "f2"]);
    let manifest = store.path().join("manifest.json");
    let aside = phone.0.join("aside");
    let lock = || {
        fs::rename(&manifest, &aside).unwrap();
        fs::create_dir_all(&manifest).unwrap();
    };
    let unlock = || {
        fs::remove_dir(&manifest).unwrap();
        fs::rename(&aside, &manifest).unwrap();
    };
    lock();
    assert_eq!(phone.forget(&store, "mira", "p1"), Removal::Later);
    assert!(phone.is_open("f1"), "nobody knows yet who needs it");
    let list = fs::read_to_string(phone.ours().join("1x-gone.json")).unwrap();
    assert!(
        !list.contains("mira") && !list.contains("example"),
        "{list}"
    );
    unlock();
    phone.forget_again(&store);
    assert!(!phone.has("Slate") && phone.has("Nails"));
    assert!(!phone.ours().join("1x-gone.json").exists());

    // Theo's account is still there after all.
    lock();
    assert_eq!(phone.forget(&store, "theo", "p2"), Removal::Later);
    unlock();
    returned(&phone.ours(), "theo").unwrap();
    phone.forget_again(&store);
    assert!(phone.has("Nails") && phone.is_open("f2"));
}

#[test]
fn a_damaged_store_stays_and_a_missing_one_is_done() {
    let phone = Phone::new("gone-damaged");
    let store = Store::of_android(&phone.0);
    assert_eq!(phone.forget(&store, "mira", "p1"), Removal::Done);
    // It can have somebody else's messages, which nobody has seen.
    fs::write(phone.0.join("RKStorage"), "no database".repeat(100)).unwrap();
    assert_eq!(phone.forget(&store, "mira", "p1"), Removal::Later);
    assert!(phone.0.join("RKStorage").exists());
}

#[test]
fn a_workspace_on_the_same_host_stays_after_a_deletion() {
    let profile = |id: &str, address: &str| {
        json!({"id": id, "name": id, "baseUrl": address, "siteUrl": address,
            "convexUrl": "https://api.example.com"})
    };
    let profiles = json!([
        profile("p1", "https://a.example.com"),
        profile("p2", "https://a.example.com/team"),
        profile("p3", "not an address")
    ]);
    let entries = [
        (PROFILES, profiles.to_string()),
        (ACTIVE, "p2".to_owned()),
        ("aulora.auth.token:https://a.example.com", TOKEN.to_owned()),
        ("aulora.auth.cookie", "for everybody".to_owned()),
    ];
    let entries: Vec<_> = entries
        .iter()
        .map(|(key, value)| (*key, &**value))
        .collect();
    let android = Phone::new("gone-host-android");
    let (of_android, running) = android.android(&entries);
    drop(running);
    let iphone = Phone::new("gone-host-iphone");
    let of_iphone = iphone.iphone(&entries);
    for (phone, store) in [(&android, of_android), (&iphone, of_iphone)] {
        assert_eq!(phone.forget(&store, "mira", "a"), Removal::Done);
        let after = store.read(|_| true).ok().flatten().unwrap();
        let list: Value = serde_json::from_str(value(&after, PROFILES).unwrap()).unwrap();
        let left = list.as_array().unwrap().iter();
        let left: Vec<&str> = left.map(|one| one["id"].as_str().unwrap()).collect();
        assert_eq!(left, ["p2", "p3"]);
        assert_eq!(value(&after, ACTIVE), Some("p2"));
        // The other one has the same session, and nobody else has to sign in again.
        assert!(phone.has(TOKEN) && phone.has("for everybody"));
    }
}

#[test]
fn an_account_deleted_before_the_store_could_be_read_is_never_offered() {
    let phone = Phone::new("gone-first");
    let store = phone.iphone(&borrowed(&two_people()));
    let manifest = store.path().join("manifest.json");
    let aside = phone.0.join("aside");
    fs::rename(&manifest, &aside).unwrap();
    fs::create_dir_all(&manifest).unwrap();
    let (theirs, ours) = (phone.0.join("theirs"), phone.ours());
    assert!(find(&store, &theirs, &ours).is_err());
    assert_eq!(phone.forget(&store, "mira", "p1"), Removal::Later);
    fs::remove_dir(&manifest).unwrap();
    fs::rename(&aside, &manifest).unwrap();
    let past = find(&store, &theirs, &ours).unwrap().past;
    let users: Vec<_> = past.work().filter_map(|work| work.user.as_ref()).collect();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].as_str(), "theo");
    assert_eq!(past.workspaces().len(), 1);
}
