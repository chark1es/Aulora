use crate::common::*;
use aulora_storage::*;
use std::{collections::HashSet, time::Duration};

const PAUSE: Duration = Duration::from_millis(500);

fn document(id: String, order: i64, text: String) -> Document {
    Document {
        id,
        revision: order,
        text: Some(SearchText {
            text,
            order,
            thread: None,
        }),
    }
}

fn page(documents: Vec<Document>, next: Option<&str>) -> ArchivePage {
    ArchivePage {
        as_of: 1_000_000,
        documents,
        next: next.map(|cursor| cursor.as_bytes().to_vec()),
        total: None,
    }
}

const COUNT: i64 = 100_000;

/// Fills one stream from the archive, newest page first.
fn fill(device: &Device, store: &mut Store) -> Result<()> {
    store.snapshot("design", 0, &[])?;
    for newest in (0..COUNT).rev().step_by(1000) {
        let documents = (newest - 999..=newest)
            .map(|n| {
                let rare = if n == 42_000 { " needle" } else { "" };
                document(
                    format!("m{n}"),
                    n,
                    format!("Common word{n} topic{}{rare}", n % 977),
                )
            })
            .collect();
        device.clock.advance(PAUSE);
        let task = store.next_archive(&["design"])?.expect("due");
        let next = (newest > 999).then(|| newest.to_string());
        store.save_archive(&task, page(documents, next.as_deref()))?;
    }
    Ok(())
}

#[test]
fn searching_100_000_messages_reads_a_small_part_of_the_index() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    fill(&device, &mut store)?;
    drop(store);
    let mut store = device.open()?;
    let progress = store.search_progress(&["design"])?;
    assert_eq!((progress.indexed, progress.complete), (100_000, 1));
    assert_eq!(progress.total, Some(100_000));

    // About 300,000 entries exist. A rare word costs one dictionary lookup in
    // each of the 100 segments.
    let rare = store.search("needle", &["design"], None, 20)?;
    assert_eq!(rare.hits.len(), 1);
    assert_eq!(rare.hits[0].id, "m42000");
    assert!(rare.work < 5_000, "{}", rare.work);
    // Prefixes in any order narrow each other.
    let several = store.search("NEED comm topic", &["design"], None, 20)?;
    assert_eq!(several.hits, rare.hits);
    assert!(several.work < 20_000, "{}", several.work);
    // A word in every message stops after the newest segments.
    let common = store.search("common", &["design"], None, 20)?;
    let newest: Vec<_> = (0..20).map(|n| format!("m{}", COUNT - 1 - n)).collect();
    let ids = |results: &Results| -> Vec<_> { results.hits.iter().map(|h| h.id.clone()).collect() };
    assert_eq!(ids(&common), newest);
    assert!(common.work < 5_000, "{}", common.work);
    // The next page continues without a repeat or a hole.
    let older = store.search("common", &["design"], common.hits.last(), 20)?;
    let expected: Vec<_> = (20..40).map(|n| format!("m{}", COUNT - 1 - n)).collect();
    assert_eq!(ids(&older), expected);
    let none = store.search("needle absent", &["design"], None, 20)?;
    assert!(none.hits.is_empty() && none.work < 10_000);
    Ok(())
}

#[test]
fn live_messages_edits_and_deletions_stay_searchable_in_few_segments() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    store.snapshot("design", 0, &[])?;
    for seq in 1..=300 {
        let change = message(&format!("m{seq}"), seq, &format!("note number{seq}"));
        let _ = store.apply("design", &[event(seq, change)])?;
    }
    let _ = store.apply("design", &[event(301, message("m7", 301, "rewritten"))])?;
    let _ = store.apply("design", &[event(302, deletion("m9", 302))])?;
    // A redacted message has no searchable text.
    let redacted = Change::Put {
        collection: MESSAGES,
        record: Record {
            key: "m11".into(),
            revision: 303,
            position: 11,
            body: vec![],
        },
        search: None,
    };
    let _ = store.apply("design", &[event(303, redacted)])?;
    for _ in 0..2 {
        assert_eq!(hits(&mut store, "number299", &["design"]), ["m299"]);
        assert_eq!(hits(&mut store, "rewritten", &["design"]), ["m7"]);
        for gone in ["number7", "number9", "number11"] {
            let found = hits(&mut store, gone, &["design"]);
            let id = gone.replace("number", "m");
            assert!(!found.contains(&id), "{gone} found {found:?}");
        }
        assert_eq!(store.search_progress(&["design"])?.indexed, 298);
        drop(store);
        store = device.open()?;
    }
    drop(store);
    let db = rusqlite::Connection::open(device.store_dir().join("store.db")).unwrap();
    let segments: i64 = db
        .query_row("SELECT count(*) FROM cells WHERE tbl = 6", [], |r| r.get(0))
        .unwrap();
    assert!((1..=12).contains(&segments), "{segments} segments");
    Ok(())
}

/// Like a browser's own tables, which change with its updates.
struct Letters {
    version: &'static str,
    lost: &'static str,
}

impl Unicode for Letters {
    fn nfkc(&self, text: &str) -> String {
        UnicodeTables.nfkc(text).replace(self.lost, "")
    }
    fn is_mark(&self, letter: char) -> bool {
        UnicodeTables.is_mark(letter)
    }
    fn version(&self) -> String {
        self.version.into()
    }
}

#[test]
fn other_letters_build_the_index_again_and_say_so() -> Result<()> {
    let device = Device::new();
    let open = |version, lost| {
        Store::open_with(
            device.backend()?,
            VaultKeys(device.vault.clone()),
            account("mira"),
            Options::default(),
            device.clock.clone(),
            Letters { version, lost },
        )
    };
    let design = &["design"][..];
    let archive = |store: &mut Store| {
        device.clock.advance(PAUSE);
        let task = store.next_archive(design)?.expect("due");
        assert_eq!(task.cursor, None);
        let found = vec![document("m1".into(), 1, "ｃａｆé".into())];
        store.save_archive(&task, page(found, None))
    };
    let mut store = open("one", "é")?;
    store.snapshot("design", 0, &[])?;
    archive(&mut store)?;
    // This is what the earlier letters made of it.
    assert_eq!(hits(&mut store, "caf", design), ["m1"]);
    drop(store);

    let mut store = open("one", "é")?;
    assert_eq!(store.search_progress(design)?.complete, 1);
    assert_eq!(hits(&mut store, "café", design), ["m1"]);
    drop(store);

    let mut store = open("two", "\0")?;
    let progress = store.search_progress(design)?;
    assert_eq!((progress.complete, progress.indexed), (0, 0));
    assert!(hits(&mut store, "caf", design).is_empty());
    // Everything else is still there, and the archive starts again.
    assert_eq!(store.cursor("design")?, Some(0));
    archive(&mut store)?;
    assert_eq!(hits(&mut store, "café", design), ["m1"]);
    drop(store);
    // Once is enough.
    assert_eq!(open("two", "\0")?.search_progress(design)?.complete, 1);
    // The tables of the crate are other letters too.
    assert_eq!(device.open()?.search_progress(design)?.complete, 0);
    Ok(())
}

#[test]
fn the_archive_fills_in_steps_and_resumes_after_a_restart() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    // Nothing to compare a page with yet.
    assert_eq!(store.next_archive(&["design"])?, None);
    store.snapshot("design", 5, &[message("m5", 5, "five")])?;
    store.snapshot("random", 1, &[])?;
    let streams = ["design", "random"];
    let first = store.next_archive(&streams)?.unwrap();
    assert_eq!((first.stream.as_str(), &first.cursor), ("design", &None));
    // One page at a time.
    assert_eq!(store.next_archive(&streams)?, None);
    let four = document("m4".into(), 4, "four".into());
    // A failed commit keeps the old cursor.
    device.fail(&["commit"]);
    let result = store.save_archive(&first, page(vec![four.clone()], Some("p2")));
    assert!(result.is_err());
    device.fail(&[]);
    assert_eq!(store.next_archive(&streams)?, None);
    device.clock.advance(PAUSE);
    assert_eq!(store.next_archive(&streams)?, Some(first.clone()));
    store.save_archive(&first, page(vec![four], Some("p2")))?;
    // A repeated answer is refused.
    let repeated = store.save_archive(&first, page(vec![], None));
    assert_eq!(repeated, Err(Error::Stale));
    drop(store);

    let mut store = device.open()?;
    device.clock.advance(PAUSE);
    let second = store.next_archive(&streams)?.unwrap();
    assert_eq!(second.cursor.as_deref(), Some(&b"p2"[..]));
    // An older revision from the archive never replaces a live message.
    let old = document("m5".into(), 3, "outdated".into());
    store.save_archive(&second, page(vec![old], None))?;
    assert!(hits(&mut store, "outdated", &["design"]).is_empty());
    assert_eq!(hits(&mut store, "four", &["design"]), ["m4"]);
    let progress = store.search_progress(&streams)?;
    assert_eq!((progress.streams, progress.complete), (2, 1));
    assert_eq!((progress.indexed, progress.total), (2, None));
    device.clock.advance(PAUSE);
    assert_eq!(store.next_archive(&streams)?.unwrap().stream, "random");
    Ok(())
}

#[test]
fn failed_archive_requests_back_off() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    store.snapshot("design", 1, &[])?;
    let mut pause = PAUSE;
    for _ in 0..12 {
        let task = store.next_archive(&["design"])?.expect("due");
        store.archive_failed(&task);
        pause = (pause * 2).min(Duration::from_secs(300));
        device.clock.advance(pause - Duration::from_millis(1));
        assert_eq!(store.next_archive(&["design"])?, None);
        device.clock.advance(pause / 4 + Duration::from_millis(1));
    }
    Ok(())
}

#[test]
fn a_page_for_a_replaced_or_revoked_stream_is_dropped() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    store.snapshot("design", 5, &[])?;
    let task = store.next_archive(&["design"])?.unwrap();
    let secret = || page(vec![document("m1".into(), 1, "secret".into())], None);
    assert!(store.purge(&["design"]).confirmed);
    assert_eq!(store.save_archive(&task, secret()), Err(Error::Stale));
    store.snapshot("design", 9, &[])?;
    device.clock.advance(PAUSE);
    let task = store.next_archive(&["design"])?.unwrap();
    let early = ArchivePage {
        as_of: 8,
        ..secret()
    };
    assert_eq!(store.save_archive(&task, early), Err(Error::Stale));
    assert!(hits(&mut store, "secret", &["design"]).is_empty());
    Ok(())
}

#[test]
fn only_the_given_streams_are_searched() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    for (stream, seq) in [("a", 3), ("b", 1), ("c", 2)] {
        store.snapshot(stream, seq, &[message(stream, seq, "shared text")])?;
    }
    assert_eq!(
        hits(&mut store, "shared", &["a", "b", "c"]),
        ["a", "c", "b"]
    );
    assert_eq!(hits(&mut store, "shared", &["b"]), ["b"]);
    assert!(hits(&mut store, "shared", &[]).is_empty());
    assert!(hits(&mut store, " … ", &["a"]).is_empty());
    let page = store.search("shared", &["a", "a"], None, 9)?;
    assert_eq!(page.hits.iter().collect::<HashSet<_>>().len(), 1);
    assert_eq!(page.hits.len(), 1);
    Ok(())
}
