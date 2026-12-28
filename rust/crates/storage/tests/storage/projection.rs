use crate::common::*;
use aulora_storage::*;
use std::collections::BTreeSet;

fn seeded(device: &Device) -> Result<Store> {
    let mut store = device.open()?;
    store.snapshot(
        "design",
        2,
        &[message("m1", 1, "one"), message("m2", 2, "two")],
    )?;
    Ok(store)
}

#[test]
fn records_and_cursor_commit_together() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    for step in ["commit", "committed"] {
        device.fail(&[step]);
        let events = [event(3, message("m3", 3, "three"))];
        assert!(store.apply("design", &events).is_err());
        assert_eq!(store.cursor("design")?, Some(2));
        device.fail(&[]);
        // Whichever side of the commit failed, a restart sees both or neither.
        drop(store);
        store = device.open()?;
        let applied = store.cursor("design")? == Some(3);
        assert_eq!(applied, step == "committed");
        assert_eq!(bodies(&store, "design").len(), 2 + usize::from(applied));
        assert_eq!(
            hits(&mut store, "three", &["design"]).len(),
            usize::from(applied)
        );
    }
    Ok(())
}

#[test]
fn repeats_change_nothing_and_a_gap_asks_for_a_snapshot() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    let edit = event(3, message("m1", 3, "one, edited"));
    let events = [
        event(2, message("m2", 2, "stale")),
        edit.clone(),
        event(5, message("m5", 5, "five")),
    ];
    let applied = store.apply("design", &events)?;
    assert!(applied.gap && applied.cursor == Some(3));
    let repeated = store.apply("design", &[edit])?;
    assert!(!repeated.gap && repeated.cursor == Some(3));
    assert_eq!(bodies(&store, "design"), ["two", "one, edited"]);
    assert!(hits(&mut store, "five", &["design"]).is_empty());
    // The snapshot replaces everything, including rows deleted in the gap.
    store.snapshot("design", 9, &[message("m9", 9, "nine")])?;
    assert_eq!(bodies(&store, "design"), ["nine"]);
    assert!(hits(&mut store, "edited", &["design"]).is_empty());
    drop(store);
    let mut store = device.open()?;
    assert_eq!(store.cursor("design")?, Some(9));
    assert_eq!(hits(&mut store, "nine", &["design"]), ["m9"]);
    // A stream without a snapshot has nothing to apply events to.
    let unknown = store.apply("random", &[event(1, message("x", 1, "x"))])?;
    assert!(unknown.gap && unknown.cursor.is_none());
    Ok(())
}

#[test]
fn a_deletion_marker_beats_every_older_copy() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    let _ = store.apply("design", &[event(3, deletion("m1", 3))])?;
    // Never cached here, but an older page can still hold it.
    let _ = store.apply("design", &[event(4, deletion("m0", 4))])?;
    let page = [message("m0", 0, "zero"), message("m1", 1, "one")];
    store.history("design", 2, &page)?;
    drop(store);
    let mut store = device.open()?;
    store.history("design", 2, &page)?;
    assert_eq!(bodies(&store, "design"), ["two"]);
    assert!(hits(&mut store, "zero", &["design"]).is_empty());
    assert!(hits(&mut store, "one", &["design"]).is_empty());
    // A page from before the snapshot could hide a deletion.
    store.snapshot("design", 10, &[])?;
    assert_eq!(store.history("design", 9, &page), Err(Error::Stale));
    store.history("design", 10, &page)?;
    assert_eq!(bodies(&store, "design"), ["zero", "one"]);
    Ok(())
}

#[test]
fn pages_follow_position_in_both_directions() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    // Two records share each position.
    let changes: Vec<_> = (0..20)
        .map(|n| message(&format!("m{n}"), n / 2, &n.to_string()))
        .collect();
    store.snapshot("design", 20, &changes)?;
    let mut seen = vec![];
    let mut page = store.records("design", MESSAGES, Edge::Newest, 7)?;
    while let Some(first) = page.first().cloned() {
        assert!(page.is_sorted_by_key(|r| r.position));
        seen.extend(page.into_iter().map(|r| r.key));
        page = store.records("design", MESSAGES, Edge::Before(&first), 7)?;
    }
    assert_eq!(seen.len(), 20);
    assert_eq!(seen.iter().collect::<BTreeSet<_>>().len(), 20);
    let all = store.records("design", MESSAGES, Edge::Oldest, 100)?;
    let rest = store.records("design", MESSAGES, Edge::After(&all[4]), 100)?;
    assert_eq!(rest, all[5..]);
    let one = store.record("design", MESSAGES, "m7")?.unwrap();
    assert_eq!(one.body, b"7");
    let other = store.record("design", Collection::ENTITIES, "m7")?;
    assert_eq!(other, None);
    Ok(())
}

#[test]
fn a_revoked_stream_leaves_nothing_behind() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    store.snapshot("random", 1, &[message("r1", 1, "one more")])?;
    let _ = store.save_draft("design", "main", 0, "draft")?;
    store.enqueue(&submission("mine", "design"))?;
    store.enqueue(&submission("other", "random"))?;
    let purged = store.purge(&["design"]);
    assert!(purged.confirmed);
    assert_eq!(purged.operations, ["mine"]);
    for _ in 0..2 {
        assert_eq!(store.cursor("design")?, None);
        assert!(bodies(&store, "design").is_empty());
        assert_eq!(store.draft("design", "main")?, Draft::default());
        assert_eq!(operation_ids(&store), ["other"]);
        assert_eq!(hits(&mut store, "one", &["design", "random"]), ["r1"]);
        drop(store);
        store = device.open()?;
    }
    Ok(())
}

#[test]
fn a_purge_that_fails_hides_the_stream_and_can_be_repeated() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    let _ = store.save_draft("design", "main", 0, "draft")?;
    for step in ["commit", "scrub"] {
        device.fail(&[step]);
        assert!(!store.purge(&["design"]).confirmed);
        let hidden = store.records("design", MESSAGES, Edge::Oldest, 9);
        assert_eq!(hidden, Err(Error::Denied));
        assert_eq!(store.draft("design", "main"), Err(Error::Denied));
        assert!(hits(&mut store, "one", &["design"]).is_empty());
        let snapshot = store.snapshot("design", 3, &[]);
        assert_eq!(snapshot, Err(Error::ClearFailed));
    }
    device.fail(&[]);
    assert!(store.purge(&[]).confirmed);
    // Access can return later.
    store.snapshot("design", 5, &[])?;
    assert_eq!(store.draft("design", "main")?, Draft::default());
    Ok(())
}

#[test]
fn a_stored_revocation_hides_the_stream_after_a_restart() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    let _ = store.save_draft("design", "main", 0, "draft")?;
    store.enqueue(&submission("mine", "design"))?;
    // The revocation is stored, but the deletion isn't.
    device.fail_after(1, &["commit"]);
    let purged = store.purge(&["design"]);
    assert!(!purged.confirmed);
    assert_eq!(purged.operations, ["mine"]);
    device.fail(&["commit"]);
    for _ in 0..2 {
        drop(store);
        store = device.open()?;
        assert_eq!(store.cursor("design"), Err(Error::Denied));
        let hidden = store.records("design", MESSAGES, Edge::Oldest, 9);
        assert_eq!(hidden, Err(Error::Denied));
        assert_eq!(store.draft("design", "main"), Err(Error::Denied));
        assert!(hits(&mut store, "one", &["design"]).is_empty());
        assert!(operation_ids(&store).is_empty());
        let late = store.enqueue(&submission("late", "design"));
        assert_eq!(late, Err(Error::Denied));
        // The server's word isn't enough while the old content remains.
        assert_eq!(store.snapshot("design", 9, &[]), Err(Error::ClearFailed));
    }
    // The next start finishes the deletion by itself.
    device.fail(&[]);
    drop(store);
    let mut store = device.open()?;
    assert_eq!(store.cursor("design")?, None);
    assert!(bodies(&store, "design").is_empty());
    assert_eq!(store.draft("design", "main")?, Draft::default());
    store.snapshot("design", 9, &[message("m9", 9, "nine")])?;
    drop(store);
    assert_eq!(bodies(&device.open()?, "design"), ["nine"]);
    Ok(())
}

#[test]
fn reconnecting_purges_every_stream_the_server_no_longer_lists() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    store.snapshot("random", 1, &[])?;
    // Known only through a draft and an operation.
    let _ = store.save_draft("drafted", "main", 0, "text")?;
    store.enqueue(&submission("mine", "queued"))?;
    // The purge can't be stored, and then the app stops.
    device.fail(&["commit"]);
    assert!(!store.purge(&["design"]).confirmed);
    device.fail(&[]);
    drop(store);
    let mut store = device.open()?;
    // A list of other streams says nothing about these.
    assert!(
        store
            .retain("board:", &BTreeSet::new())
            .operations
            .is_empty()
    );
    assert_eq!(store.cursor("random")?, Some(1));
    let gone = store.unauthorized("", &BTreeSet::from(["random"]));
    assert!(gone.contains("drafted") && !gone.contains("random"));
    let purged = store.retain("", &BTreeSet::from(["random"]));
    assert!(purged.confirmed);
    assert_eq!(purged.operations, ["mine"]);
    drop(store);
    let store = device.open()?;
    assert!(bodies(&store, "design").is_empty());
    assert_eq!(store.draft("drafted", "main")?, Draft::default());
    assert_eq!(store.cursor("random")?, Some(1));
    Ok(())
}

#[test]
fn cached_content_is_unreadable_after_the_offline_lease() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    store.enqueue(&submission("mine", "design"))?;
    device.clock.advance(13 * DAY);
    let remaining = store.lease()?;
    assert_eq!(remaining, LeaseState::Active { remaining: DAY });
    device.clock.advance(DAY);
    for _ in 0..2 {
        assert_eq!(store.lease()?, LeaseState::Expired);
        let records = store.records("design", MESSAGES, Edge::Newest, 9);
        assert_eq!(records, Err(Error::LeaseExpired));
        let results = store.search("one", &["design"], None, 9);
        assert_eq!(results, Err(Error::LeaseExpired));
        assert_eq!(store.operations(), Err(Error::LeaseExpired));
        assert_eq!(store.draft("design", "main"), Err(Error::LeaseExpired));
        assert_eq!(store.windows(), Err(Error::LeaseExpired));
        drop(store);
        // Neither a restart nor an earlier clock helps.
        device.clock.turn_back(3 * DAY);
        store = device.open()?;
    }
    store.authorize()?;
    assert_eq!(bodies(&store, "design"), ["one", "two"]);
    assert_eq!(operation_ids(&store), ["mine"]);
    Ok(())
}
