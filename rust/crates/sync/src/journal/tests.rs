use super::*;

#[test]
fn restart_preserves_recovery_and_retries_atomically() -> Result<()> {
    let dir = profile();
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    for id in ["expired", "conflict"] {
        j.enqueue(id.into(), id.into(), None)?;
    }
    assert!(open().is_err());
    drop(j);
    let mut j = open()?;
    assert_eq!(j.due(7)?.len(), 2);
    j.resolve("expired", Some(State::Checking))?;
    j.resolve("conflict", Some(State::Failed))?;
    drop(j);
    let mut j = open()?;
    assert!(matches!(&j.due(8)?[..],[Command::Check(cmd)] if cmd.epoch==7));
    drop(j);
    check_retry(&open)?;
    assert!(Journal::open(&dir, "https://other.test".into(), "mira").is_err());
    fs::remove_dir_all(dir)?;
    Ok(())
}

fn check_retry(open: &impl Fn() -> Result<Journal>) -> Result<()> {
    let mut j = open()?;
    assert!(
        j.enqueue("new".into(), "expired".into(), Some("expired"))
            .is_err()
    );
    j.resolve("expired", Some(State::Absent))?;
    drop(j);
    let mut j = open()?;
    assert!(j.due(8)?.is_empty());
    j.enqueue("expired".into(), "expired".into(), Some("expired"))?;
    j.enqueue("new".into(), "conflict".into(), Some("conflict"))?;
    drop(j);
    let mut j = open()?;
    assert!(matches!(&j.due(8)?[..],[Command::Send(a),Command::Send(b)]
        if a.id=="expired" && a.epoch==8 && b.id=="new"));
    j.deny()?;
    drop(j);
    assert!(open()?.entries.is_empty());
    Ok(())
}

fn profile() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("journal-{:032x}", rand::random::<u128>()))
}

#[test]
fn failed_purge_cannot_restore_revoked_content() -> Result<()> {
    for step in [
        Fault::Replace,
        Fault::MarkerOpen,
        Fault::MarkerWrite,
        Fault::MarkerSync,
        Fault::DirectorySync,
    ] {
        let dir = profile();
        let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
        let mut j = open()?;
        j.enqueue("old".into(), "private draft".into(), None)?;
        j.fault = Some(step);
        assert!(j.deny().is_err());
        assert!(!fs::read_to_string(&j.path)?.contains("private draft"));
        drop(j);
        let mut j = open()?;
        assert!(j.restore("mira").is_empty() && j.due(1)?.is_empty());
        assert!(j.enqueue("blocked".into(), "body".into(), None).is_err());
        j.authorize()?;
        drop(j);
        let j = open()?;
        assert!(!j.denied && j.entries.is_empty());
        drop(j);
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[test]
fn interrupted_purge_blocks_old_journal() -> Result<()> {
    for (ext, data) in [
        ("denied", ""),
        ("denied", "partial"),
        ("purge", ""),
        ("json", "["),
    ] {
        let dir = profile();
        let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
        let mut j = open()?;
        j.enqueue("old".into(), "private draft".into(), None)?;
        fs::write(j.path.with_extension(ext), data)?;
        drop(j);
        let j = open()?;
        assert!(j.denied && j.entries.is_empty());
        drop(j);
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[tokio::test]
async fn renamed_but_unsynced_send_keeps_one_id() -> Result<()> {
    use crate::{Outbox, writer};
    let dir = profile();
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    j.fault = Some(Fault::DirectorySync);
    let outbox = Outbox::new(std::sync::Mutex::new(j));
    let writer = writer::start(outbox.clone());
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let row = Row {
        seq: 0,
        author: "mira".into(),
        id: "original".into(),
        body: "hello".into(),
    };
    writer
        .send(writer::Request {
            row,
            replace: None,
            completion: tx.reserve_owned().await.unwrap(),
        })
        .unwrap();
    assert!(matches!(rx.recv().await, Some(Update::SaveUncertain(row,None)) if row.id=="original"));
    drop(writer);
    {
        let mut j = outbox.lock().unwrap();
        assert!(j.due(1).is_err());
        j.fault = None;
        assert!(matches!(&j.due(1)?[..],[Command::Send(cmd)] if cmd.id=="original"));
    }
    while std::sync::Arc::strong_count(&outbox) > 1 {
        tokio::task::yield_now().await;
    }
    drop(outbox);
    assert!(
        matches!(&open()?.due(2)?[..],[Command::Send(cmd)] if cmd.id=="original" && cmd.epoch==1)
    );
    fs::remove_dir_all(dir)?;
    Ok(())
}
