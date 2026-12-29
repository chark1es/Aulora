//! Everything that happens goes through one queue, so that one step is done
//! before the next begins. Descriptions of a connection allow nothing else.
use crate::{sending::Capture, signal::Source};
use aulora_api::calls::VideoCodec;
use aulora_client_calls::devices::Filter;
use core::{
    cell::{Cell, RefCell},
    future::poll_fn,
    task::{Poll, Waker},
};
use js_sys::Array;
use std::collections::VecDeque;
use web_sys::MediaStreamTrack;

pub enum Event {
    Join,
    Grant {
        url: String,
        token: String,
        relays: Array,
    },
    Refuse,
    /// The server refused the grant of this attempt.
    Denied {
        attempt: u32,
    },
    Leave,
    Message {
        turn: u32,
        bytes: Vec<u8>,
    },
    Closed {
        turn: u32,
    },
    Candidate {
        build: u32,
        receiving: bool,
        candidate: String,
    },
    Track {
        build: u32,
        mid: Option<String>,
        track: MediaStreamTrack,
        stream: String,
    },
    /// A peer connection is better or worse. The engine looks for itself.
    Health,
    Allow(Vec<String>),
    /// What everyone in the call can show.
    Codecs(Vec<VideoCodec>),
    Show {
        who: String,
        source: Source,
        size: Option<(u32, u32)>,
    },
    Hide {
        who: String,
        source: Source,
    },
    Send(Capture),
    /// A device was opened again, or couldn't be.
    Again {
        ticket: u32,
        capture: Option<Capture>,
    },
    Mute {
        source: Source,
        muted: bool,
    },
    Stop(Source),
    /// A device is gone, or somebody ended the share in the browser's own bar.
    Ended {
        source: Source,
        id: String,
    },
    Volume {
        who: String,
        volume: f64,
    },
    /// For everybody, from 0 to 1.
    Loudness(f64),
    Deafen(bool),
    Speaker(String),
    /// What is done to our own voice, if anything is.
    Filter(Filter),
    /// Not everything is done to it any more.
    Reshaped,
    /// Whether our camera leaves out its largest picture.
    Lower(bool),
    Listen,
    /// What the browser said about playing a track.
    Started {
        sid: String,
        refused: bool,
    },
    Tick,
    Look,
}

#[derive(Default)]
pub struct Mail {
    queue: RefCell<VecDeque<Event>>,
    waker: RefCell<Option<Waker>>,
    closed: Cell<bool>,
}

/// A camera that was allowed only after the end must not stay on.
fn turn_away(event: Event) {
    if let Event::Send(capture)
    | Event::Again {
        capture: Some(capture),
        ..
    } = event
    {
        capture.stop();
    }
}

impl Mail {
    pub fn push(&self, event: Event) {
        if self.closed.get() {
            turn_away(event);
            return;
        }
        {
            let mut queue = self.queue.borrow_mut();
            // Whatever still waits, like a camera that has just opened, isn't sent any more.
            if matches!(event, Event::Leave) {
                queue.push_front(event);
            } else {
                queue.push_back(event);
            }
        }
        let waker = self.waker.take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub async fn next(&self) -> Event {
        poll_fn(|context| {
            let event = self.queue.borrow_mut().pop_front();
            if let Some(event) = event {
                return Poll::Ready(event);
            }
            self.waker.replace(Some(context.waker().clone()));
            Poll::Pending
        })
        .await
    }

    pub fn close(&self) {
        self.closed.set(true);
        let rest = self.queue.take();
        for event in rest {
            turn_away(event);
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.get()
    }
}
