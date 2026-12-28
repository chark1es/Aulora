//! Places for what costs the server much memory, such as a part of a file. Giving bytes out and
//! taking a request in both go through here, because both last as long as the other side likes.
//! So whoever stops loses the place, and the connection ends.
use crate::{Address, Error, Result};
use axum::body::{Body, BodyDataStream, Bytes};
use futures_util::{StreamExt as _, stream};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, PoisonError, Weak},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::{Instant, timeout, timeout_at},
};

/// How long a request waits for its place. Then the client hears when to come back.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);
/// So long each [`PIECE`] may take, on its way in or out. Whoever is slower is gone, or keeps
/// others waiting. A byte now and then doesn't count as going on.
pub(crate) const STALLED: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 30 });
/// Bytes go out in pieces of this size, and those that come in are timed by it.
const PIECE: usize = 64 * 1024;
/// So many of them are on their way to one reader. It has to be less than what the HTTP layer
/// takes before it waits for the network: only then does it hear that the answer has ended.
const AHEAD: usize = 2;
/// So much of a request is taken without a place. Nearly every one is shorter.
const SMALL: usize = 64 * 1024;

/// Places for what costs the server much. One person never has all of them, and neither has one
/// network, so that somebody who is slow, or means harm, doesn't stand in everybody's way.
pub(crate) struct Seats {
    all: Arc<Semaphore>,
    /// Those of everybody whom only an address is known of. The same as `all`, unless they have
    /// some of their own.
    visitors: Arc<Semaphore>,
    each: usize,
    /// What the widest network has at most.
    most: usize,
    own: Mutex<HashMap<String, Weak<Semaphore>>>,
}

/// It is free again when this goes.
pub(crate) struct Seat {
    _places: Vec<OwnedSemaphorePermit>,
}

/// Whose place something takes: that of a name, or of a visitor's networks.
#[derive(Clone, Copy)]
pub(crate) enum Who<'a> {
    One(&'a str),
    From(&'a Address),
}

impl Seats {
    pub(crate) fn new(all: usize, each: usize) -> Self {
        let all_of_them = Arc::new(Semaphore::new(all));
        Self {
            visitors: all_of_them.clone(),
            all: all_of_them,
            each,
            most: (all / 4 * 3).max(each),
            own: Mutex::default(),
        }
    }

    /// Gives visitors so many places of their own. A stranger can come from many networks, and
    /// then still takes nothing from people who have signed in.
    pub(crate) fn with_visitors(mut self, visitors: usize) -> Self {
        self.visitors = Arc::new(Semaphore::new(visitors));
        self.most = (visitors / 4 * 3).max(self.each);
        self
    }

    /// The places of this name, which has `times` as many as one person. Always the same number
    /// for the same name.
    fn of(&self, who: &str, times: u32) -> Arc<Semaphore> {
        let size = (self.each * times as usize).min(self.most);
        // Nothing is left half done under this lock.
        let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        own.retain(|_, seats| seats.strong_count() > 0);
        let known = own.get(who).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let seats = Arc::new(Semaphore::new(size));
            own.insert(who.to_owned(), Arc::downgrade(&seats));
            seats
        })
    }

    /// Waits for a place for this person.
    ///
    /// # Errors
    ///
    /// None was free in time. Every client tries that again by itself.
    pub(crate) async fn take(&self, who: &str) -> Result<Seat> {
        self.take_as(Who::One(who)).await
    }

    /// The same for a visitor. Like [`crate::limit::take_from`], it counts for every network
    /// around the address, because one customer can have 65,536 of the nearest ones.
    pub(crate) async fn take_from(&self, address: &Address) -> Result<Seat> {
        self.take_as(Who::From(address)).await
    }

    async fn take_as(&self, who: Who<'_>) -> Result<Seat> {
        let (names, all): (Vec<(String, u32)>, _) = match who {
            Who::One(name) => (vec![(name.to_owned(), 1)], &self.all),
            // No account has a name like this.
            Who::From(address) => {
                let networks = address.networks();
                let names = networks.map(|(network, times)| (format!("from:{network}"), times));
                (names.collect(), &self.visitors)
            }
        };
        let wait = async {
            let mut places = Vec::with_capacity(names.len() + 1);
            // The nearest first and everybody's last, so that whoever waits only holds up those
            // who are nearer to them.
            for (name, times) in &names {
                let place = self.of(name, *times).acquire_owned().await;
                places.push(place.map_err(anyhow::Error::from)?);
            }
            let place = all.clone().acquire_owned().await;
            places.push(place.map_err(anyhow::Error::from)?);
            Ok::<_, Error>(Seat { _places: places })
        };
        timeout(PATIENCE, wait).await.map_err(|_| Error::busy())?
    }
}

/// What somebody sent, and the place for it if it isn't small. Keep that for as long as anything
/// made of the bytes is there.
pub(crate) struct Sent {
    pub bytes: Vec<u8>,
    pub place: Option<Seat>,
}

/// Why a request isn't here as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Broken {
    TooLarge,
    /// The connection ended, or it was too slow.
    Gone,
    /// There was no place for it in time.
    Busy,
}

impl From<Broken> for Error {
    fn from(broken: Broken) -> Self {
        match broken {
            Broken::Busy => Self::busy(),
            Broken::TooLarge | Broken::Gone => {
                Self::invalid("The request is too large, or it broke off.")
            }
        }
    }
}

/// A request on its way in, however small the parts are that it comes in.
struct Coming<'a> {
    from: &'a mut BodyDataStream,
    /// What is still missing of the [`PIECE`] that has to be here by then.
    missing: usize,
    until: Instant,
}

impl<'a> Coming<'a> {
    fn new(from: &'a mut BodyDataStream) -> Self {
        Self {
            from,
            missing: PIECE,
            until: Instant::now() + STALLED,
        }
    }

    /// The time begins again, for the next piece.
    fn go_on(&mut self) {
        self.missing = PIECE;
        self.until = Instant::now() + STALLED;
    }

    async fn next(&mut self) -> Result<Option<Bytes>, Broken> {
        match timeout_at(self.until, self.from.next()).await {
            Ok(None) => Ok(None),
            Ok(Some(Ok(bytes))) => {
                self.missing = self.missing.saturating_sub(bytes.len());
                if self.missing == 0 {
                    self.go_on();
                }
                Ok(Some(bytes))
            }
            Ok(Some(Err(_))) | Err(_) => Err(Broken::Gone),
        }
    }
}

/// Takes a request in, up to `most` bytes. What isn't small waits for a place, and then nothing
/// more of it is read.
pub(crate) async fn collect(
    body: Body,
    most: usize,
    seats: &Seats,
    who: Who<'_>,
) -> Result<Sent, Broken> {
    let mut from = body.into_data_stream();
    let mut coming = Coming::new(&mut from);
    let (mut bytes, mut place) = (Vec::new(), None);
    while let Some(more) = coming.next().await? {
        let size = bytes.len() + more.len();
        if size > most {
            return Err(Broken::TooLarge);
        }
        if size > SMALL && place.is_none() {
            place = Some(seats.take_as(who).await.map_err(|_| Broken::Busy)?);
            // Waiting for it wasn't the sender's fault.
            coming.go_on();
        }
        bytes.extend_from_slice(&more);
    }
    Ok(Sent { bytes, place })
}

/// The rest of a request whose length is known, for whoever has a place already.
pub(crate) async fn fill(from: &mut BodyDataStream, size: usize) -> Result<Vec<u8>, Broken> {
    let mut coming = Coming::new(from);
    let mut bytes = Vec::with_capacity(size);
    while let Some(more) = coming.next().await? {
        if bytes.len() + more.len() > size {
            return Err(Broken::TooLarge);
        }
        bytes.extend_from_slice(&more);
    }
    Ok(bytes)
}

/// Reads up to so many bytes and throws them away. An answer can get lost if the connection
/// ends before the request was read.
pub(crate) async fn drain(from: &mut BodyDataStream, most: usize) {
    let mut coming = Coming::new(from);
    let mut read = 0;
    while read <= most
        && let Ok(Some(bytes)) = coming.next().await
    {
        read += bytes.len();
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
///
/// Each piece has to go before the ones after it can come, as a connection lets go of what it has
/// written. Whoever collects the whole body keeps them, which looks like a reader that has stopped.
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

/// Reads all of it as a connection does. `axum::body::to_bytes` keeps every piece until the end,
/// so the third one of a [`tap`] never comes.
#[cfg(test)]
pub(crate) async fn read_all(body: Body) -> Result<Vec<u8>, axum::Error> {
    let mut from = body.into_data_stream();
    let mut read = Vec::new();
    while let Some(piece) = from.next().await {
        read.extend_from_slice(&piece?);
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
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

    /// How many places visitors get who come from these addresses, one after the other.
    async fn places(seats: &Seats, from: impl Iterator<Item = String>) -> Vec<Seat> {
        let mut taken = Vec::new();
        for ip in from {
            let address = Address::new(ip.parse().unwrap());
            let soon = timeout(Duration::from_millis(20), seats.take_from(&address)).await;
            taken.extend(soon.ok().map(Result::unwrap));
        }
        taken
    }

    #[tokio::test]
    async fn many_addresses_of_one_customer_share_their_places() {
        // A new /64 each time, and it is the /56 and the /48 around them that run out.
        let in_56 = |n: u32| format!("2001:db8:1:2{n:02x}::1");
        let in_48 = |n: u32| format!("2001:db8:1:{n:x}00::1");
        let seats = Seats::new(32, 2);
        assert_eq!(places(&seats, (0..6).map(in_56)).await.len(), 4);
        let taken = places(&seats, (0..12).map(in_48)).await;
        assert_eq!(taken.len(), 8);
        // Nobody else waits for them, and their places come back.
        let other = || (0..3).map(|n| format!("2001:db8:2:3::{n}"));
        assert_eq!(places(&seats, other()).await.len(), 2);
        let old = || (0..3).map(|_| "9.9.9.9".to_owned());
        assert_eq!(places(&seats, old()).await.len(), 2);
        assert!(places(&seats, (20..21).map(in_48)).await.is_empty());
        drop(taken);
        assert_eq!(places(&seats, (20..21).map(in_48)).await.len(), 1);
    }

    #[tokio::test]
    async fn no_network_has_all_of_the_places() {
        // Four times as many as one person would be all sixteen.
        let seats = Seats::new(16, 4);
        let taken = places(&seats, (0..16).map(|n| format!("2001:db8:1:{n:x}00::1"))).await;
        assert_eq!(taken.len(), 12);
        assert!(seats.take("mira").await.is_ok());
        // A large request of a visitor counts in the same way.
        let sends = async |ip: &str| {
            let address = Address::new(ip.parse().unwrap());
            let body = Body::from(vec![7; 2 * SMALL]);
            let sent = collect(body, 2 * SMALL, &seats, Who::From(&address));
            timeout(Duration::from_millis(50), sent).await.is_ok()
        };
        assert!(!sends("2001:db8:1:ff00::1").await);
        assert!(sends("2001:db8:2::1").await);
    }

    #[tokio::test]
    async fn strangers_take_no_place_of_people_who_signed_in() {
        let seats = Seats::new(4, 2).with_visitors(4);
        // From as many networks as it takes.
        let strangers = || (0..9).map(|n| format!("203.0.113.{n}"));
        let taken = places(&seats, strangers()).await;
        assert_eq!(taken.len(), 4);
        let soon = |who| timeout(Duration::from_millis(50), seats.take(who));
        let mut own = Vec::new();
        for who in ["mira", "mira", "theo", "theo"] {
            own.push(soon(who).await.expect("a stranger has it").unwrap());
        }
        assert!(soon("sam").await.is_err(), "these are all");
        // And the other way round.
        drop(taken);
        assert_eq!(places(&seats, strangers()).await.len(), 4);
    }

    /// Sends these pieces, and then nothing more, without an end.
    fn stops_after(pieces: usize) -> Body {
        let sent = stream::iter((0..pieces).map(|_| Ok::<_, io::Error>(vec![7_u8; PIECE])));
        Body::from_stream(sent.chain(stream::pending()))
    }

    #[tokio::test]
    async fn only_what_is_large_waits_for_a_place() {
        let seats = Seats::new(1, 1);
        let taken = seats.take("theo").await.unwrap();
        let mira = Who::One("mira");
        let send = |size: usize| collect(Body::from(vec![7; size]), 3 * SMALL, &seats, mira);
        let small = send(SMALL).await.unwrap();
        assert_eq!((small.bytes.len(), small.place.is_none()), (SMALL, true));
        let soon = timeout(Duration::from_millis(50), send(SMALL + 1)).await;
        assert!(soon.is_err(), "it has no place yet");
        drop(taken);
        let large = send(3 * SMALL).await.unwrap();
        assert_eq!(large.bytes.len(), 3 * SMALL);
        // The place is taken for as long as the bytes are there.
        assert!(large.place.is_some());
        let soon = timeout(Duration::from_millis(50), seats.take("theo")).await;
        assert!(soon.is_err());
        drop(large);
        assert_eq!(send(3 * SMALL + 1).await.err(), Some(Broken::TooLarge));
        assert!(seats.take("theo").await.is_ok());
    }

    #[tokio::test]
    async fn whoever_stops_sending_loses_the_place() {
        let seats = Seats::new(1, 1);
        let begun = Instant::now();
        let sent = collect(stops_after(3), 10 * PIECE, &seats, Who::One("mira")).await;
        assert_eq!(sent.err(), Some(Broken::Gone));
        assert!(begun.elapsed() >= STALLED);
        assert!(seats.take("theo").await.is_ok());
    }

    /// Sends so much at once, and then a byte now and then, without an end.
    fn drips_after(size: usize) -> Body {
        let first = stream::iter([Ok::<_, io::Error>(vec![7_u8; size])]);
        let drops = stream::repeat(()).then(|()| async {
            tokio::time::sleep(STALLED / 6).await;
            Ok(vec![7_u8])
        });
        Body::from_stream(first.chain(drops))
    }

    #[tokio::test]
    async fn a_byte_now_and_then_keeps_no_place() {
        let seats = Seats::new(1, 1);
        let size = SMALL + 1024;
        let sent = collect(drips_after(size), 10 * PIECE, &seats, Who::One("mira"));
        let sent = timeout(3 * STALLED, sent).await.expect("it goes on");
        assert_eq!(sent.err(), Some(Broken::Gone));
        assert!(seats.take("theo").await.is_ok());
        // The same for a part of an upload.
        let mut from = drips_after(size).into_data_stream();
        let filled = timeout(3 * STALLED, fill(&mut from, 10 * PIECE)).await;
        assert_eq!(filled.expect("it goes on").err(), Some(Broken::Gone));
    }

    #[tokio::test]
    async fn a_slow_connection_may_take_its_time_for_all_of_it() {
        let seats = Seats::new(1, 1);
        let slow = stream::iter(0..3).then(|_| async {
            tokio::time::sleep(STALLED / 2).await;
            Ok::<_, io::Error>(vec![7_u8; PIECE])
        });
        let sent = collect(
            Body::from_stream(slow),
            10 * PIECE,
            &seats,
            Who::One("mira"),
        );
        assert_eq!(sent.await.unwrap().bytes.len(), 3 * PIECE);
    }

    #[tokio::test]
    async fn whoever_reads_gets_everything_in_order() {
        let (tap, body) = tap();
        let part: Vec<u8> = (0..5 * PIECE + 3).map(|at| (at / 1000) as u8).collect();
        let sent = part.clone();
        let pours = tokio::spawn(async move { tap.pour(&sent).await });
        let found = read_all(body).await.unwrap();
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
