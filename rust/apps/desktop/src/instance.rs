//! One running app per person. A second start, such as from a link in the
//! browser, hands its link to the first one and ends. macOS does this itself.
//!
//! The first app holds a lock file for as long as it runs and listens on the
//! loopback interface. Every message carries a random token from a file that
//! only this person can read, so other people on the computer and web pages
//! can't send any. All a message can do is show the app or open a link.
use crate::Event;
use async_channel::Sender;
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::Duration,
};

/// Longer than a token and any valid link.
const MAX_MESSAGE: u64 = 2048;
const PATIENCE: Duration = Duration::from_millis(500);

pub enum Start {
    /// This is the first app. Keep the lock until it ends.
    First(#[allow(dead_code)] Lock),
    /// Another app took the message.
    HandedOver,
}

/// Says that this is the first app, until it is dropped.
pub struct Lock(File);

impl Drop for Lock {
    /// Closing the file isn't enough. A program that is being started holds a
    /// copy of every open file for a moment, and the lock with it.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Becomes the first app, or hands `link` to the one that is.
pub fn start(dir: &Path, link: Option<&str>, events: Sender<Event>) -> io::Result<Start> {
    fs::create_dir_all(dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))?;
    let address = dir.join("instance");
    match lock.try_lock() {
        Ok(()) => {
            let lock = Lock(lock);
            listen(&address, events)?;
            return Ok(Start::First(lock));
        }
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => return Err(error),
    }
    // The first app can still be starting, or just be ending.
    let mut last = io::Error::from(io::ErrorKind::TimedOut);
    for _ in 0..20 {
        match hand_over(&address, link) {
            Ok(()) => return Ok(Start::HandedOver),
            Err(error) => last = error,
        }
        thread::sleep(Duration::from_millis(100));
        if lock.try_lock().is_ok() {
            let lock = Lock(lock);
            listen(&address, events)?;
            return Ok(Start::First(lock));
        }
    }
    Err(last)
}

/// 128 bits that nobody can guess. The standard library seeds each
/// `RandomState` from the system's random source.
fn token() -> String {
    let word = || {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.finish()
    };
    format!("{:016x}{:016x}", word(), word())
}

fn listen(address: &Path, events: Sender<Event>) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = token();
    // Nobody may read an old, readable file before its mode changes.
    let _ = fs::remove_file(address);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let port = listener.local_addr()?.port();
    options
        .open(address)?
        .write_all(format!("{port} {token}\n").as_bytes())?;
    thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                // One at a time, each with a time limit, so a stuck sender
                // delays others by half a second at most.
                let _ = stream.and_then(|stream| receive(stream, &token, &events));
                if events.is_closed() {
                    break;
                }
            }
        })?;
    Ok(())
}

/// Reads `token link\n` or `token\n`, passes the event on and answers `ok`. In
/// this order, because the sender ends once it has the answer: an app that is
/// closing must not say `ok` to a link that it won't open.
fn receive(mut stream: TcpStream, token: &str, events: &Sender<Event>) -> io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_MESSAGE)).read_line(&mut line)?;
    let Some(line) = line.strip_suffix('\n') else {
        return Ok(());
    };
    let (sent, link) = line.split_once(' ').unwrap_or((line, ""));
    if !same(sent, token) {
        return Ok(());
    }
    let event = if link.is_empty() {
        Event::Show
    } else {
        Event::Open(link.to_owned())
    };
    events
        .send_blocking(event)
        .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
    stream.write_all(b"ok\n")
}

/// Takes as long for a wrong token as for the right one.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

fn hand_over(address: &Path, link: Option<&str>) -> io::Result<()> {
    let saved = fs::read_to_string(address)?;
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let (port, token) = saved.trim_end().split_once(' ').ok_or_else(bad)?;
    let port = port.parse().map_err(|_| bad())?;
    let to = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&to, PATIENCE)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let link = link.filter(|link| !link.contains(['\n', '\r']));
    let message = match link {
        Some(link) => format!("{token} {link}\n"),
        None => format!("{token}\n"),
    };
    stream.write_all(message.as_bytes())?;
    let mut answer = [0; 3];
    stream.read_exact(&mut answer)?;
    if &answer == b"ok\n" {
        Ok(())
    } else {
        Err(bad())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_channel::{Receiver, unbounded};

    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new(test: &str) -> Self {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(format!("instance-{test}-{}", std::process::id()));
            Self(dir)
        }
        fn first(&self) -> (Lock, Receiver<Event>) {
            let (events, received) = unbounded();
            match start(&self.0, None, events).unwrap() {
                Start::First(lock) => (lock, received),
                Start::HandedOver => panic!("nothing else is running"),
            }
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_second_start_hands_its_link_to_the_first() {
        let scratch = Scratch::new("second");
        let (lock, received) = scratch.first();
        for link in [Some("aulora://open/RS/drive"), None] {
            let (events, _) = unbounded();
            let second = start(&scratch.0, link, events).unwrap();
            assert!(matches!(second, Start::HandedOver));
            let expected = link.map_or(Event::Show, |link| Event::Open(link.into()));
            assert_eq!(received.recv_blocking().unwrap(), expected);
        }
        // The file it left behind doesn't stop the next one.
        drop(lock);
        scratch.first();
    }

    #[test]
    fn a_copy_of_the_lock_file_does_not_keep_the_place() {
        let scratch = Scratch::new("copy");
        let (lock, received) = scratch.first();
        // As a program that is being started has it.
        let _copy = lock.0.try_clone().unwrap();
        drop((lock, received));
        scratch.first();
    }

    #[test]
    fn an_app_that_is_closing_does_not_take_a_link() {
        let scratch = Scratch::new("closing");
        let (lock, received) = scratch.first();
        let link = Some("aulora://open/RS/drive");
        // It still listens, but nothing reads its events any more.
        drop(received);
        assert!(hand_over(&scratch.0.join("instance"), link).is_err());
        // So whoever brings the link becomes the first app and opens it.
        drop(lock);
        let (events, _received) = unbounded();
        let next = start(&scratch.0, link, events).unwrap();
        assert!(matches!(next, Start::First(_)));
    }

    #[test]
    fn two_at_once_still_end_up_as_one() {
        let scratch = Scratch::new("race");
        let dir = &scratch.0;
        let starts: Vec<_> = thread::scope(|scope| {
            let running: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(move || {
                        let (events, received) = unbounded();
                        (start(dir, Some("aulora://open/RS/notes"), events), received)
                    })
                })
                .collect();
            running.into_iter().map(|it| it.join().unwrap()).collect()
        });
        let first = |start: &io::Result<Start>| matches!(start, Ok(Start::First(_)));
        assert_eq!(starts.iter().filter(|(start, _)| first(start)).count(), 1);
        assert!(starts.iter().all(|(start, _)| start.is_ok()));
        let (_, received) = starts.iter().find(|(start, _)| first(start)).unwrap();
        let links = std::iter::from_fn(|| received.try_recv().ok()).count();
        assert_eq!(links, 3);
    }

    #[test]
    fn a_message_without_the_token_does_nothing() {
        let scratch = Scratch::new("token");
        let (_lock, received) = scratch.first();
        let saved = fs::read_to_string(scratch.0.join("instance")).unwrap();
        let (port, token) = saved.trim_end().split_once(' ').unwrap();
        assert_eq!(token.len(), 32);
        let port: u16 = port.parse().unwrap();
        for message in [
            "aulora://open/RS/drive\n".to_owned(),
            format!("{} aulora://open/RS/drive\n", "0".repeat(32)),
            format!("{token}0 aulora://open/RS/drive\n"),
            "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n".to_owned(),
            "x".repeat(10_000),
        ] {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            // The listener may hang up first, which is also a refusal.
            let _ = stream.write_all(message.as_bytes());
            let mut answer = Vec::new();
            let _ = stream.read_to_end(&mut answer);
            assert!(answer.is_empty());
        }
        assert!(received.try_recv().is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(scratch.0.join("instance"))
                .unwrap()
                .permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
    }
}
