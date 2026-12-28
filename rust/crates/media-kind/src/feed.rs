//! Answers a player that asks for several pieces of a file at once, as AVFoundation does. Somebody
//! who drags the slider makes it ask for one place after the other, and take each question back.
//! One thread has all of them, so there are never more, however long a part takes.

use std::{
    mem,
    ops::Range,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use crate::Reader;

/// So much goes to a question at once, and so much before it has to wait a little between two of
/// them. A player says that it has enough by taking its question back, and needs a moment for that.
const ONCE: usize = 256 * 1024;
const AT_FIRST: u64 = 8 * 1024 * 1024;
const A_LITTLE: Duration = Duration::from_millis(5);

/// What a player wants to have. Everything but the range is called on the feed's own thread.
pub trait Question: Send + 'static {
    /// From where to where in the file.
    fn range(&self) -> Range<u64>;
    /// The player doesn't want it any more. Then it is only dropped.
    fn is_cancelled(&self) -> bool;
    /// The next bytes, in their order.
    fn give(&self, bytes: &[u8]);
    /// That was all of it, or the rest never comes.
    fn end(self, is_whole: bool);
}

struct Open<Q> {
    question: Q,
    from: u64,
    at: u64,
    end: u64,
}

struct Desk<Q> {
    new: Vec<Open<Q>>,
    /// The thread is there, and looks here before it goes.
    is_staffed: bool,
    #[cfg(test)]
    threads: usize,
}

pub struct Feed<Q> {
    reader: Reader,
    desk: Arc<Mutex<Desk<Q>>>,
}

fn lock<Q>(desk: &Mutex<Desk<Q>>) -> MutexGuard<'_, Desk<Q>> {
    desk.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<Q: Question> Feed<Q> {
    pub fn new(reader: Reader) -> Self {
        Self {
            reader,
            desk: Arc::new(Mutex::new(Desk {
                new: vec![],
                is_staffed: false,
                #[cfg(test)]
                threads: 0,
            })),
        }
    }

    pub fn size(&self) -> u64 {
        self.reader.size()
    }

    /// Takes a question, whose place comes before those of the others. It never waits. False if
    /// the system has no thread for it.
    pub fn ask(&self, question: Q) -> bool {
        let Range { start, end } = question.range();
        let end = end.min(self.reader.size());
        let open = Open {
            question,
            from: start,
            at: start,
            end,
        };
        let mut desk = lock(&self.desk);
        desk.new.push(open);
        if !desk.is_staffed {
            let (reader, own) = (self.reader.clone(), Arc::clone(&self.desk));
            let thread = thread::Builder::new().name("player file".into());
            if thread.spawn(move || serve(&reader, &own)).is_err() {
                desk.new.pop();
                return false;
            }
            desk.is_staffed = true;
            #[cfg(test)]
            {
                desk.threads += 1;
            }
        }
        drop(desk);
        self.reader.turn();
        true
    }

    /// The player has taken a question back. Nobody waits for its part from now on.
    pub fn cancelled(&self) {
        self.reader.turn();
    }
}

fn serve<Q: Question>(reader: &Reader, desk: &Mutex<Desk<Q>>) {
    let mut open: Vec<Open<Q>> = vec![];
    let mut bytes = vec![0; ONCE];
    loop {
        // Before anything is looked at, so that no change after this is missed.
        let turn = reader.turns();
        {
            let mut desk = lock(desk);
            open.append(&mut desk.new);
            open.retain(|one| !one.question.is_cancelled());
            if open.is_empty() {
                desk.is_staffed = false;
                return;
            }
        }
        let Some(moves) = go_on(reader, &mut open, &mut bytes) else {
            return give_up(open, desk);
        };
        if moves {
            if open.iter().any(|one| one.at - one.from > AT_FIRST) {
                thread::sleep(A_LITTLE);
            }
            continue;
        }
        let places: Vec<u64> = open.iter().map(|one| one.at).collect();
        if reader.wait_for(&places, turn).is_err() {
            return give_up(open, desk);
        }
    }
}

/// Gives each question what is here, the newest first. Whether anything was. Nothing if the player
/// has gone, or the copy can't be read.
fn go_on<Q: Question>(reader: &Reader, open: &mut Vec<Open<Q>>, bytes: &mut [u8]) -> Option<bool> {
    let mut moves = false;
    for at in (0..open.len()).rev() {
        let one = &mut open[at];
        let most = usize::try_from(one.end.saturating_sub(one.at)).unwrap_or(usize::MAX);
        let most = most.min(bytes.len());
        let count = reader.here(one.at, &mut bytes[..most]).ok()?;
        if one.question.is_cancelled() {
            open.remove(at);
            moves = true;
            continue;
        }
        if count > 0 {
            one.question.give(&bytes[..count]);
            one.at += count as u64;
            moves = true;
        }
        if one.at >= one.end {
            open.remove(at).question.end(true);
            moves = true;
        }
    }
    Some(moves)
}

fn give_up<Q: Question>(mut open: Vec<Open<Q>>, desk: &Mutex<Desk<Q>>) {
    {
        let mut desk = lock(desk);
        open.append(&mut mem::take(&mut desk.new));
        desk.is_staffed = false;
    }
    for one in open {
        if !one.question.is_cancelled() {
            one.question.end(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    };

    use super::*;
    use crate::coming::fixtures::{coming, put, until};

    /// What a player hears of its question.
    #[derive(Debug, PartialEq)]
    enum Says {
        Bytes(Vec<u8>),
        End(bool),
    }

    struct Asks {
        range: Range<u64>,
        /// The player has one too, so whoever counts them knows when this is dropped.
        is_over: Arc<AtomicBool>,
        says: Sender<Says>,
    }

    impl Question for Asks {
        fn range(&self) -> Range<u64> {
            self.range.clone()
        }

        fn is_cancelled(&self) -> bool {
            self.is_over.load(Relaxed)
        }

        fn give(&self, bytes: &[u8]) {
            let _ = self.says.send(Says::Bytes(bytes.to_vec()));
        }

        fn end(self, is_whole: bool) {
            let _ = self.says.send(Says::End(is_whole));
        }
    }

    fn asks(feed: &Feed<Asks>, range: Range<u64>) -> (Arc<AtomicBool>, Receiver<Says>) {
        let (says, said) = channel();
        let is_over = Arc::new(AtomicBool::new(false));
        let question = Asks {
            range,
            is_over: Arc::clone(&is_over),
            says,
        };
        assert!(feed.ask(question));
        (is_over, said)
    }

    fn all(said: &Receiver<Says>) -> Vec<u8> {
        let mut all = vec![];
        loop {
            match said.recv_timeout(Duration::from_secs(20)).unwrap() {
                Says::Bytes(bytes) => all.extend(bytes),
                Says::End(is_whole) => {
                    assert!(is_whole);
                    return all;
                }
            }
        }
    }

    /// Somebody drags the slider through a film of which nothing comes.
    #[test]
    fn many_places_need_one_thread_and_leave_nothing_behind() {
        const PLACES: u64 = 300;
        let film: Vec<u8> = (0..PLACES).map(|at| at as u8).collect();
        let (coming, _place) = coming("drags", film.len(), 1);
        let (reader, _leash) = coming.open();
        let feed = Feed::new(reader);
        let mut old = vec![];
        for place in 1..PLACES - 1 {
            let (is_over, said) = asks(&feed, place..PLACES);
            until(|| coming.next() == Some(place));
            is_over.store(true, Relaxed);
            feed.cancelled();
            old.push((is_over, said));
        }
        // Each of them went without waiting for its part.
        until(|| old.iter().all(|(one, _)| Arc::strong_count(one) == 1));
        assert!(old.iter().all(|(_, said)| said.try_recv().is_err()));
        until(|| !lock(&feed.desk).is_staffed);
        let threads = lock(&feed.desk).threads;
        assert!(threads < PLACES as usize, "{threads}");

        // Without a moment between them there is only one thread, and the last place comes first.
        let before = threads;
        let (_first, _) = asks(&feed, 0..1);
        let mut last = None;
        for place in 1..PLACES - 1 {
            if let Some((is_over, _)) = last.replace(asks(&feed, place..place + 2)) {
                is_over.store(true, Relaxed);
                feed.cancelled();
            }
        }
        until(|| coming.next() == Some(PLACES - 2));
        assert_eq!(lock(&feed.desk).threads, before + 1);
        put(&coming, &film, PLACES - 2);
        put(&coming, &film, PLACES - 1);
        let (_, said) = last.unwrap();
        assert_eq!(all(&said), film[PLACES as usize - 2..]);
    }

    #[test]
    fn several_questions_are_answered_side_by_side() {
        let film: Vec<u8> = (0..40).collect();
        let (coming, _place) = coming("beside", film.len(), 10);
        let (reader, leash) = coming.open();
        let feed = Feed::new(reader);
        let (_a, start) = asks(&feed, 0..15);
        let (_b, end) = asks(&feed, 35..99);
        until(|| coming.next() == Some(30));
        put(&coming, &film, 30);
        // The older one still waits, and holds nobody up.
        assert_eq!(all(&end), film[35..]);
        put(&coming, &film, 0);
        put(&coming, &film, 10);
        assert_eq!(all(&start), film[..15]);
        // Nothing at all is wanted.
        let (_c, none) = asks(&feed, 40..40);
        assert!(all(&none).is_empty());
        // The player ends, and whoever waits hears of it.
        let (_d, waits) = asks(&feed, 20..22);
        until(|| coming.next() == Some(20));
        drop(leash);
        let last = waits.recv_timeout(Duration::from_secs(20));
        assert_eq!(last, Ok(Says::End(false)));
    }
}
