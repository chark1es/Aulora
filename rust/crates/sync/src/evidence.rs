use crate::{network::Endpoint, now};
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

pub async fn drive(commands: tokio::sync::mpsc::Sender<(String, String)>) -> Result<()> {
    let flag = std::env::var("M0B_START")?;
    while !std::path::Path::new(&flag).exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    for id in include_str!("../../../m0b/ids.txt").lines() {
        tick.tick().await;
        eprintln!("entry,{id},{}", now());
        commands.try_send((id.into(), id.into()))?;
    }
    Ok(())
}
