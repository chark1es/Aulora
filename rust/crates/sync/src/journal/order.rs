use super::*;

fn queue(ids: &[&str]) -> Result<Journal> {
    let mut journal = Journal::open(&tests::profile(), "https://fixture.test".into(), "mira")?;
    for id in ids {
        journal.enqueue(id.to_string(), id.to_string(), None)?;
    }
    Ok(journal)
}

fn ids(commands: &[Command]) -> Vec<&str> {
    commands
        .iter()
        .map(|cmd| match cmd {
            Command::Send(send) => send.id.as_str(),
            _ => panic!("expected send"),
        })
        .collect()
}

#[test]
fn retries_age_from_each_write_and_reconnect_waits_for_the_prefix() -> Result<()> {
    let mut j = queue(&["z", "a", "b"])?;
    let batch = j.due(1)?.unwrap();
    let start = Instant::now();
    for (i, command) in batch.iter().enumerate() {
        j.sent(command, start + Duration::from_millis(i as u64 * 500));
    }
    assert!(j.resolve("a", Ok(1)).is_some());
    let deadline = j.entries[0].retry_at.unwrap();
    assert!(j.batch(1, start + Duration::from_millis(599)).is_empty());
    assert_eq!(ids(&j.batch(1, deadline)), ["z"]);
    j.authorize()?;
    assert!(j.batch(1, deadline - Duration::from_nanos(1)).is_empty());
    assert_eq!(ids(&j.batch(1, deadline)), ["z"]);
    assert_eq!(ids(&j.batch(1, start + Duration::from_secs(2))), ["z", "b"]);
    Ok(())
}

#[test]
fn history_blocks_until_same_id_retry_and_conflict_resend_is_new() -> Result<()> {
    let mut j = queue(&["failed", "old"])?;
    j.due(1)?;
    j.enqueue("new".into(), "new".into(), None)?;
    assert!(j.resolve("failed", Err(State::Failed)).is_some());
    assert_eq!(ids(&j.due(2)?.unwrap()), ["old"]);
    assert!(j.resolve("old", Err(State::Checking)).is_some());
    let batch = j.due(2)?.unwrap();
    assert!(matches!(&batch[..], [Command::Check(c)] if c.id=="old"));
    j.sent(&batch[0], Instant::now());
    assert!(j.due(2)?.unwrap().is_empty());
    assert!(j.resolve("old", Err(State::Queued)).is_some());

    j.enqueue("again".into(), "failed".into(), Some("failed"))?;
    assert!(j.due(2)?.unwrap().is_empty());
    assert_eq!(
        ids(&j.batch(2, j.entries[0].retry_at.unwrap())),
        ["old", "new", "again"]
    );
    Ok(())
}

#[test]
fn history_ack_reports_original_sequence_and_releases_the_queue() -> Result<()> {
    let mut journal = queue(&["old", "new"])?;
    journal.due(1)?;
    journal.resolve("old", Err(State::Checking));
    let batch = journal.due(2)?.unwrap();
    assert!(matches!(&batch[..], [Command::Check(c)] if c.id == "old"));
    let update = journal.resolve("old", Ok(37));
    assert!(matches!(update, Some(Update::Acknowledged(id, 37)) if id == "old"));
    assert_eq!(ids(&journal.due(2)?.unwrap()), ["new"]);
    Ok(())
}

#[test]
fn uncertain_middle_save_stops_transmission() -> Result<()> {
    let mut j = queue(&["first"])?;
    j.faults.push(Fault::DirectorySync);
    assert!(matches!(
        j.enqueue("middle".into(), "middle".into(), None)?,
        Storage::Uncertain
    ));
    j.faults.clear();
    j.enqueue("last".into(), "last".into(), None)?;
    assert!(j.due(1)?.is_none());
    j.confirm_save()?;
    assert_eq!(ids(&j.due(1)?.unwrap()), ["first", "middle", "last"]);
    Ok(())
}

use futures_util::{SinkExt, StreamExt};
use tokio::io::AsyncReadExt;
use tokio::time::{Instant as Clock, sleep};
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};

fn frame(reply: crate::Reply) -> crate::Message {
    crate::Message::Text(serde_json::to_string(&reply).unwrap().into())
}

async fn pair() -> (
    WebSocketStream<tokio::io::DuplexStream>,
    WebSocketStream<tokio::io::DuplexStream>,
) {
    let (a, b) = tokio::io::duplex(90);
    (
        WebSocketStream::from_raw_socket(a, Role::Client, None).await,
        WebSocketStream::from_raw_socket(b, Role::Server, None).await,
    )
}

#[tokio::test(start_paused = true)]
async fn slow_batch_is_cut_off_at_session_deadline() -> Result<()> {
    let (mut worker, _rx) = tests::worker(queue(&["a", "b", "c", "d", "e", "f", "g", "h"])?);
    let (client, mut peer) = pair().await;
    peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
    let start = Clock::now();
    let task = tokio::spawn(async move { worker.process(client, 1).await });
    for _ in 0..3 {
        sleep(Duration::from_secs(2)).await;
        assert!(peer.get_mut().read(&mut [0; 90]).await? > 0);
    }
    assert!(task.await?.is_err());
    assert_eq!(start.elapsed(), crate::READ_LIMIT);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn catch_up_outlasts_initial_deadline() -> Result<()> {
    let (mut worker, mut rx) = tests::worker(queue(&[])?);
    let (client, mut peer) = pair().await;
    let task = tokio::spawn(async move { worker.process(client, 1).await });
    sleep(Duration::from_secs(6)).await;
    peer.send(frame(crate::Reply::Snapshot {
        head: 1,
        rows: vec![],
    }))
    .await?;
    assert!(matches!(rx.recv().await, Some(Update::Reset(_))));
    sleep(Duration::from_secs(6)).await;
    peer.send(frame(crate::Reply::Event(Row {
        seq: 2,
        id: "next".into(),
        author: "mira".into(),
        body: "hi".into(),
    })))
    .await?;
    assert!(matches!(rx.recv().await, Some(Update::Insert(_))));
    sleep(Duration::from_secs(6)).await;
    peer.send(frame(crate::Reply::Ready { cursor: 2 })).await?;
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    drop(rx);
    task.await??;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn only_advancing_events_extend_the_ready_session() -> Result<()> {
    let (mut worker, mut rx) = tests::worker(queue(&[])?);
    let (client, mut peer) = pair().await;
    peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
    let task = tokio::spawn(async move { worker.process(client, 1).await });
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    let event = frame(crate::Reply::Event(Row {
        seq: 1,
        id: "incoming".into(),
        author: "theo".into(),
        body: "hi".into(),
    }));
    sleep(Duration::from_secs(6)).await;
    peer.send(event.clone()).await?;
    assert!(matches!(rx.recv().await, Some(Update::Insert(_))));
    let advanced = Clock::now();
    sleep(Duration::from_secs(6)).await;
    peer.send(event).await?;
    assert!(task.await?.is_err());
    assert_eq!(advanced.elapsed(), crate::READ_LIMIT);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn deadline_after_partial_ack_replays_only_the_unresolved_suffix() -> Result<()> {
    let (mut worker, mut rx) = tests::worker(queue(&["first", "second", "third"])?);
    let outbox = worker.outbox.clone();
    let (client, mut peer) = pair().await;
    peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
    // Prevent Tokio from auto-advancing while blocking journal I/O completes.
    let hold_clock = tokio::spawn(async {
        loop {
            tokio::task::yield_now().await;
        }
    });
    let sent = Clock::now();
    let task = tokio::spawn(async move { worker.process(client, 1).await });
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    for expected in ["first", "second", "third"] {
        let wire = peer.next().await.unwrap()?;
        let command: Command = serde_json::from_str(wire.to_text()?)?;
        assert!(matches!(command, Command::Send(send) if send.id == expected));
    }
    assert_eq!(Clock::now(), sent);
    tokio::time::advance(Duration::from_secs(2)).await;
    peer.send(frame(crate::Reply::Ack {
        id: "first".into(),
        seq: 1,
    }))
    .await?;
    assert!(matches!(rx.recv().await, Some(Update::Acknowledged(_, 1))));
    assert_eq!(sent.elapsed(), Duration::from_secs(2));
    hold_clock.abort();
    sleep(Duration::from_secs(3)).await;
    peer.send(crate::Message::Pong(Default::default())).await?;
    assert!(task.await?.is_err());
    // The suffix still expires at its own send deadline, even after progress.
    assert_eq!(sent.elapsed(), crate::READ_LIMIT);
    let mut journal = outbox.lock().unwrap();
    journal.authorize()?;
    let later = Instant::now() + Duration::from_secs(1);
    assert_eq!(ids(&journal.batch(1, later)), ["second", "third"]);
    Ok(())
}

fn incoming(seq: i64) -> crate::Message {
    frame(crate::Reply::Event(Row {
        seq,
        id: "other".into(),
        author: "theo".into(),
        body: "hi".into(),
    }))
}

#[tokio::test(start_paused = true)]
async fn advancing_events_cannot_hide_a_missing_check_reply() -> Result<()> {
    let mut journal = queue(&["old", "new"])?;
    journal.due(1)?;
    assert!(journal.resolve("old", Err(State::Checking)).is_some());
    let (mut worker, mut rx) = tests::worker(journal);
    let (client, mut peer) = pair().await;
    peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
    let task = tokio::spawn(async move { worker.process(client, 2).await });
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    let wire = peer.next().await.unwrap()?;
    let command: Command = serde_json::from_str(wire.to_text()?)?;
    assert!(matches!(command, Command::Check(send) if send.id == "old"));
    let start = Clock::now();
    for seq in 1..=7 {
        sleep(Duration::from_secs(1)).await;
        peer.send(incoming(seq)).await?;
        assert!(matches!(rx.recv().await, Some(Update::Insert(row)) if row.seq == seq));
    }
    assert!(task.await?.is_err());
    assert_eq!(start.elapsed(), crate::READ_LIMIT);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn unknown_acks_and_duplicate_catch_up_events_do_not_count() -> Result<()> {
    for ready in [false, true] {
        let (mut worker, mut rx) = tests::worker(queue(&[])?);
        let (client, mut peer) = pair().await;
        let task = tokio::spawn(async move { worker.process(client, 1).await });
        if ready {
            peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
            assert!(matches!(rx.recv().await, Some(Update::Online(true))));
        }
        let start = Clock::now();
        sleep(Duration::from_secs(6)).await;
        let ack = frame(crate::Reply::Ack {
            id: "unknown".into(),
            seq: 1,
        });
        peer.send(if ready { ack } else { incoming(0) }).await?;
        assert!(task.await?.is_err());
        assert_eq!(start.elapsed(), crate::READ_LIMIT);
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn matching_ack_can_wait_for_ui_capacity_past_old_limit() -> Result<()> {
    let (mut worker, mut rx) = tests::worker(queue(&["one"])?);
    let tx = worker.tx.clone();
    let (client, mut peer) = pair().await;
    peer.send(frame(crate::Reply::Ready { cursor: 0 })).await?;
    let task = tokio::spawn(async move { worker.process(client, 1).await });
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    peer.next().await.unwrap()?;
    let permits = tx.reserve_many(tx.max_capacity()).await?;
    sleep(crate::READ_LIMIT - Duration::from_millis(10)).await;
    peer.send(frame(crate::Reply::Ack {
        id: "one".into(),
        seq: 1,
    }))
    .await?;
    sleep(Duration::from_millis(20)).await;
    drop(permits);
    assert!(!task.is_finished());
    assert!(matches!(rx.recv().await, Some(Update::Acknowledged(id, 1)) if id == "one"));
    drop(rx);
    task.await??;
    Ok(())
}

async fn command(peer: &mut WebSocketStream<tokio::io::DuplexStream>) -> Result<Command> {
    loop {
        let message = peer.next().await.unwrap()?;
        if message.is_ping() {
            peer.flush().await?;
        } else {
            return Ok(serde_json::from_str(message.to_text()?)?);
        }
    }
}

async fn expire(
    peer: &mut WebSocketStream<tokio::io::DuplexStream>,
    rx: &mut tokio::sync::mpsc::Receiver<Update>,
    start: Instant,
    attempt: u8,
) -> Result<()> {
    use crate::Reply;
    let send = command(peer).await?;
    assert!(matches!(send, Command::Send(cmd) if cmd.id == "old"));
    if attempt > 0 {
        assert!(start.elapsed() >= Duration::from_millis(600 << (attempt - 1)));
    }
    peer.send(frame(Reply::Expired { id: "old".into() }))
        .await?;
    assert!(matches!(
        rx.recv().await,
        Some(Update::Status(_, State::Checking))
    ));
    assert!(matches!(command(peer).await?, Command::Check(cmd) if cmd.id == "old"));
    Ok(())
}

#[tokio::test]
async fn alternating_expired_and_absent_exhausts_the_retry_budget() -> Result<()> {
    use crate::Reply;
    let (mut worker, mut rx) = tests::worker(queue(&["old"])?);
    let outbox = worker.outbox.clone();
    let (client, mut peer) = pair().await;
    peer.send(frame(Reply::Ready { cursor: 0 })).await?;
    let task = tokio::spawn(async move { worker.process(client, 2).await });
    assert!(matches!(rx.recv().await, Some(Update::Online(true))));
    let id = "old".to_string();
    let mut start = Instant::now();
    for attempt in 0..=MAX_RETRIES {
        expire(&mut peer, &mut rx, start, attempt).await?;
        if attempt == MAX_RETRIES {
            outbox
                .lock()
                .unwrap()
                .enqueue("next".into(), "next".into(), None)?;
        }
        start = Instant::now();
        peer.send(frame(Reply::Absent { id: id.clone() })).await?;
        let expected = if attempt == MAX_RETRIES {
            State::Failed
        } else {
            State::Queued
        };
        assert!(matches!(rx.recv().await, Some(Update::Status(_, state)) if state == expected));
    }
    assert!(matches!(command(&mut peer).await?, Command::Send(cmd) if cmd.id == "next"));
    drop(rx);
    task.await??;
    check_exhaustion(&mut outbox.lock().unwrap(), id)
}

fn check_exhaustion(journal: &mut Journal, id: String) -> Result<()> {
    assert_eq!(
        ids(&journal.batch(2, Instant::now() + Duration::from_secs(60))),
        ["next"]
    );
    journal.enqueue("manual".into(), id.clone(), Some(&id))?;
    assert_eq!(journal.entries.last().unwrap().retries, 0);
    Ok(())
}
