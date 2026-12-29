//! The cases from `rust/crates/sync/src/journal`, on this store.
use crate::common::*;
use aulora_storage::*;
use std::time::Duration;

fn queue(device: &Device, ids: &[&str]) -> Result<Store> {
    let mut store = device.open()?;
    for id in ids {
        assert_eq!(store.enqueue(&submission(id, "design"))?, Saved::Durable);
    }
    Ok(store)
}

fn due(store: &mut Store, epoch: i64) -> Vec<String> {
    let batch = store.due(epoch).unwrap().expect("nothing awaits a save");
    batch
        .iter()
        .map(|t| match t {
            Transmission::Send(o) => format!("send {} {}", o.id, o.epoch),
            Transmission::Check(o) => format!("check {} {}", o.id, o.epoch),
        })
        .collect()
}

const QUEUED: Option<Outcome> = Some(Outcome::Changed(OperationState::Queued));
const CHECKING: Option<Outcome> = Some(Outcome::Changed(OperationState::Checking));
const FAILED: Option<Outcome> = Some(Outcome::Changed(OperationState::Failed));

#[test]
fn sends_pipeline_in_order_and_reconnect_replays_the_prefix_first() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["z", "a", "b"])?;
    assert_eq!(due(&mut store, 1), ["send z 1", "send a 1", "send b 1"]);
    store.sent("z");
    device.clock.advance(Duration::from_millis(500));
    store.sent("a");
    store.sent("b");
    // An acknowledgement removes only its own operation.
    let answer = store.resolve("a", Reply::Acknowledged(9));
    assert_eq!(answer, Some(Outcome::Acknowledged(9)));
    device.clock.advance(Duration::from_millis(99));
    assert!(due(&mut store, 1).is_empty());
    device.clock.advance(Duration::from_millis(201));
    // Each write started its own timer.
    assert_eq!(due(&mut store, 1), ["send z 1"]);
    store.sent("z");
    // After a reconnect "b" is due, but must wait for the prefix.
    store.authorize()?;
    device.clock.advance(Duration::from_millis(550));
    assert!(due(&mut store, 1).is_empty());
    device.clock.advance(Duration::from_millis(250));
    assert_eq!(due(&mut store, 1), ["send z 1", "send b 1"]);
    Ok(())
}

#[test]
fn an_old_epoch_blocks_successors_until_history_answers() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["failed", "old"])?;
    due(&mut store, 1);
    store.enqueue(&submission("new", "design"))?;
    assert_eq!(store.resolve("failed", Reply::Conflict), FAILED);
    assert_eq!(due(&mut store, 2), ["send old 1"]);
    assert_eq!(store.resolve("old", Reply::Expired), CHECKING);
    assert_eq!(due(&mut store, 2), ["check old 1"]);
    store.sent("old");
    assert!(due(&mut store, 2).is_empty());
    assert_eq!(store.resolve("old", Reply::Absent), QUEUED);
    // The new-ID retry goes to the tail. The automatic one keeps its place.
    let again = Submission {
        payload: b"failed",
        replaces: Some("failed"),
        ..submission("again", "design")
    };
    store.enqueue(&again)?;
    assert!(due(&mut store, 2).is_empty());
    device.clock.advance(Duration::from_millis(800));
    assert_eq!(
        due(&mut store, 2),
        ["send old 2", "send new 2", "send again 2"]
    );
    Ok(())
}

#[test]
fn history_acknowledgement_keeps_the_original_sequence() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["old", "new"])?;
    due(&mut store, 1);
    store.resolve("old", Reply::Expired);
    assert_eq!(due(&mut store, 2), ["check old 1"]);
    let answer = store.resolve("old", Reply::Acknowledged(37));
    assert_eq!(answer, Some(Outcome::Acknowledged(37)));
    // "new" was bound to epoch 1 too, so it expires on its own.
    assert_eq!(due(&mut store, 2), ["send new 1"]);
    Ok(())
}

#[test]
fn the_retry_budget_survives_restarts_and_then_releases_successors() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["old", "next"])?;
    for attempt in 0..=MAX_RETRIES {
        assert_eq!(due(&mut store, 2)[0], "send old 2");
        assert_eq!(store.resolve("old", Reply::Expired), CHECKING);
        assert_eq!(due(&mut store, 2), ["check old 2"]);
        if attempt == MAX_RETRIES {
            assert_eq!(store.resolve("old", Reply::Absent), FAILED);
            break;
        }
        assert_eq!(store.resolve("old", Reply::Absent), QUEUED);
        drop(store);
        store = device.open()?;
        let base = 600 << attempt;
        device.clock.advance(Duration::from_millis(base - 1));
        assert!(due(&mut store, 2).is_empty(), "attempt {attempt}");
        device.clock.advance(Duration::from_millis(1 + base / 3));
    }
    assert_eq!(due(&mut store, 2), ["send next 2"]);
    // Trying again starts with a fresh budget.
    let again = Submission {
        payload: b"old",
        replaces: Some("old"),
        ..submission("again", "design")
    };
    store.enqueue(&again)?;
    assert_eq!(operation_ids(&store), ["next", "again"]);
    store.resolve("next", Reply::Acknowledged(1));
    due(&mut store, 2);
    store.resolve("again", Reply::Expired);
    assert_eq!(store.resolve("again", Reply::Absent), QUEUED);
    Ok(())
}

#[test]
fn only_a_matching_failed_operation_can_be_tried_again_or_discarded() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["a", "b"])?;
    let retry = |payload| Submission {
        payload,
        replaces: Some("a"),
        ..submission("c", "design")
    };
    assert!(store.enqueue(&retry(b"a")).is_err());
    assert!(store.discard("a").is_err());
    store.resolve("a", Reply::Conflict);
    assert!(store.enqueue(&retry(b"other")).is_err());
    assert!(store.enqueue(&submission("b", "design")).is_err());
    assert_eq!(operation_ids(&store), ["a", "b"]);
    // Answers that don't fit the state change nothing.
    assert_eq!(store.resolve("a", Reply::Absent), None);
    assert_eq!(store.resolve("b", Reply::Absent), None);
    assert_eq!(store.resolve("b", Reply::Expired), None);
    assert_eq!(store.resolve("unknown", Reply::Acknowledged(1)), None);
    store.discard("a")?;
    drop(store);
    assert_eq!(operation_ids(&device.open()?), ["b"]);
    Ok(())
}

#[test]
fn an_uncertain_save_blocks_every_send_until_confirmed() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["first"])?;
    device.fail(&["committed"]);
    let saved = store.enqueue(&submission("middle", "design"))?;
    assert_eq!(saved, Saved::Uncertain);
    assert!(store.confirm_save().is_err());
    device.fail(&[]);
    store.enqueue(&submission("last", "design"))?;
    assert_eq!(store.due(1)?, None);
    assert!(store.confirm_save()?);
    assert_eq!(
        due(&mut store, 1),
        ["send first 1", "send middle 1", "send last 1"]
    );
    Ok(())
}

#[test]
fn a_rejected_save_leaves_no_trace() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["first"])?;
    device.fail(&["commit"]);
    assert!(store.enqueue(&submission("second", "design")).is_err());
    device.fail(&[]);
    assert_eq!(due(&mut store, 1), ["send first 1"]);
    drop(store);
    assert_eq!(operation_ids(&device.open()?), ["first"]);
    Ok(())
}

#[test]
fn the_epoch_is_durable_before_the_first_send() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["a"])?;
    for step in ["commit", "committed"] {
        device.fail(&[step]);
        assert!(store.due(7).is_err());
    }
    device.fail(&[]);
    // Nothing was sent under epoch 7, so the next epoch is free to use.
    assert_eq!(due(&mut store, 8), ["send a 8"]);
    drop(store);
    assert_eq!(due(&mut device.open()?, 9), ["send a 8"]);
    Ok(())
}

#[test]
fn a_decision_that_cannot_be_stored_blocks_the_next_send() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["a", "b"])?;
    due(&mut store, 1);
    device.fail(&["commit"]);
    // The server's answer holds in memory.
    let answer = store.resolve("a", Reply::Acknowledged(1));
    assert_eq!(answer, Some(Outcome::Acknowledged(1)));
    assert_eq!(operation_ids(&store), ["b"]);
    assert!(store.due(1).is_err());
    device.fail(&[]);
    assert_eq!(due(&mut store, 1), ["send b 1"]);
    drop(store);
    assert_eq!(operation_ids(&device.open()?), ["b"]);
    Ok(())
}

#[test]
fn why_an_operation_failed_survives_a_restart() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["a", "b"])?;
    due(&mut store, 1);
    assert_eq!(store.fail("a", 7), FAILED);
    // The first reason stays, and nobody else has one.
    assert_eq!(store.fail("a", 8), None);
    assert_eq!(store.fail("unknown", 7), None);
    drop(store);
    let mut store = device.open()?;
    let reasons = |store: &Store| -> Vec<u8> {
        let all = store.operations().unwrap().into_iter();
        all.map(|operation| operation.reason).collect()
    };
    assert_eq!(reasons(&store), [7, 0]);
    // Whoever tries it again begins without one.
    let again = Submission {
        payload: b"a",
        replaces: Some("a"),
        ..submission("again", "design")
    };
    store.enqueue(&again)?;
    assert_eq!(reasons(&store), [0, 0]);
    Ok(())
}

#[test]
fn what_follows_an_operation_takes_its_place_in_one_step() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["reply", "later"])?;
    due(&mut store, 1);
    let answer = store.succeed("reply", 7, &submission("copy", "design"));
    assert_eq!(answer, Some(Outcome::Acknowledged(7)));
    // The answer can come twice.
    let again = store.succeed("reply", 7, &submission("copy", "design"));
    assert_eq!(again, None);
    drop(store);
    let mut store = device.open()?;
    assert_eq!(operation_ids(&store), ["copy", "later"]);
    assert_eq!(due(&mut store, 1), ["send copy 1", "send later 1"]);
    // What can't be an operation is left out, and the first one is done.
    for next in [submission("later", "design"), submission("other", "maps")] {
        store.enqueue(&submission("last", "design"))?;
        let answer = store.succeed("last", 9, &next);
        assert_eq!(answer, Some(Outcome::Acknowledged(9)));
        assert_eq!(operation_ids(&store), ["copy", "later"]);
    }
    Ok(())
}

/// Somebody else can still refuse it, so its words stay on the device.
#[test]
fn what_the_server_takes_goes_from_the_outbox_to_its_draft_in_one_step() -> Result<()> {
    let device = Device::new();
    let mut store = queue(&device, &["a", "later"])?;
    let answer = store.settle("a", 7, ("letters", "a"), "words");
    assert_eq!(answer, Some(Outcome::Acknowledged(7)));
    // The answer can come twice, and what became of it since then stays.
    let _ = store.save_draft("letters", "a", 1, "refused")?;
    assert_eq!(store.settle("a", 7, ("letters", "a"), "words"), None);
    drop(store);
    let mut store = device.open()?;
    assert_eq!(operation_ids(&store), ["later"]);
    assert_eq!(store.drafts("letters")?.texts, ["refused"]);
    // Words that find no place hold nothing up: the server has them.
    let long = "a".repeat(MAX_DRAFT + 1);
    let answer = store.settle("later", 8, ("letters", "later"), &long);
    assert_eq!(answer, Some(Outcome::Acknowledged(8)));
    assert!(operation_ids(&store).is_empty());
    // Nobody uses that name again, so nothing has to stay of it.
    store.forget_draft("letters", "a")?;
    assert_eq!(store.draft("letters", "a")?, Draft::default());
    Ok(())
}

#[test]
fn limits_and_ids_are_checked() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    for id in ["", "a b", "é", &"x".repeat(65)] {
        assert!(store.enqueue(&submission(id, "design")).is_err());
    }
    let ids: Vec<_> = (0..33).map(|n| format!("op-{n}")).collect();
    for id in &ids[..32] {
        store.enqueue(&submission(id, "design"))?;
    }
    let full = store.enqueue(&submission(&ids[32], "design"));
    assert_eq!(full, Err(Error::Full));
    drop(store);
    // Ten and two would swap if order came from the ID.
    assert_eq!(operation_ids(&device.open()?), ids[..32]);
    Ok(())
}
