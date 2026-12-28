//! Places for what costs the server much memory, such as a part of a file that goes out, and
//! giving its bytes out. Memory is only bounded if nobody keeps what they don't read, so whoever
//! stops reading loses the place, and the connection ends.
use crate::{Error, Result};
use axum::body::{Body, Bytes};
use futures_util::stream;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, PoisonError, Weak},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::timeout,
};

/// How long a request waits for its place. Then the client hears when to come back.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);
/// Whoever takes no piece for so long is gone, or keeps others waiting.
pub(crate) const STALLED: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 30 });
/// Bytes go out in pieces of this size.
const PIECE: usize = 64 * 1024;
/// So many of them are on their way to one reader. It has to be less than what the HTTP layer
/// takes before it waits for the network: only then does it hear that the answer has ended.
const AHEAD: usize = 2;

/// Places for what costs the server much. One person never has all of them, so that somebody who
/// is slow, or means harm, doesn't stand in everybody's way.
pub(crate) struct Seats {
    all: Arc<Semaphore>,
    each: usize,
    own: Mutex<HashMap<String, Weak<Semaphore>>>,
}

/// It is free again when this goes.
pub(crate) struct Seat {
    _own: OwnedSemaphorePermit,
    _all: OwnedSemaphorePermit,
}

impl Seats {
    pub(crate) fn new(all: usize, each: usize) -> Self {
        Self {
            all: Arc::new(Semaphore::new(all)),
            each,
            own: Mutex::default(),
        }
    }

    fn of(&self, who: &str) -> Arc<Semaphore> {
        // Nothing is left half done under this lock.
        let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        own.retain(|_, seats| seats.strong_count() > 0);
        let known = own.get(who).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let seats = Arc::new(Semaphore::new(self.each));
            own.insert(who.to_owned(), Arc::downgrade(&seats));
            seats
        })
    }

    /// Waits for a place for this person, or for the network of a visitor.
    ///
    /// # Errors
    ///
    /// None was free in time. Every client tries that again by itself.
    pub(crate) async fn take(&self, who: &str) -> Result<Seat> {
        let wait = async {
            // One's own first, so that nobody waits with a place of everybody's in hand.
            let own = self.of(who).acquire_owned().await;
            let all = self.all.clone().acquire_owned().await;
            Ok::<_, Error>(Seat {
                _own: own.map_err(anyhow::Error::from)?,
                _all: all.map_err(anyhow::Error::from)?,
            })
        };
        timeout(PATIENCE, wait).await.map_err(|_| Error::busy())?
    }
}

/// Where the bytes of an answer go in. The answer ends when this goes.
pub(crate) struct Tap {
    give: mpsc::UnboundedSender<io::Result<Bytes>>,
    ahead: Arc<Semaphore>,
}

/// A piece on its way. The next one may follow when it is written.
struct Piece {
    bytes: Vec<u8>,
    _ahead: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for Piece {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

/// A body, and where its bytes go in.
pub(crate) fn tap() -> (Tap, Body) {
    let (give, take) = mpsc::unbounded_channel();
    let ahead = Arc::new(Semaphore::new(AHEAD));
    let body = stream::unfold(take, |mut take| async move {
        let piece: Option<io::Result<Bytes>> = take.recv().await;
        piece.map(|piece| (piece, take))
    });
    (Tap { give, ahead }, Body::from_stream(body))
}

impl Tap {
    /// Until nobody reads the answer any more.
    pub(crate) async fn closed(&self) {
        self.give.closed().await;
    }

    /// Ends the connection before the length that was promised, so that nobody takes a part of
    /// a file for all of it.
    pub(crate) fn fail(&self, why: impl Into<String>) {
        let _ = self.give.send(Err(io::Error::other(why.into())));
    }

    /// Gives these bytes out. False once the reader has gone or stopped, and then nothing more
    /// can follow.
    ///
    /// Each piece is a copy. A slice would keep all of the bytes in memory for as long as the
    /// HTTP layer has it, whatever became of the place.
    pub(crate) async fn pour(&self, bytes: &[u8]) -> bool {
        for piece in bytes.chunks(PIECE) {
            let written = timeout(STALLED, self.ahead.clone().acquire_owned());
            let ahead = tokio::select! {
                () = self.closed() => return false,
                ahead = written => ahead,
            };
            let Ok(Ok(ahead)) = ahead else {
                self.fail("the reader has stopped");
                return false;
            };
            let piece = Piece {
                bytes: piece.to_vec(),
                _ahead: ahead,
            };
            if self.give.send(Ok(Bytes::from_owner(piece))).is_err() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt as _;
    use std::time::Instant;

    #[tokio::test]
    async fn one_person_has_only_some_of_the_places() {
        let seats = Seats::new(3, 2);
        let first = seats.take("mira").await.unwrap();
        let _second = seats.take("mira").await.unwrap();
        let soon = |who| timeout(Duration::from_millis(50), seats.take(who));
        assert!(soon("mira").await.is_err(), "a third one waits");
        assert!(soon("theo").await.is_ok());
        drop(first);
        assert!(soon("mira").await.is_ok());
    }

    #[tokio::test]
    async fn whoever_reads_gets_everything_in_order() {
        let (tap, body) = tap();
        let part: Vec<u8> = (0..5 * PIECE + 3).map(|at| (at / 1000) as u8).collect();
        let sent = part.clone();
        let pours = tokio::spawn(async move { tap.pour(&sent).await });
        let found = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        assert!(found == part);
        assert!(pours.await.unwrap());
    }

    #[tokio::test]
    async fn whoever_stops_reading_keeps_two_pieces_and_then_the_answer_ends() {
        let (tap, body) = tap();
        let begun = Instant::now();
        assert!(!tap.pour(&vec![7; 10 * PIECE]).await);
        assert!(begun.elapsed() >= STALLED);
        let mut body = body.into_data_stream();
        for _ in 0..AHEAD {
            assert_eq!(body.next().await.unwrap().unwrap().len(), PIECE);
        }
        assert!(body.next().await.unwrap().is_err(), "it looks whole");
    }

    #[tokio::test]
    async fn whoever_goes_makes_room_at_once() {
        let (tap, body) = tap();
        let pours = tokio::spawn(async move { tap.pour(&vec![7; 10 * PIECE]).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(body);
        let soon = timeout(STALLED / 3, pours).await;
        assert!(!soon.expect("it waits for nobody").unwrap());
    }
}
