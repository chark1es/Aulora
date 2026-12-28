//! One running app per person. A second start, such as from a link in the
//! browser, hands its link to the first one and ends. macOS does this itself.
//!
//! The first app holds a lock file for as long as it runs and listens on the
//! loopback interface. Every message carries a random token from a file that
//! only this person can read, so other people on the computer and web pages
//! can't send any. All a message can do is show the app or open a link.
use crate::{Event, report};
use async_channel::Sender;
use aulora_workspace::MAX_LINK;
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// Longer than a token and any valid link.
const MAX_MESSAGE: usize = MAX_LINK + 64;
/// How long one message may take, however slowly it comes in.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long to wait for the answer. A stuck sender can be before this one.
const ANSWER: Duration = Duration::from_millis(1500);
/// How long to look whether the app has handled a message. It can be busy, for
/// instance with opening its first window, and handles it then.
const HANDLED: Duration = Duration::from_millis(300);
/// How long to try before going on without the first app.
const GIVE_UP: Duration = Duration::from_secs(3);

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

/// Becomes the first app, or hands `link` to the one that is. After an error
/// another app has the lock, so this one must not write any files.
pub fn start(dir: &Path, link: Option<&str>, events: Sender<Event>) -> io::Result<Start> {
    fs::create_dir_all(dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))?;
    let address = dir.join("instance");
    match lock.try_lock() {
        Ok(()) => return Ok(first(Lock(lock), &address, events)),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => return Err(error),
    }
    // The first app can still be starting, or just be ending.
    let started = Instant::now();
    loop {
        let error = match hand_over(&address, link) {
            Ok(()) => return Ok(Start::HandedOver),
            Err(error) => error,
        };
        if started.elapsed() > GIVE_UP {
            return Err(error);
        }
        thread::sleep(Duration::from_millis(100));
        if lock.try_lock().is_ok() {
            return Ok(first(Lock(lock), &address, events));
        }
    }
}

/// The lock is what counts. Without a listener, a later start can't hand
/// anything over, but it still leaves the files alone.
fn first(lock: Lock, address: &Path, events: Sender<Event>) -> Start {
    if let Err(error) = listen(address, events) {
        report("instance", format!("Could not listen for links: {error}"));
    }
    Start::First(lock)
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

/// The first line, without its end. `None` if it is too long or not complete
/// within [`PATIENCE`], also if it comes in one byte at a time.
fn read_line(mut stream: &TcpStream) -> io::Result<Option<String>> {
    let deadline = Instant::now() + PATIENCE;
    let mut line = Vec::new();
    let mut part = [0; 512];
    while line.len() <= MAX_MESSAGE {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        stream.set_read_timeout(Some(left))?;
        let count = stream.read(&mut part)?;
        if count == 0 {
            break;
        }
        line.extend_from_slice(&part[..count]);
        if let Some(end) = line.iter().position(|byte| *byte == b'\n') {
            line.truncate(end);
            return Ok(String::from_utf8(line).ok());
        }
    }
    Ok(None)
}

/// Reads `token link\n` or `token\n`, passes the event on and answers `ok`. In
/// this order, because the sender ends once it has the answer: an app that is
/// closing must not say `ok` to a link that it won't open.
fn receive(mut stream: TcpStream, token: &str, events: &Sender<Event>) -> io::Result<()> {
    stream.set_write_timeout(Some(PATIENCE))?;
    let Some(line) = read_line(&stream)? else {
        return Ok(());
    };
    let (sent, link) = line.split_once(' ').unwrap_or((&line, ""));
    if !same(sent, token) {
        return Ok(());
    }
    let event = if link.is_empty() {
        Event::Show
    } else {
        Event::Open(link.to_owned())
    };
    let closing = || io::Error::from(io::ErrorKind::BrokenPipe);
    events.send_blocking(event).map_err(|_| closing())?;
    // The app closes the channel when it begins to end, and whatever is still
    // in it then is lost.
    let sent = Instant::now();
    while !events.is_empty() && sent.elapsed() < HANDLED {
        if events.is_closed() {
            return Err(closing());
        }
        thread::sleep(Duration::from_millis(5));
    }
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
    stream.set_read_timeout(Some(ANSWER))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    // The app would refuse any other link anyway, so just show it.
    let link = link.filter(|link| link.len() <= MAX_LINK && !link.contains(['\n', '\r']));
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
    fn a_link_that_is_no_use_still_shows_the_first_app() {
        let scratch = Scratch::new("useless");
        let (_lock, received) = scratch.first();
        let long = format!("aulora://open/RS/{}", "x".repeat(5000));
        for link in [long.as_str(), "aulora://open/RS/a\nb"] {
            let (events, _) = unbounded();
            let second = start(&scratch.0, Some(link), events).unwrap();
            assert!(matches!(second, Start::HandedOver));
            assert_eq!(received.recv_blocking().unwrap(), Event::Show);
        }
        // The longest useful one arrives as it is.
        let link = format!("aulora://open/RS/{}", "x".repeat(MAX_LINK - 17));
        let (events, _) = unbounded();
        start(&scratch.0, Some(&link), events).unwrap();
        assert_eq!(received.recv_blocking().unwrap(), Event::Open(link));
    }

    #[test]
    fn a_sender_that_never_finishes_holds_up_others_only_briefly() {
        let scratch = Scratch::new("slow");
        let (_lock, received) = scratch.first();
        let saved = fs::read_to_string(scratch.0.join("instance")).unwrap();
        let port: u16 = saved.split_once(' ').unwrap().0.parse().unwrap();
        let mut slow = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let sending = thread::spawn(move || {
            for _ in 0..60 {
                // Fails once the listener has had enough.
                if slow.write_all(b"x").is_err() {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
        let link = "aulora://open/RS/drive";
        assert!(hand_over(&scratch.0.join("instance"), Some(link)).is_ok());
        assert_eq!(received.recv_blocking().unwrap(), Event::Open(link.into()));
        sending.join().unwrap();
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn without_an_answer_the_lock_still_has_one_owner() {
        let scratch = Scratch::new("deaf");
        fs::create_dir_all(&scratch.0).unwrap();
        // An app that has the files, and doesn't hear.
        let deaf = File::create(scratch.0.join("instance.lock")).unwrap();
        deaf.try_lock().unwrap();
        let (events, _received) = unbounded();
        assert!(start(&scratch.0, None, events).is_err());
        drop(deaf);
        // One that can't listen keeps the lock all the same.
        fs::create_dir_all(scratch.0.join("instance/blocker")).unwrap();
        let (lock, _received) = scratch.first();
        let (events, _received) = unbounded();
        assert!(start(&scratch.0, None, events).is_err());
        drop(lock);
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
    fn a_link_that_the_closing_app_never_opens_is_not_taken() {
        let scratch = Scratch::new("ending");
        let (_lock, received) = scratch.first();
        let ending = thread::spawn(move || {
            while received.is_empty() {
                thread::sleep(Duration::from_millis(1));
            }
            // It begins to end with the link still waiting.
            received.close();
            received
        });
        let link = Some("aulora://open/RS/drive");
        assert!(hand_over(&scratch.0.join("instance"), link).is_err());
        assert_eq!(ending.join().unwrap().len(), 1);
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
