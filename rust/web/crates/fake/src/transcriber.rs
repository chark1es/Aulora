//! A stand-in for the program that listens. It takes a ticket and 100 ms of sound at a
//! time, as the real one does, and only counts them. `POST /test/transcriber` answers
//! what came. With `refuse` it closes every new connection with that code, until it is
//! `null` again.
use crate::Shared;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// 100 ms at 16 kHz, two bytes a sample.
const FRAME: usize = 3_200;
/// Of 32,767. The sound of a test is louder, and a disabled microphone is silent.
const LOUD: i16 = 1_000;

#[derive(Default, Serialize)]
pub struct Heard {
    #[serde(skip)]
    refuse: Option<u16>,
    tickets: Vec<Value>,
    frames: u32,
    loud: u32,
    /// Frames of another length, or sound before the ticket.
    bad: u32,
    /// How often somebody said goodbye.
    ends: u32,
}

impl Heard {
    pub fn set(&mut self, args: &Value) {
        if let Some(code) = args.get("refuse") {
            self.refuse = code.as_u64().and_then(|code| u16::try_from(code).ok());
        }
    }
}

fn is_loud(frame: &[u8]) -> bool {
    let samples = frame.as_chunks::<2>().0;
    let loudest = samples.iter().map(|sample| i16::from_le_bytes(*sample));
    loudest.max().is_some_and(|sample| sample > LOUD)
}

pub async fn serve(mut socket: WebSocket, shared: Arc<Shared>) {
    let mut knows = false;
    while let Some(Ok(message)) = socket.recv().await {
        let answer = {
            let mut world = shared.world();
            let heard = &mut world.transcriber;
            match message {
                Message::Text(text) => {
                    let said: Value = serde_json::from_str(&text).unwrap_or_default();
                    if said["type"] == "auth" {
                        knows = true;
                        heard.tickets.push(said["token"].clone());
                        Some(heard.refuse)
                    } else {
                        heard.ends += u32::from(said["type"] == "end");
                        None
                    }
                }
                Message::Binary(frame) => {
                    heard.frames += 1;
                    heard.loud += u32::from(is_loud(&frame));
                    heard.bad += u32::from(!knows || frame.len() != FRAME);
                    None
                }
                _ => None,
            }
        };
        let reply = match answer {
            None => continue,
            Some(None) => Message::Text(json!({"type": "ready"}).to_string().into()),
            Some(Some(code)) => Message::Close(Some(CloseFrame {
                code,
                reason: "".into(),
            })),
        };
        if socket.send(reply).await.is_err() {
            return;
        }
    }
}
