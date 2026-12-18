use crate::{Outbox, Row, Update, network::Endpoint, now};
use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use std::{fmt::Write, time::Duration};
use tokio_tungstenite::tungstenite::Message;

pub async fn probes(endpoint: &Endpoint) -> Result<()> {
    // Keep desktop bursts apart on the shared Host. Samples within a burst
    // run back-to-back so timer scheduling cannot dominate the round trip.
    let phase = if endpoint.author == "mira" {
        2200
    } else {
        2550
    };
    tokio::time::sleep(Duration::from_millis(phase)).await;
    if std::env::var_os("M0B_XVFB").is_some() {
        return tokio::task::spawn_blocking(loopback).await?;
    }
    let mut ws = endpoint.socket("/probe").await?;
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    for burst in 0..600 {
        interval.tick().await;
        let mut batch = String::new();
        for sample in 0..8 {
            let start = now();
            ws.send(Message::Text("clock".into())).await?;
            let result = ws
                .next()
                .await
                .unwrap_or_else(|| Err(tokio_tungstenite::tungstenite::Error::ConnectionClosed))?;
            let end = now();
            let host = result.to_text()?.parse::<u64>()?;
            writeln!(batch, "probe,{burst},{sample},{start},{host},{end}")?;
        }
        eprint!("{batch}");
    }
    Ok(())
}

pub async fn drive(
    outbox: Outbox,
    updates: tokio::sync::mpsc::Sender<Update>,
    author: String,
) -> Result<()> {
    let flag = std::env::var("M0B_START")?;
    tokio::task::spawn_blocking(move || {
        while !std::path::Path::new(&flag).exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
    })
    .await?;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    for id in include_str!("../../../m0b/ids.txt").lines() {
        tick.tick().await;
        eprintln!("entry,{id},{}", now());
        // The same durable boundary as Live::submit. Publish before the
        // worker can flush this entry, even if a tick is already due.
        let outbox = outbox.clone();
        let updates = updates.clone();
        let author = author.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut journal = outbox.lock().unwrap();
            anyhow::ensure!(matches!(
                journal.enqueue(id.into(), id.into(), None)?,
                crate::journal::Storage::Synced
            ));
            updates.try_send(Update::Insert(Row {
                seq: 0,
                author,
                id: id.into(),
                body: id.into(),
            }))?;
            Ok(())
        })
        .await??;
    }
    Ok(())
}

// Local diagnostic only. The separate Host process returns the same monotonic
// nanoseconds as the proxy. No credentials or application frames use this socket.
fn loopback() -> Result<()> {
    let socket = std::net::UdpSocket::bind(("127.0.0.1", 0))?;
    socket.connect(("127.0.0.1", 38444))?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut deadline = std::time::Instant::now();
    for burst in 0..600 {
        std::thread::sleep(deadline.saturating_duration_since(std::time::Instant::now()));
        let mut batch = String::new();
        for sample in 0..8 {
            let mut bytes = [0; 8];
            let start = now();
            socket.send(b"clock-v1")?;
            let size = socket.recv(&mut bytes)?;
            let end = now();
            anyhow::ensure!(size == 8);
            let host = u64::from_be_bytes(bytes);
            writeln!(batch, "probe,{burst},{sample},{start},{host},{end}")?;
        }
        eprint!("{batch}");
        deadline += Duration::from_secs(1);
    }
    Ok(())
}
