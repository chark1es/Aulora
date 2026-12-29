use crate::common::*;
use aulora_storage::*;

#[test]
fn views_of_one_conversation_never_overwrite_each_other() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    assert_eq!(store.draft("design", "main")?, Draft::default());
    let save = store.save_draft("design", "main", 0, "from A")?;
    assert_eq!(save, DraftSave::Saved(1));
    // View B still holds revision 0.
    let current = Draft {
        revision: 1,
        text: "from A".into(),
    };
    let conflict = store.save_draft("design", "main", 0, "from B")?;
    assert_eq!(conflict, DraftSave::Conflict(current.clone()));
    assert_eq!(store.draft("design", "main")?, current);
    // The same text again is not a conflict.
    let repeated = store.save_draft("design", "main", 0, "from A")?;
    assert_eq!(repeated, DraftSave::Saved(1));
    // Other slots, streams and accounts are separate.
    assert_eq!(store.draft("design", "thread-1")?, Draft::default());
    assert_eq!(store.draft("random", "main")?, Draft::default());
    let merged = store.save_draft("design", "main", 1, "both")?;
    assert_eq!(merged, DraftSave::Saved(2));
    let _ = store.save_draft("design", "thread-1", 0, "a reply")?;
    let _ = store.save_draft("design", "thread-2", 0, "gone")?;
    let _ = store.save_draft("design", "thread-2", 1, "")?;
    let _ = store.save_draft("random", "main", 0, "elsewhere")?;
    drop(store);
    let store = device.open()?;
    assert_eq!(store.draft("design", "main")?.text, "both");
    let mut all = store.drafts("design")?.texts;
    all.sort();
    assert_eq!(all, ["a reply", "both"]);
    Ok(())
}

#[test]
fn a_cleared_draft_cannot_be_restored_by_an_old_view() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    let _ = store.save_draft("design", "main", 0, "one")?;
    let cleared = store.save_draft("design", "main", 1, "")?;
    assert_eq!(cleared, DraftSave::Saved(2));
    let _ = store.save_draft("design", "main", 2, "two")?;
    let old = store.save_draft("design", "main", 1, "one, edited")?;
    assert!(matches!(old, DraftSave::Conflict(d) if d.text == "two"));
    Ok(())
}

/// Too long is one reason of many. All of them end in the same place.
#[test]
fn a_store_knows_which_words_only_the_memory_has() -> Result<()> {
    let mut store = Device::new().open()?;
    let risks = |store: &Store| {
        let all = store.risks().into_iter().map(|risk| {
            assert_eq!(risk.why, Why::Refused);
            format!("{}/{}", risk.stream, risk.place)
        });
        all.collect::<Vec<_>>()
    };
    let long = "a".repeat(MAX_DRAFT + 1);
    assert!(store.save_draft("design", "main", 0, &long).is_err());
    assert!(store.save_draft("design", "thread", 0, &long).is_err());
    assert!(store.save_draft("random", "main", 0, &long).is_err());
    let all = ["design/main", "design/thread", "random/main"];
    assert_eq!(risks(&store), all);
    // Other words in the same place are another thing to lose, and the same ones aren't.
    let before = store.risks();
    assert!(store.save_draft("design", "main", 0, &long).is_err());
    assert_eq!(store.risks(), before);
    let other = "b".repeat(MAX_DRAFT + 1);
    assert!(store.save_draft("design", "main", 0, &other).is_err());
    assert_eq!(risks(&store), all);
    let changed = store
        .risks()
        .into_iter()
        .filter(|risk| !before.contains(risk));
    assert_eq!(changed.count(), 1);
    // It worked in the end, or nobody may read the stream any more.
    let _ = store.save_draft("design", "main", 0, "short")?;
    let _ = store.purge(&["random"]);
    assert_eq!(risks(&store), ["design/thread"]);
    let _ = store.save_draft("design", "thread", 0, "")?;
    assert!(risks(&store).is_empty());
    Ok(())
}

/// Everything in it goes with the app, until the server has it.
#[test]
fn a_store_in_memory_lists_all_that_is_in_it() -> Result<()> {
    let device = Device::new();
    let keys = VaultKeys(device.vault.clone());
    let mut store = Store::open(
        MemoryBackend::default(),
        keys,
        account("mira"),
        Options::default(),
    )?;
    assert_ne!(*store.persistence(), Persistence::Durable);
    let _ = store.save_draft("design", "main", 0, "one")?;
    let _ = store.save_draft("design", "thread", 0, "two")?;
    let whys = |store: &Store| {
        let all = store.risks().into_iter();
        let all = all.map(|risk| (risk.why, risk.place));
        all.collect::<Vec<_>>()
    };
    let draft = |slot: &str| (Why::InMemory, slot.to_owned());
    assert_eq!(whys(&store), [draft("main"), draft("thread")]);
    // The operation takes its words along.
    store.enqueue(&submit("op-1", 1))?;
    let sent = (Why::Unsent, "op-1".to_owned());
    assert_eq!(whys(&store), [draft("thread"), sent.clone()]);
    let _ = store.save_draft("design", "thread", 1, "")?;
    assert_eq!(whys(&store), [sent]);

    // Words that go elsewhere in the store are still there, in one place and not in two.
    let answer = store.settle("op-1", 1, ("letters", "op-1"), "one");
    assert!(answer.is_some());
    assert_eq!(whys(&store), [draft("op-1")]);
    let _ = store.save_draft("design", "thread", 2, "three")?;
    store.set_aside(("design", "thread", 3), ("letters", "op-2"), "three")?;
    assert_eq!(whys(&store), [draft("op-1"), draft("op-2")]);
    store.forget_draft("letters", "op-1")?;
    store.forget_draft("letters", "op-2")?;
    assert!(whys(&store).is_empty());
    Ok(())
}

fn submit<'a>(id: &'a str, revision: u64) -> Submission<'a> {
    Submission {
        draft: Some(("main", revision)),
        ..submission(id, "design")
    }
}

#[test]
fn submission_clears_the_draft_it_was_made_from() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    let _ = store.save_draft("design", "main", 0, "hello")?;
    // Another view kept typing after revision 1 was submitted.
    let _ = store.save_draft("design", "main", 1, "hello again")?;
    store.enqueue(&submit("one", 1))?;
    assert_eq!(store.draft("design", "main")?.text, "hello again");
    // A rejected save keeps the draft. An uncertain one clears it with the
    // operation, once that is confirmed.
    device.fail(&["commit"]);
    assert!(store.enqueue(&submit("two", 2)).is_err());
    assert_eq!(store.draft("design", "main")?.text, "hello again");
    device.fail(&["committed"]);
    assert_eq!(store.enqueue(&submit("two", 2))?, Saved::Uncertain);
    device.fail(&[]);
    assert!(store.confirm_save()?);
    drop(store);
    let store = device.open()?;
    assert_eq!(operation_ids(&store), ["one", "two"]);
    let cleared = Draft {
        revision: 3,
        text: String::new(),
    };
    assert_eq!(store.draft("design", "main")?, cleared);
    Ok(())
}

#[test]
fn windows_hold_ids_only() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    let tab = Descriptor {
        route: "chat".into(),
        resource: "channel-1".into(),
        anchor: Some("message-9".into()),
    };
    let window = Window {
        layout: "v1 leaf".into(),
        tabs: vec![tab.clone()],
    };
    store.save_window("main", &window)?;
    store.save_window("second", &window)?;
    store.close_window("second")?;
    for unsafe_id in [
        "https://a.test/x?token=1",
        "../../etc/passwd",
        "Quarterly plan",
        "a@b.test",
        "",
    ] {
        let resource = Descriptor {
            resource: unsafe_id.into(),
            ..tab.clone()
        };
        let anchor = Descriptor {
            anchor: Some(unsafe_id.into()),
            ..tab.clone()
        };
        for tab in [resource, anchor] {
            let window = Window {
                tabs: vec![tab],
                ..window.clone()
            };
            assert!(store.save_window("main", &window).is_err());
        }
    }
    drop(store);
    let saved = device.open()?.windows()?;
    assert_eq!(saved, [("main".to_owned(), window)]);
    Ok(())
}

/// One draft for each thing that is on its way, found again after a restart.
#[test]
fn all_drafts_of_a_stream_are_found() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    // More than one page of the backend, and one that is over.
    for number in 0..300 {
        let text = format!("job {number}");
        let saved = store.save_draft("drive:work", &number.to_string(), 0, &text)?;
        assert_eq!(saved, DraftSave::Saved(1));
    }
    let cleared = store.save_draft("drive:work", "7", 1, "")?;
    assert_eq!(cleared, DraftSave::Saved(2));
    let other = store.save_draft("file:plan", "changes", 0, "words")?;
    assert_eq!(other, DraftSave::Saved(1));
    drop(store);
    let found = device.open()?.drafts("drive:work")?;
    assert_eq!((found.texts.len(), found.damaged), (299, false));
    assert!(!found.texts.contains(&"job 7".to_owned()));
    assert!(found.texts.contains(&"job 299".to_owned()));
    Ok(())
}

/// It is written in parts, and none of them may be seen without the others.
#[test]
fn a_long_draft_is_whole_or_still_the_one_before() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    let read = |store: &Store| store.long_draft("user:mira", "lists");
    assert_eq!(read(&store)?, "");
    // It doesn't break inside of a letter.
    let long = "aä".repeat(MAX_DRAFT);
    store.save_long_draft("user:mira", "lists", &long)?;
    assert!(read(&store)? == long);
    let other = format!("{long}, and more");
    device.fail(&["commit"]);
    assert!(store.save_long_draft("user:mira", "lists", &other).is_err());
    assert_eq!(store.risks().len(), 1);
    device.fail(&[]);
    drop(store);
    let mut store = device.open()?;
    assert!(read(&store)? == long, "half of the new one is there");
    store.save_long_draft("user:mira", "lists", &other)?;
    assert!(read(&store)? == other);

    // Nothing of a long one stays behind.
    store.save_long_draft("user:mira", "lists", "short")?;
    assert_eq!(read(&store)?, "short");
    assert_eq!(store.drafts("user:mira")?.texts, ["short"]);
    let odd = "\u{1}2";
    store.save_long_draft("user:mira", "lists", odd)?;
    assert_eq!(
        read(&store)?,
        odd,
        "a text that looks like a number of parts"
    );
    let endless = "a".repeat(65 * MAX_DRAFT);
    assert!(
        store
            .save_long_draft("user:mira", "lists", &endless)
            .is_err()
    );
    assert_eq!(read(&store)?, odd);
    Ok(())
}

/// The unsaved changes of an open document, after a crash.
#[test]
fn a_draft_can_hold_a_whole_document() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    let text = "ä".repeat(MAX_DRAFT / 2);
    let saved = store.save_draft("file:plan", "changes", 0, &text)?;
    assert_eq!(saved, DraftSave::Saved(1));
    let longer = store.save_draft("file:plan", "changes", 1, &format!("{text}."));
    assert!(matches!(longer, Err(Error::Invalid("draft"))));
    drop(store);
    assert_eq!(device.open()?.draft("file:plan", "changes")?.text, text);
    // An operation can't be larger than what the server takes at once.
    const { assert!(MAX_DRAFT == 1 << 20 && MAX_PAYLOAD == 1 << 18) };
    Ok(())
}
