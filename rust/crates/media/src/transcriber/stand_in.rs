//! A transcriber for tests: a real WebSocket server at the end of a pipe.

use std::{io, sync::Arc};

use futures_util::{SinkExt, StreamExt, future::BoxFuture};
use tokio::{
    io::{AsyncRead, AsyncWrite, DuplexStream, duplex},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

use super::{Dial, Pipe};

pub const URL: &str = "ws://transcriber.test/transcribe/ws";

struct Wire(UnboundedSender<DuplexStream>);

impl Dial for Wire {
    fn dial(&self, url: &str) -> BoxFuture<'static, io::Result<Box<dyn Pipe>>> {
        assert_eq!(url, URL);
        let (ours, theirs) = duplex(1 << 20);
        let taken = self.0.send(theirs);
        Box::pin(async move {
            taken.map_err(|_| io::Error::from(io::ErrorKind::ConnectionRefused))?;
            Ok(Box::new(ours) as Box<dyn Pipe>)
        })
    }
}

/// A way to dial, and the calls that arrive. Dropping these refuses every call.
pub fn wire() -> (Arc<dyn Dial>, UnboundedReceiver<DuplexStream>) {
    let (calls, arriving) = unbounded_channel();
    (Arc::new(Wire(calls)), arriving)
}

/// Takes a call up to its ticket. `None` if the caller hung up before that.
pub async fn pick_up<S>(pipe: S) -> Option<(WebSocketStream<S>, String)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut line = accept_async(pipe).await.ok()?;
    let Some(Ok(Message::Text(hello))) = line.next().await else {
        return None;
    };
    let hello: serde_json::Value = serde_json::from_str(&hello).unwrap();
    assert_eq!(hello["type"], "auth", "the ticket comes first");
    Some((line, hello["token"].as_str().unwrap().to_owned()))
}

pub async fn welcome<S>(line: &mut WebSocketStream<S>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let ready = r#"{"type":"ready","sessionId":"t1","speakerKey":"user:me"}"#;
    line.send(Message::text(ready)).await.unwrap();
}
