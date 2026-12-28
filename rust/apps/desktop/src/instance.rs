//! One running app per person. A second start, such as from a link in the
//! browser, hands its link to the first one and ends. macOS does this itself.
//!
//! The first app holds a lock file for as long as it runs and listens on the
//! loopback interface. Every message carries a random token from a file that
//! only this person can read, so other people on the computer and web pages
//! can't send any. All a message can do is show the app or open a link.
use crate::{Event, report};
use async_channel::{Receiver, Sender};
use aulora_workspace::MAX_LINK;
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// Longer than a token, an activation token and any valid link.
const MAX_MESSAGE: usize = MAX_LINK + 64 + MAX_ACTIVATION;
/// Compositors use a number or a UUID, and launchers a line with the time.
const MAX_ACTIVATION: usize = 256;
/// How long one message may take, however slowly it comes in.
const PATIENCE: Duration = Duration::from_millis(500);
/// How two builds talk to each other. It comes first in the file and in every
/// message, so that a later build can tell what the other one understands.
const FORMAT: &str = "1";
/// How long the app has to take a message. It can be busy, for instance with
/// opening its first window.
const BUSY: Duration = Duration::from_secs(5);
/// How long to wait for the answer. Stuck senders can be before this one.
const ANSWER: Duration = Duration::from_secs(7);
/// How long to try before going on without the first app.
const GIVE_UP: Duration = Duration::from_secs(3);

/// What another start asks for. That start ends once this app has taken it, and
/// otherwise does it itself, so exactly one of the two does.
pub struct Handed {
    event: Event,
    /// What lets a Wayland window come to the front for it.
    pub activation: Option<String>,
    /// Set by whichever side decides first.
    decided: Arc<AtomicBool>,
    taken: mpsc::SyncSender<()>,
}

/// The other side of [`Handed`].
pub(crate) struct Waiting {
    decided: Arc<AtomicBool>,
    taken: mpsc::Receiver<()>,
}

pub(crate) fn handed(event: Event, activation: Option<String>) -> (Handed, Waiting) {
    let (taken, answer) = mpsc::sync_channel(1);
    let decided = Arc::new(AtomicBool::new(false));
    let handed = Handed {
        event,
        activation,
        decided: decided.clone(),
        taken,
    };
    let waiting = Waiting {
        decided,
        taken: answer,
    };
    (handed, waiting)
}

impl Handed {
    /// Call this right before doing what it says. `None` if the other start has
    /// given up and does it. Dropping it instead tells the other start so.
    pub fn take(self) -> Option<Event> {
        if self.decided.swap(true, Ordering::SeqCst) {
            return None;
        }
        let _ = self.taken.send(());
        Some(self.event)
    }
}

impl Waiting {
    /// Waits for the answer. After a no, the other app never takes it.
    pub(crate) fn taken_within(self, patience: Duration) -> bool {
        match self.taken.recv_timeout(patience) {
            Ok(()) => true,
            Err(mpsc::RecvTimeoutError::Disconnected) => false,
            // The app can take it at this very moment.
            Err(mpsc::RecvTimeoutError::Timeout) => self.decided.swap(true, Ordering::SeqCst),
        }
    }
}

/// Tells every start that still waits to go on by itself, because this app
/// ends.
pub fn refuse(handed: &Receiver<Handed>) {
    handed.close();
    while handed.try_recv().is_ok() {}
}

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
pub fn start(dir: &Path, link: Option<&str>, events: Sender<Handed>) -> io::Result<Start> {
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
        let error = match hand_over(&address, link, given_activation().as_deref()) {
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

/// The token that a launcher or a browser gives to the program it starts. If
/// this turns out to be the first app, GPUI uses it instead.
fn given_activation() -> Option<String> {
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    token.filter(|it| cfg!(target_os = "linux") && is_activation(it))
}

fn is_activation(token: &str) -> bool {
    (1..=MAX_ACTIVATION).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
}

/// The lock is what counts. Without a listener, a later start can't hand
/// anything over, but it still leaves the files alone.
fn first(lock: Lock, address: &Path, events: Sender<Handed>) -> Start {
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

fn listen(address: &Path, events: Sender<Handed>) -> io::Result<()> {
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
        .write_all(format!("{FORMAT} {port} {token}\n").as_bytes())?;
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

/// Reads `format token activation link\n`, where the last two can be `-`, passes the event on and answers `ok` once
/// the app has taken it. The sender ends with that answer, so an app that is
/// closing must not say `ok` to a link that it won't open.
fn receive(mut stream: TcpStream, token: &str, events: &Sender<Handed>) -> io::Result<()> {
    stream.set_write_timeout(Some(PATIENCE))?;
    let Some(line) = read_line(&stream)? else {
        return Ok(());
    };
    let Some((FORMAT, line)) = line.split_once(' ') else {
        return Ok(());
    };
    let (sent, rest) = line.split_once(' ').unwrap_or((line, ""));
    if !same(sent, token) {
        return Ok(());
    }
    let (activation, link) = rest.split_once(' ').unwrap_or(("-", "-"));
    let activation = Some(activation).filter(|it| *it != "-" && is_activation(it));
    let event = if link == "-" {
        Event::Show
    } else {
        Event::Open(link.to_owned())
    };
    let (handed, waiting) = handed(event, activation.map(Into::into));
    events
        .send_blocking(handed)
        .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
    // The next message doesn't have to wait for the app. Only this person's own
    // programs have the token, so there are few of these.
    thread::Builder::new()
        .name("instance-answer".into())
        .spawn(move || {
            if waiting.taken_within(BUSY) {
                // The sender can have been stopped since.
                let _ = stream.write_all(b"ok\n");
            }
        })?;
    Ok(())
}

/// Takes as long for a wrong token as for the right one.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

fn hand_over(address: &Path, link: Option<&str>, activation: Option<&str>) -> io::Result<()> {
    let saved = fs::read_to_string(address)?;
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let Some((FORMAT, saved)) = saved.trim_end().split_once(' ') else {
        return Err(bad());
    };
    let (port, token) = saved.split_once(' ').ok_or_else(bad)?;
    let port = port.parse().map_err(|_| bad())?;
    let to = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&to, PATIENCE)?;
    stream.set_read_timeout(Some(ANSWER))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    // The app would refuse any other link anyway, so just show it.
    let link = link.filter(|link| link.len() <= MAX_LINK && !link.contains(['\n', '\r']));
    let (link, activation) = (link.unwrap_or("-"), activation.unwrap_or("-"));
    let message = format!("{FORMAT} {token} {activation} {link}\n");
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
    use async_channel::unbounded;

    /// An app that takes whatever comes, and what it has taken.
    fn desktop() -> (Sender<Handed>, Receiver<Event>) {
        let (handing, handed) = unbounded::<Handed>();
        let (events, received) = unbounded();
        thread::spawn(move || {
            while let Ok(it) = handed.recv_blocking() {
                if it
                    .take()
                    .is_some_and(|it| events.send_blocking(it).is_err())
                {
                    break;
                }
            }
        });
        (handing, received)
    }

    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new(test: &str) -> Self {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(format!("instance-{test}-{}", std::process::id()));
            Self(dir)
        }
        fn first(&self) -> (Lock, Receiver<Event>) {
            let (handing, received) = desktop();
            (self.claim(handing), received)
        }
        fn claim(&self, handing: Sender<Handed>) -> Lock {
            match start(&self.0, None, handing).unwrap() {
                Start::First(lock) => lock,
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
        let port: u16 = saved.split(' ').nth(1).unwrap().parse().unwrap();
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
        assert!(hand_over(&scratch.0.join("instance"), Some(link), None).is_ok());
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
        let (handing, handed) = unbounded();
        let lock = scratch.claim(handing);
        let link = Some("aulora://open/RS/drive");
        // It still listens, but nothing reads its events any more.
        drop(handed);
        assert!(hand_over(&scratch.0.join("instance"), link, None).is_err());
        // So whoever brings the link becomes the first app and opens it.
        drop(lock);
        let (events, _received) = unbounded();
        let next = start(&scratch.0, link, events).unwrap();
        assert!(matches!(next, Start::First(_)));
    }

    #[test]
    fn a_link_that_the_closing_app_never_opens_is_not_taken() {
        let scratch = Scratch::new("ending");
        let (handing, handed) = unbounded();
        let _lock = scratch.claim(handing);
        let ending = thread::spawn(move || {
            while handed.is_empty() {
                thread::sleep(Duration::from_millis(1));
            }
            // It begins to end with the link still waiting.
            refuse(&handed);
        });
        let link = Some("aulora://open/RS/drive");
        let asked = Instant::now();
        assert!(hand_over(&scratch.0.join("instance"), link, None).is_err());
        assert!(asked.elapsed() < BUSY, "the answer came at once");
        ending.join().unwrap();
    }

    /// Saying `ok` for an app that hasn't got to the link would lose it if the
    /// app ended first.
    #[test]
    fn a_busy_app_answers_only_once_it_takes_the_link() {
        let scratch = Scratch::new("busy");
        let (handing, handed) = unbounded::<Handed>();
        let _lock = scratch.claim(handing);
        let taken = Arc::new(AtomicBool::new(false));
        let taking = taken.clone();
        let busy = thread::spawn(move || {
            let link = handed.recv_blocking().unwrap();
            thread::sleep(Duration::from_millis(600));
            taking.store(true, Ordering::SeqCst);
            link.take()
        });
        let link = "aulora://open/RS/drive";
        assert!(hand_over(&scratch.0.join("instance"), Some(link), None).is_ok());
        assert!(taken.load(Ordering::SeqCst));
        assert_eq!(busy.join().unwrap(), Some(Event::Open(link.into())));
    }

    #[test]
    fn a_link_brings_what_lets_its_window_come_forward() {
        let scratch = Scratch::new("activation");
        let (handing, handed) = unbounded::<Handed>();
        let _lock = scratch.claim(handing);
        let first = thread::spawn(move || {
            let next = || {
                let handed = handed.recv_blocking().unwrap();
                (handed.activation.clone(), handed.take().unwrap())
            };
            [next(), next(), next()]
        });
        let link = "aulora://open/RS/drive";
        let long = "x".repeat(MAX_ACTIVATION + 1);
        for (link, token) in [
            (Some(link), "a-token"),
            (None, "a-token"),
            (Some(link), long.as_str()),
        ] {
            hand_over(&scratch.0.join("instance"), link, Some(token)).unwrap();
        }
        let (open, token) = (Event::Open(link.into()), Some("a-token".to_owned()));
        assert_eq!(
            first.join().unwrap(),
            [
                (token.clone(), open.clone()),
                (token, Event::Show),
                (None, open)
            ]
        );
        for bad in ["", "two words", "a\nline", "é"] {
            assert!(!is_activation(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_link_is_opened_by_one_of_the_two() {
        let (taken, waiting) = handed(Event::Show, None);
        assert_eq!(taken.take(), Some(Event::Show));
        assert!(waiting.taken_within(Duration::ZERO));
        // Whoever gave up opens it, so the app must not, however late.
        let (late, waiting) = handed(Event::Show, None);
        assert!(!waiting.taken_within(Duration::ZERO));
        assert_eq!(late.take(), None);
        let (dropped, waiting) = handed(Event::Show, None);
        drop(dropped);
        assert!(!waiting.taken_within(BUSY));
    }

    #[test]
    fn two_at_once_still_end_up_as_one() {
        let scratch = Scratch::new("race");
        let dir = &scratch.0;
        let starts: Vec<_> = thread::scope(|scope| {
            let running: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(move || {
                        let (handing, received) = desktop();
                        let link = Some("aulora://open/RS/notes");
                        (start(dir, link, handing), received)
                    })
                })
                .collect();
            running.into_iter().map(|it| it.join().unwrap()).collect()
        });
        let first = |start: &io::Result<Start>| matches!(start, Ok(Start::First(_)));
        assert_eq!(starts.iter().filter(|(start, _)| first(start)).count(), 1);
        assert!(starts.iter().all(|(start, _)| start.is_ok()));
        let (_, received) = starts.iter().find(|(start, _)| first(start)).unwrap();
        for _ in 0..3 {
            let link = received.recv_blocking().unwrap();
            assert_eq!(link, Event::Open("aulora://open/RS/notes".into()));
        }
    }

    #[test]
    fn a_message_without_the_token_does_nothing() {
        let scratch = Scratch::new("token");
        let (_lock, received) = scratch.first();
        let saved = fs::read_to_string(scratch.0.join("instance")).unwrap();
        let words: Vec<_> = saved.trim_end().split(' ').collect();
        let [FORMAT, port, token] = words[..] else {
            panic!("{} words", words.len());
        };
        assert_eq!(token.len(), 32);
        let port: u16 = port.parse().unwrap();
        for message in [
            "aulora://open/RS/drive\n".to_owned(),
            format!("{FORMAT} {} - aulora://open/RS/drive\n", "0".repeat(32)),
            format!("{FORMAT} {token}0 - aulora://open/RS/drive\n"),
            // The right one, in a format that this build doesn't know.
            format!("2 {token} - aulora://open/RS/drive\n"),
            format!("{token} - aulora://open/RS/drive\n"),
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
