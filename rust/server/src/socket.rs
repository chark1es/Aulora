use crate::{Session, State, store};
use aulora_protocol::{Command, MAX_FRAME, Reply};
use axum::{
    extract::{
        State as AppState,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use tokio::time::{Duration, timeout};

fn unauthorized(reason: &'static str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(aulora_protocol::AUTH_REASON, reason)],
    )
        .into_response()
}

pub(super) async fn upgrade(
    AppState(state): AppState<State>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, Response> {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| s.len() <= 64)
        .ok_or_else(|| unauthorized("invalid"))?;
    let user = Session::authenticate(&state.pool, token)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE.into_response())?
        .map_err(unauthorized)?;
    Ok(ws
        .max_message_size(32768)
        .max_frame_size(32768)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_FRAME + 1024)
        .on_upgrade(move |ws| async move {
            let mut peer = Peer {
                ws,
                user,
                state,
                cursor: None,
            };
            let _ = peer.run().await;
        }))
}

struct Peer {
    ws: WebSocket,
    user: Session,
    state: State,
    cursor: Option<i64>,
}

impl Peer {
    async fn reply(&mut self, msg: Reply) -> anyhow::Result<()> {
        let msg = if msg == Reply::Denied {
            self.user.rejection(&self.state.pool).await?
        } else {
            msg
        };
        let text = serde_json::to_string(&msg)?;
        timeout(
            Duration::from_secs(2),
            self.ws.send(Message::Text(text.into())),
        )
        .await??;
        Ok(())
    }

    async fn run(&mut self) -> anyhow::Result<()> {
        self.reply(Reply::Welcome {
            epoch: self.user.epoch,
            author: self.user.author.clone(),
        })
        .await?;
        let mut poll = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                input=self.ws.recv()=>match input.transpose()? {
                    Some(Message::Text(text))=>self.command(&text).await?,
                    Some(Message::Ping(_) | Message::Pong(_))=>continue,
                    _=>return Ok(()),
                },
                _=self.state.wake.changed(), if self.cursor.is_some()=>self.catch_up().await?,
                _=poll.tick(), if self.cursor.is_some()=>self.catch_up().await?,
            }
        }
    }

    async fn command(&mut self, text: &str) -> anyhow::Result<()> {
        let reply = match serde_json::from_str(text) {
            Ok(Command::Send(cmd)) => store::send(&self.state.pool, &self.user, &cmd).await?,
            Ok(Command::Check(cmd)) => store::check(&self.state.pool, &self.user, cmd).await?,
            Ok(Command::Subscribe { cursor }) if cursor.is_none_or(|c| c >= 0) => {
                self.cursor = self.drain(cursor).await?;
                return self.ready(self.cursor).await;
            }
            Ok(Command::Replay { cursor }) if cursor >= 0 => {
                let end = self.drain(Some(cursor)).await?;
                return self.ready(end).await;
            }
            _ => Reply::Invalid,
        };
        self.reply(reply).await
    }

    async fn ready(&mut self, end: Option<i64>) -> anyhow::Result<()> {
        if let Some(cursor) = end {
            self.deliver(Reply::Ready { cursor }).await?;
        }
        Ok(())
    }

    async fn catch_up(&mut self) -> anyhow::Result<()> {
        self.cursor = self.drain(self.cursor).await?;
        Ok(())
    }

    async fn drain(&mut self, mut cursor: Option<i64>) -> anyhow::Result<Option<i64>> {
        loop {
            let batch = store::page(&self.state.pool, &self.user, cursor).await?;
            let full = batch.len() == 100;
            for item in batch {
                cursor = match &item {
                    Reply::Event(row) => Some(row.seq),
                    Reply::Snapshot { head, .. } => Some(*head),
                    _ => None,
                };
                if !self.deliver(item).await? {
                    return Ok(None);
                }
            }
            if !full {
                return Ok(cursor);
            }
        }
    }

    // The guard retries cleanup on failure or cancellation. A crash leaves a bounded lease.
    async fn deliver(&mut self, item: Reply) -> anyhow::Result<bool> {
        if item != Reply::Denied
            && let Some(guard) = self.user.begin_delivery(&self.state.pool).await?
        {
            // Serialize first. The deadline check now directly precedes each
            // poll of the socket send, including its first poll.
            let frame = Message::Text(serde_json::to_string(&item)?.into());
            guard
                .write(async { Ok(self.ws.send(frame).await?) })
                .await?;
            return Ok(true);
        }
        self.cursor = None;
        self.reply(Reply::Denied).await?;
        Ok(false)
    }
}
