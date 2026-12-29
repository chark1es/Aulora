use crate::common::*;
use aulora_storage::*;
use rusqlite::{Connection, params};
use std::fs;

/// `tbl` values, as documented in the README.
const MESSAGE_TABLE: i64 = 32;
const SEGMENT_TABLE: i64 = 6;
const OUTBOX_TABLE: i64 = 3;
const DRAFT_TABLE: i64 = 4;

fn database(device: &Device) -> Connection {
    Connection::open(device.store_dir().join("store.db")).unwrap()
}

fn seeded(device: &Device) -> Result<Store> {
    let mut store = device.open()?;
    let secrets = [
        message("secret-key-1", 1, "secretbody one"),
        message("secret-key-2", 2, "secretbody two"),
    ];
    store.snapshot("secret-stream", 2, &secrets)?;
    store.enqueue(&submission("secret-operation", "secret-stream"))?;
    let _ = store.save_draft("secret-stream", "main", 0, "secretdraft")?;
    let window = Window {
        layout: "secretlayout".into(),
        tabs: vec![],
    };
    store.save_window("main", &window)?;
    Ok(store)
}

#[test]
fn nothing_readable_reaches_the_disk() -> Result<()> {
    let device = Device::new();
    let store = seeded(&device)?;
    let check = |when: &str| {
        let bytes = device.bytes_at_rest();
        assert!(contains(&bytes, "SQLite format 3"));
        for text in ["secret", "mira", "fixture.test"] {
            assert!(!contains(&bytes, text), "{text} {when}");
        }
    };
    check("while open");
    drop(store);
    check("after closing");
    Ok(())
}

#[test]
fn an_edited_record_is_refused() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let db = database(&device);
    let (id, mut value): (i64, Vec<u8>) = db
        .query_row(
            "SELECT id, value FROM cells WHERE tbl = ?1 AND position = 1",
            [MESSAGE_TABLE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    *value.last_mut().unwrap() ^= 1;
    db.execute(
        "UPDATE cells SET value = ?1 WHERE id = ?2",
        params![value, id],
    )
    .unwrap();
    drop(db);
    let mut store = device.open()?;
    let stream = "secret-stream";
    let read = store.record(stream, MESSAGES, "secret-key-1");
    assert!(matches!(read, Err(Error::Damaged(_))));
    assert!(store.record(stream, MESSAGES, "secret-key-2")?.is_some());
    // A snapshot replaces the damage without reading it.
    store.snapshot(stream, 5, &[message("new", 5, "new")])?;
    assert_eq!(bodies(&store, stream), ["new"]);
    Ok(())
}

#[test]
fn a_moved_record_is_refused() -> Result<()> {
    // Swap two values, change a position, and move a cell to another table.
    for change in [
        "UPDATE cells SET value = (SELECT b.value FROM cells b
             WHERE b.tbl = 32 AND b.position = 3 - cells.position) WHERE tbl = 32",
        "UPDATE cells SET position = position + 10 WHERE tbl = 32",
        "UPDATE cells SET tbl = 33 WHERE tbl = 32",
        "UPDATE cells SET scope = zeroblob(16) WHERE tbl = 3",
    ] {
        let device = Device::new();
        drop(seeded(&device)?);
        assert!(database(&device).execute(change, []).unwrap() > 0);
        let store = device.open()?;
        let read = |collection| store.records("secret-stream", collection, Edge::Oldest, 9);
        let messages = read(MESSAGES);
        let attachments = read(Collection::ATTACHMENTS);
        if change.contains("tbl = 33") {
            assert_eq!(messages, Ok(vec![]));
            assert!(matches!(attachments, Err(Error::Damaged(_))));
        } else if change.contains("scope") {
            assert!(store.operations()?.is_empty());
        } else {
            assert!(matches!(messages, Err(Error::Damaged(_))));
        }
    }
    Ok(())
}

/// Whoever is asked whether something unsent may go has to hear of both.
#[test]
fn a_damaged_draft_costs_no_other_and_is_told() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let sql = "UPDATE cells SET value = zeroblob(80) WHERE tbl = ?1";
    assert!(database(&device).execute(sql, [DRAFT_TABLE]).unwrap() > 0);
    let mut store = device.open()?;
    let _ = store.save_draft("secret-stream", "thread", 0, "a reply")?;
    drop(store);
    let found = device.open()?.drafts("secret-stream")?;
    assert_eq!(found.texts, ["a reply"]);
    assert!(found.damaged);
    Ok(())
}

#[test]
fn a_damaged_draft_goes_only_if_somebody_gives_it_up() -> Result<()> {
    let device = Device::new();
    let (stream, slot) = ("secret-stream", "thread");
    let mut store = device.open()?;
    let _ = store.save_draft(stream, slot, 0, "a reply")?;
    drop(store);
    let sql = "UPDATE cells SET value = zeroblob(80) WHERE tbl = ?1";
    assert!(database(&device).execute(sql, [DRAFT_TABLE]).unwrap() > 0);
    let mut store = device.open()?;
    // It isn't the same as an empty one, and nothing replaces it by itself.
    assert!(matches!(store.draft(stream, slot), Err(Error::Damaged(_))));
    let new = store.save_draft(stream, slot, 0, "new");
    assert!(matches!(new, Err(Error::Damaged(_))));
    assert_eq!(store.refused().count(), 1);
    store.give_up_draft(stream, slot)?;
    assert_eq!(store.refused().count(), 0, "nobody wants it any more");
    let empty = store.draft(stream, slot)?;
    assert_eq!(empty.text, "");
    let saved = store.save_draft(stream, slot, empty.revision, "new")?;
    assert!(matches!(saved, DraftSave::Saved(_)));
    assert_eq!(store.draft(stream, slot)?.text, "new");
    // One that can be read goes the same way.
    store.give_up_draft(stream, slot)?;
    assert_eq!(store.draft(stream, slot)?.text, "");
    Ok(())
}

#[test]
fn a_damaged_outbox_stops_the_store_from_opening() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let sql = "UPDATE cells SET value = zeroblob(80) WHERE tbl = ?1";
    database(&device).execute(sql, [OUTBOX_TABLE]).unwrap();
    assert!(matches!(device.open(), Err(Error::Damaged(_))));
    // The user can give up on it and start again.
    let mut backend = SqliteBackend::open_to_clear(&device.root, &account("mira"))?;
    let cleared = Store::clear(
        &mut backend,
        &VaultKeys(device.vault.clone()),
        &account("mira"),
    );
    assert!(cleared.confirmed());
    drop(backend);
    let store = device.open()?;
    assert!(!store.denied() && operation_ids(&store).is_empty());
    Ok(())
}

#[test]
fn a_damaged_search_segment_restarts_the_archive() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let sql = "UPDATE cells SET value = zeroblob(80) WHERE tbl = ?1";
    database(&device).execute(sql, [SEGMENT_TABLE]).unwrap();
    let mut store = device.open()?;
    assert!(hits(&mut store, "secretbody", &["secret-stream"]).is_empty());
    assert_eq!(store.search_progress(&["secret-stream"])?.complete, 0);
    // Live messages are indexed again at once.
    let new = event(3, message("m3", 3, "secretbody three"));
    let _ = store.apply("secret-stream", &[new])?;
    assert_eq!(hits(&mut store, "secretbody", &["secret-stream"]), ["m3"]);
    Ok(())
}

#[test]
fn a_wrong_or_missing_key_never_opens_or_changes_the_store() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let entry = device
        .root
        .join("keyring")
        .join(account("mira").storage_name());
    let original = fs::read(&entry).unwrap();
    fs::write(&entry, [7_u8; 32]).unwrap();
    assert!(matches!(device.open(), Err(Error::WrongKey)));
    fs::remove_file(&entry).unwrap();
    assert!(matches!(device.open(), Err(Error::KeyMissing)));
    fs::write(&entry, original).unwrap();
    assert_eq!(operation_ids(&device.open()?), ["secret-operation"]);
    Ok(())
}

#[test]
fn a_store_copied_to_another_account_is_refused() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let theo = device.root.join(account("theo").storage_name());
    fs::create_dir(&theo).unwrap();
    fs::copy(device.store_dir().join("store.db"), theo.join("store.db")).unwrap();
    // Even with a copy of the platform key.
    let keyring = device.root.join("keyring");
    let name = |id| keyring.join(account(id).storage_name());
    fs::copy(name("mira"), name("theo")).unwrap();
    let opened = Store::open(
        SqliteBackend::open(&device.root, &account("theo"))?,
        VaultKeys(device.vault.clone()),
        account("theo"),
        Options::default(),
    );
    assert!(matches!(opened, Err(Error::WrongKey)));
    Ok(())
}

#[test]
fn a_newer_layout_is_refused_and_kept() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    let set = |version: i32| {
        database(&device)
            .pragma_update(None, "user_version", version)
            .unwrap();
    };
    set(2);
    let refused = Error::NewerSchema {
        found: 2,
        supported: 1,
    };
    assert_eq!(device.open().err(), Some(refused));
    set(1);
    assert_eq!(operation_ids(&device.open()?), ["secret-operation"]);
    Ok(())
}
