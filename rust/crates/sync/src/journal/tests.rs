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
    assert_eq!(j.due(7)?.unwrap().len(), 2);
    assert!(j.resolve("expired", Err(State::Checking)).is_some());
    assert!(j.resolve("conflict", Err(State::Failed)).is_some());
    drop(j);
    let mut j = open()?;
    assert!(matches!(&j.due(8)?.unwrap()[..],[Command::Check(cmd)] if cmd.epoch==7));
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
    assert!(j.resolve("expired", Err(State::Queued)).is_some());
    drop(j);
    let mut j = open()?;
    assert_eq!(j.entries[0].retries, 1);
    assert!(j.due(8)?.unwrap().is_empty());
    assert!(
        matches!(&j.batch(8, j.entries[0].retry_at.unwrap())[..], [Command::Send(cmd)] if cmd.id=="expired" && cmd.epoch==8)
    );
    j.enqueue("new".into(), "conflict".into(), Some("conflict"))?;
    drop(j);
    let mut j = open()?;
    assert!(j.due(8)?.unwrap().is_empty());
    assert!(
        matches!(&j.batch(8, j.entries[0].retry_at.unwrap())[..],[Command::Send(a),Command::Send(b)]
        if a.id=="expired" && a.epoch==8 && b.id=="new")
    );
    j.deny()?;
    drop(j);
    assert!(open()?.entries.is_empty());
    Ok(())
}

pub(super) fn profile() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("journal-{:032x}", rand::random::<u128>()))
}

#[test]
fn failed_purge_cannot_restore_revoked_content() -> Result<()> {
    for step in [
        Fault::PurgeOpen,
        Fault::PurgeWrite,
        Fault::PurgeSync,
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
        j.faults.push(step);
        assert!(j.deny().is_err());
        assert!(!fs::read_to_string(&j.path)?.contains("private draft"));
        drop(j);
        let mut j = open()?;
        assert!(j.restore("mira").is_empty() && j.due(1)?.unwrap().is_empty());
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
    j.faults.push(Fault::DirectorySync);
    let outbox = Outbox::new(std::sync::Mutex::new(j));
    let writer = writer::start(outbox.clone());
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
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
            notice: tx.clone().reserve_owned().await.unwrap(),
            completion: tx.reserve_owned().await.unwrap(),
        })
        .unwrap();
    assert!(matches!(rx.recv().await, Some(Update::SaveUncertain)));
    drop(writer);
    {
        let mut j = outbox.lock().unwrap();
        assert!(j.due(1)?.is_none());
        j.faults.clear();
        assert!(j.due(1)?.is_none());
    }
    let saved = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await?;
    assert!(matches!(saved, Some(Update::Saved(row,None)) if row.id=="original"));
    {
        let mut j = outbox.lock().unwrap();
        assert!(matches!(&j.due(1)?.unwrap()[..],[Command::Send(cmd)] if cmd.id=="original"));
    }
    while std::sync::Arc::strong_count(&outbox) > 1 {
        tokio::task::yield_now().await;
    }
    drop(outbox);
    assert!(
        matches!(&open()?.due(2)?.unwrap()[..],[Command::Send(cmd)] if cmd.id=="original" && cmd.epoch==1)
    );
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn truncation_alone_blocks_restoration_when_neither_file_can_be_created() -> Result<()> {
    let dir = profile();
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    j.enqueue("old".into(), "private draft".into(), None)?;
    j.faults = vec![Fault::PurgeOpen, Fault::MarkerOpen];
    assert!(j.deny().is_err());
    assert!(!j.path.with_extension("purge").try_exists()?);
    assert!(!j.path.with_extension("denied").try_exists()?);
    assert_eq!(fs::metadata(&j.path)?.len(), 0);
    drop(j);
    let j = open()?;
    assert!(j.denied && j.entries.is_empty());
    drop(j);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn exclusive_tombstone_creation_preserves_an_interrupted_purge() -> Result<()> {
    let dir = profile();
    let mut j = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    j.enqueue("old".into(), "private draft".into(), None)?;
    let tmp = j.path.with_extension("purge");
    fs::write(&tmp, "interrupted")?;
    assert_eq!(
        j.deny().unwrap_err().to_string(),
        "Couldn't confirm local data was cleared"
    );
    assert_eq!(fs::read_to_string(tmp)?, "interrupted");
    assert!(j.path.with_extension("denied").try_exists()?);
    assert_eq!(fs::metadata(&j.path)?.len(), 0);
    drop(j);
    fs::remove_dir_all(dir)?;
    Ok(())
}

async fn sockets() -> Result<(crate::Socket, crate::Socket)> {
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::{MaybeTlsStream, tungstenite::protocol::Role};
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let client = TcpStream::connect(listener.local_addr()?).await?;
    let (server, _) = listener.accept().await?;
    Ok((
        crate::Socket::from_raw_socket(MaybeTlsStream::Plain(client), Role::Client, None).await,
        crate::Socket::from_raw_socket(MaybeTlsStream::Plain(server), Role::Server, None).await,
    ))
}

pub(super) fn worker(journal: Journal) -> (crate::Worker, tokio::sync::mpsc::Receiver<Update>) {
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let worker = crate::Worker {
        tx,
        outbox: crate::Outbox::new(std::sync::Mutex::new(journal)),
        cursor: Some(0),
        storage: Default::default(),
        measure: false,
    };
    (worker, rx)
}

#[tokio::test]
async fn unwritable_profile_reports_purge_failure_and_blocks_in_process() -> Result<()> {
    let dir = profile();
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    j.enqueue("old".into(), "own draft".into(), None)?;
    j.due(7)?.unwrap();
    j.enqueue("offline".into(), "another draft".into(), None)?;
    j.faults = vec![Fault::PurgeOpen, Fault::MarkerOpen, Fault::Truncate];
    let (mut worker, mut rx) = worker(j);
    worker.deny().await;
    assert!(matches!(rx.recv().await, Some(Update::PurgeFailed)));
    assert!(worker.outbox.lock().unwrap().restore("mira").is_empty());
    drop(worker);
    // No durable indication of revocation can survive this failure.
    let mut j = open()?;
    assert!(!j.denied);
    j.authorize()?;
    assert!(matches!(&j.due(8)?.unwrap()[..], [Command::Send(old)]
        if old.epoch == 7 && old.body == "own draft"));
    drop(j);
    fs::remove_dir_all(dir)?;
    Ok(())
}

async fn expect_original_send(peer: &mut crate::Socket) -> Result<()> {
    use futures_util::StreamExt;
    let sent = tokio::time::timeout(Duration::from_secs(2), peer.next())
        .await?
        .unwrap()?;
    let command: Command = serde_json::from_str(sent.to_text()?)?;
    assert!(matches!(command, Command::Send(cmd) if cmd.id=="one" && cmd.epoch==7));
    Ok(())
}

#[tokio::test]
async fn directory_sync_and_ack_rename_failures_keep_the_same_socket() -> Result<()> {
    use crate::{Message, Reply};
    use futures_util::{SinkExt, StreamExt};
    use tokio::time::timeout;

    let dir = profile();
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    j.enqueue("one".into(), "hello".into(), None)?;
    j.faults.push(Fault::DirectorySync); // Epoch binding will need a retry.
    let (mut worker, mut rx) = worker(j);
    let outbox = worker.outbox.clone();
    let (client, mut peer) = sockets().await?;
    let task = tokio::spawn(async move { worker.process(client, 7).await });
    let frame = |reply| Message::Text(serde_json::to_string(&reply).unwrap().into());
    peer.send(frame(Reply::Ready { cursor: 0 })).await?;
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    assert!(
        timeout(Duration::from_millis(200), peer.next())
            .await
            .is_err()
    );
    assert!(outbox.lock().unwrap().sync_pending);
    assert!(matches!(
        rx.recv().await,
        Some(Update::StorageStalled(true))
    ));
    peer.send(frame(Reply::Event(Row {
        seq: 1,
        author: "theo".into(),
        id: "two".into(),
        body: "hi".into(),
    })))
    .await?;
    let update = timeout(Duration::from_secs(1), rx.recv()).await?;
    assert!(matches!(update, Some(Update::Insert(row)) if row.id=="two"));
    outbox.lock().unwrap().faults.clear();
    expect_original_send(&mut peer).await?;
    assert!(matches!(
        rx.recv().await,
        Some(Update::StorageStalled(false))
    ));
    retry_ack_rename(&mut peer, &outbox, &mut rx).await?;
    drop(rx);
    task.await??;
    drop(outbox);
    assert!(open()?.entries.is_empty());
    fs::remove_dir_all(dir)?;
    Ok(())
}

async fn retry_ack_rename(
    peer: &mut crate::Socket,
    outbox: &crate::Outbox,
    rx: &mut tokio::sync::mpsc::Receiver<Update>,
) -> Result<()> {
    use futures_util::SinkExt;
    use tokio::time::timeout;

    outbox.lock().unwrap().faults.push(Fault::Replace);
    let ack = crate::Reply::Ack {
        id: "one".into(),
        seq: 1,
    };
    peer.send(crate::Message::Text(serde_json::to_string(&ack)?.into()))
        .await?;
    let update = timeout(Duration::from_secs(1), rx.recv()).await?;
    assert!(matches!(update, Some(Update::Acknowledged(id, 1)) if id == "one"));
    assert!(outbox.lock().unwrap().replace_pending);
    outbox.lock().unwrap().faults.clear();
    timeout(Duration::from_secs(2), async {
        while outbox.lock().unwrap().replace_pending {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn pending_replace_blocks_check_until_durable() -> Result<()> {
    use futures_util::{SinkExt, StreamExt};
    use tokio::time::timeout;

    let dir = profile();
    let mut journal = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    journal.enqueue("one".into(), "hello".into(), None)?;
    let (mut worker, mut rx) = worker(journal);
    let outbox = worker.outbox.clone();
    let (client, mut peer) = sockets().await?;
    let task = tokio::spawn(async move { worker.process(client, 7).await });
    let frame = |reply| crate::Message::Text(serde_json::to_string(&reply).unwrap().into());
    peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
    expect_original_send(&mut peer).await?;
    outbox.lock().unwrap().faults.push(Fault::Replace);
    peer.send(frame(crate::Reply::Expired { id: "one".into() }))
        .await?;
    timeout(Duration::from_secs(2), async {
        while !matches!(rx.recv().await, Some(Update::StorageStalled(true))) {}
    })
    .await?;
    assert!(
        timeout(Duration::from_millis(200), peer.next())
            .await
            .is_err()
    );
    assert!(outbox.lock().unwrap().replace_pending);
    outbox.lock().unwrap().faults.clear();
    expect_original_check(&mut peer).await?;
    assert!(!outbox.lock().unwrap().replace_pending);
    drop(rx);
    task.await??;
    drop(outbox);
    fs::remove_dir_all(dir)?;
    Ok(())
}

async fn expect_original_check(peer: &mut crate::Socket) -> Result<()> {
    use futures_util::StreamExt;
    let msg = tokio::time::timeout(Duration::from_secs(2), peer.next())
        .await?
        .unwrap()?;
    let cmd: Command = serde_json::from_str(msg.to_text()?)?;
    assert!(matches!(cmd,Command::Check(c) if c.id=="one" && c.epoch==7));
    Ok(())
}

#[tokio::test]
async fn transient_prepare_failure_stays_silent() -> Result<()> {
    let dir = profile();
    let mut journal = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    journal.enqueue("one".into(), "hello".into(), None)?;
    journal.authorize()?;
    journal.faults.push(Fault::DirectorySync);
    let (worker, mut rx) = worker(journal);
    let mut failures = 0;
    assert!(worker.prepare(7, &mut failures).await?.is_none());
    worker.outbox.lock().unwrap().faults.clear();
    assert!(worker.prepare(7, &mut failures).await?.is_some());
    assert_eq!(failures, 0);
    assert!(rx.try_recv().is_err());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[tokio::test]
async fn awaiting_save_preserves_stall_until_confirmed() -> Result<()> {
    let dir = profile();
    let mut journal = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    journal.faults.push(Fault::DirectorySync);
    assert!(matches!(
        journal.enqueue("one".into(), "hello".into(), None)?,
        Storage::Uncertain
    ));
    let (worker, mut rx) = worker(journal);
    let mut failures = 2;
    assert!(worker.prepare(7, &mut failures).await?.unwrap().is_empty());
    assert_eq!(failures, 2);
    assert!(rx.try_recv().is_err());
    {
        let mut journal = worker.outbox.lock().unwrap();
        journal.faults.clear();
        assert!(journal.confirm_save()?);
    }
    assert_eq!(worker.prepare(7, &mut failures).await?.unwrap().len(), 1);
    assert!(matches!(rx.try_recv(), Ok(Update::StorageStalled(false))));
    assert_eq!(failures, 0);
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[tokio::test]
async fn healthy_save_is_sendable_on_first_prepare() -> Result<()> {
    let dir = profile();
    let mut journal = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    journal.authorize()?;
    assert!(matches!(
        journal.enqueue("one".into(), "hello".into(), None)?,
        Storage::Synced
    ));
    let (worker, mut rx) = worker(journal);
    let mut failures = 0;
    let first = worker
        .prepare(7, &mut failures)
        .await?
        .expect("synced send must be ready");
    assert!(matches!(&first[..], [Command::Send(cmd)] if cmd.id == "one" && cmd.epoch == 7));
    assert_eq!(failures, 0);
    assert!(rx.try_recv().is_err());
    drop(worker);
    fs::remove_dir_all(dir)?;
    Ok(())
}

/// A wrong poll or a resend is late every time. A busy machine is not, so one
/// send in time is proof enough.
#[tokio::test]
async fn confirmed_save_sends_on_normal_tick() -> Result<()> {
    for _ in 0..3 {
        if confirmed_save_sends_in_time().await? {
            return Ok(());
        }
    }
    panic!("the confirmed operation was late three times");
}

async fn confirmed_save_sends_in_time() -> Result<bool> {
    use futures_util::{SinkExt, StreamExt};
    use tokio::time::timeout;

    let dir = profile();
    let mut journal = Journal::open(&dir, "https://fixture.test".into(), "mira")?;
    journal.faults.push(Fault::DirectorySync);
    assert!(matches!(
        journal.enqueue("one".into(), "hello".into(), None)?,
        Storage::Uncertain
    ));
    let (mut worker, mut rx) = worker(journal);
    let outbox = worker.outbox.clone();
    let (client, mut peer) = sockets().await?;
    let task = tokio::spawn(async move { worker.process(client, 7).await });
    let ready = serde_json::to_string(&crate::Reply::Ready { cursor: 0 })?;
    peer.send(crate::Message::Text(ready.into())).await?;
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    // An erroneous exponential backoff would poll at 0, 100, 300 and 700 ms.
    assert!(
        timeout(Duration::from_millis(350), peer.next())
            .await
            .is_err()
    );
    {
        let mut journal = outbox.lock().unwrap();
        journal.faults.clear();
        assert!(journal.confirm_save()?);
    }
    // Allow jitter around the 20 ms tick, before that 700 ms poll or a 600 ms resend.
    let sent = timeout(Duration::from_millis(250), expect_original_send(&mut peer)).await;
    if let Ok(sent) = sent {
        sent?;
        drop(rx);
        task.await??;
        drop(outbox);
        fs::remove_dir_all(dir)?;
        return Ok(true);
    }
    task.abort();
    let _ = task.await;
    drop(outbox);
    fs::remove_dir_all(dir)?;
    Ok(false)
}
