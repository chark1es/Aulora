//! The app's side of one open file. Nothing that comes back is believed: the process has
//! read a file from a stranger, and could be anybody's by now.
use crate::{
    MOST_PAGES, MOST_SIDE,
    guard::Guard,
    process::{Ending, Running, Started, start},
    wire::{Answer, Area, Ask, Most, Reach, Refusal, Size, Text, encode, receive, send},
};
use std::{
    fmt,
    io::{self, PipeReader, PipeWriter},
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    time::{Duration, Instant},
};

const MOST: Most = Most {
    // The text of a page with the most letters, and every number of it written out.
    head: 64 << 20,
    body: (MOST_SIDE as u64) * (MOST_SIDE as u64) * 4,
};
/// How often the memory is looked at where the system doesn't limit it.
const LOOK: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// For the whole process, in MiB.
    pub memory: u64,
    /// For starting the process and opening the file.
    pub open: Duration,
    /// For one tile or the text of one page.
    pub answer: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 1024,
            open: Duration::from_secs(20),
            answer: Duration::from_secs(10),
        }
    }
}

/// Where the program and PDFium are, and what one process may use.
#[derive(Clone, Debug)]
pub struct Setup {
    pub worker: PathBuf,
    /// What tells a program that does other things too to call [`run_worker`](crate::run_worker).
    pub argument: Option<&'static str>,
    /// PDFium's library, by its whole path.
    pub library: PathBuf,
    /// A TrueType font, by its whole path, for text in Chinese, Japanese and Korean whose own
    /// font isn't in the file. Without one there are holes in the page.
    pub fallback: Option<PathBuf>,
    /// Another one, by its whole path, for single letters that a font lacks and whose own font
    /// isn't in the file, such as Greek, Cyrillic and Hebrew ones.
    pub letters: Option<PathBuf>,
    pub limits: Limits,
}

/// Why there is no answer. After anything but `No` the process is gone. Open the file
/// again, and leave out the page that did it.
#[derive(Debug)]
pub enum Fault {
    No(Refusal),
    TooSlow,
    TooMuchMemory,
    /// It crashed, or had no memory left where the system limits it.
    Ended,
    /// The system ended it for something that it may not do.
    Forbidden,
    /// This system can't close the process, so it never got the file.
    Unguarded,
    /// It answered something else than it was asked.
    Nonsense,
    /// PDFium isn't there or isn't the right one.
    Broken(String),
    Io(io::Error),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::No(why) => why.fmt(f),
            Self::TooSlow => f.write_str("this takes too long to draw"),
            Self::TooMuchMemory => f.write_str("this needs too much memory"),
            Self::Ended => f.write_str("the process that reads the file ended"),
            Self::Forbidden => f.write_str("the process that reads the file was stopped"),
            Self::Unguarded => f.write_str("this system can't close the process that reads files"),
            Self::Nonsense => f.write_str("the process that reads the file makes no sense"),
            Self::Broken(why) => f.write_str(why),
            Self::Io(e) => write!(f, "the process that reads the file: {e}"),
        }
    }
}

impl std::error::Error for Fault {}

/// Four bytes for each pixel, blue first, without gaps between lines and never transparent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// What the process couldn't do when it tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub no_files: bool,
    pub no_network: bool,
    pub no_programs: bool,
}

/// Why the clock ended the process.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Time,
    Memory,
}

struct Process {
    running: Running,
    input: PipeWriter,
    output: PipeReader,
    guard: Guard,
    memory: u64,
    /// The most memory that was seen, in bytes.
    most: AtomicU64,
    /// It was ended, or its answers can't be told apart any more.
    over: bool,
}

/// Waits until `done` is dropped, and ends the process if that takes too long.
fn watch(
    running: &Running,
    most: &AtomicU64,
    done: &Receiver<()>,
    time: Duration,
    memory: Option<u64>,
) -> Option<Stop> {
    let until = Instant::now() + time;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let wait = if memory.is_some() {
            left.min(LOOK)
        } else {
            left
        };
        if done.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
            return None;
        }
        if let Some(limit) = memory
            && let Some(now) = running.memory()
        {
            most.fetch_max(now, Relaxed);
            if now > limit << 20 {
                running.end();
                return Some(Stop::Memory);
            }
        }
        if Instant::now() >= until {
            running.end();
            return Some(Stop::Time);
        }
    }
}

impl Process {
    fn start(setup: &Setup) -> Result<Self, Fault> {
        let memory = setup.limits.memory;
        let Started {
            running,
            input,
            output,
        } = start(&setup.worker, setup.argument, memory).map_err(Fault::Io)?;
        let mut process = Self {
            running,
            input,
            output,
            guard: Guard::default(),
            memory,
            most: AtomicU64::new(0),
            over: false,
        };
        let ask = Ask::Start {
            library: setup.library.clone(),
            fallback: setup.fallback.clone(),
            letters: setup.letters.clone(),
            memory,
        };
        match process.ask(&ask, &[], setup.limits.open)? {
            (Answer::Ready(guard), _) => process.guard = guard,
            (Answer::Broken(why), _) => return Err(Fault::Broken(why)),
            _ => return Err(process.nonsense()),
        }
        Ok(process)
    }

    fn nonsense(&mut self) -> Fault {
        self.over = true;
        self.running.end();
        Fault::Nonsense
    }

    /// Blocks until there is an answer or the process is gone.
    fn ask(&mut self, ask: &Ask, body: &[u8], time: Duration) -> Result<(Answer, Vec<u8>), Fault> {
        if self.over {
            return Err(Fault::Ended);
        }
        let head = encode(ask).map_err(Fault::Io)?;
        let (input, output) = (&mut self.input, &mut self.output);
        let (running, most) = (&self.running, &self.most);
        let watched = (!self.guard.memory).then_some(self.memory);
        let (done, waiting) = channel::<()>();
        let (found, stopped) = std::thread::scope(|scope| {
            let clock = scope.spawn(move || watch(running, most, &waiting, time, watched));
            let found = send(input, &head, body).and_then(|()| receive::<Answer>(output, MOST));
            drop(done);
            (found, clock.join().unwrap_or_default())
        });
        if let Some(memory) = self.running.memory() {
            self.most.fetch_max(memory, Relaxed);
        }
        let fault = match (stopped, found) {
            (Some(Stop::Time), _) => Fault::TooSlow,
            (Some(Stop::Memory), _) => Fault::TooMuchMemory,
            (None, Ok(Some((Answer::No(why), _)))) => return Err(Fault::No(why)),
            (None, Ok(Some(found))) => return Ok(found),
            (None, Err(e)) if e.kind() == io::ErrorKind::InvalidData => return Err(self.nonsense()),
            (None, _) => match self.running.end() {
                Ending::Forbidden => Fault::Forbidden,
                Ending::Other => Fault::Ended,
            },
        };
        self.over = true;
        Err(fault)
    }
}

/// An open file. Dropping it ends the process.
pub struct Pages {
    process: Process,
    sizes: Vec<Size>,
    time: Duration,
}

impl Pages {
    pub fn open(setup: &Setup, bytes: &[u8], password: Option<&str>) -> Result<Self, Fault> {
        let mut process = Process::start(setup)?;
        // It says so before it has seen anything of the file.
        if !process.guard.closed {
            return Err(Fault::Unguarded);
        }
        let ask = Ask::Open {
            password: password.map(str::to_owned),
        };
        let sizes = match process.ask(&ask, bytes, setup.limits.open)? {
            (Answer::Opened(sizes), _) if sizes.len() <= MOST_PAGES as usize => sizes,
            _ => return Err(process.nonsense()),
        };
        let fine = |side: f32| side.is_finite() && side >= 0.0;
        if !sizes.iter().all(|it| fine(it.width) && fine(it.height)) {
            return Err(process.nonsense());
        }
        Ok(Self {
            process,
            sizes,
            time: setup.limits.answer,
        })
    }

    /// One for each page, in points. A page that can't be read has the size 0.
    pub fn sizes(&self) -> &[Size] {
        &self.sizes
    }

    pub fn guard(&self) -> Guard {
        self.process.guard
    }

    /// The most memory that the process was seen with, in bytes.
    pub fn memory(&self) -> u64 {
        self.process.most.load(Relaxed)
    }

    /// Draws part of a page. With `scale` 1 a point is one pixel.
    pub fn tile(&mut self, page: u32, scale: f32, area: Area) -> Result<Tile, Fault> {
        let ask = Ask::Tile { page, scale, area };
        let (answer, pixels) = self.process.ask(&ask, &[], self.time)?;
        let expected = u64::from(area.width) * u64::from(area.height) * 4;
        if !matches!(answer, Answer::Tile) || pixels.len() as u64 != expected {
            return Err(self.process.nonsense());
        }
        Ok(Tile {
            width: area.width,
            height: area.height,
            pixels,
        })
    }

    pub fn text(&mut self, page: u32) -> Result<Text, Fault> {
        match self.process.ask(&Ask::Text { page }, &[], self.time)? {
            (Answer::Text(text), _) if sound(&text) => Ok(text),
            _ => Err(self.process.nonsense()),
        }
    }
}

fn sound(text: &Text) -> bool {
    let fine = |place: &[f32; 4]| place.iter().all(|side| side.is_finite());
    text.boxes.len() == text.text.chars().count() && text.boxes.iter().all(fine)
}

impl Setup {
    /// Tries out what a process can still do. Each try has a process of its own, because
    /// it can end with it. `private` is a file of the person's, `program` one that can be
    /// started, and the app itself has to be able to open both.
    pub fn examine(&self, private: &Path, program: &Path) -> Result<Held, Fault> {
        for path in [private, program] {
            std::fs::File::open(path).map_err(Fault::Io)?;
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(Fault::Io)?;
        let here = listener.local_addr().map_err(Fault::Io)?;
        Ok(Held {
            no_files: !self.reaches(Reach::File(private.into()))?,
            no_network: !self.reaches_network(here)?,
            no_programs: !self.reaches(Reach::Program(program.into()))?,
        })
    }

    /// Whether a process gets a connection to this address.
    pub fn reaches_network(&self, address: SocketAddr) -> Result<bool, Fault> {
        self.reaches(Reach::Connection(address))
    }

    fn reaches(&self, what: Reach) -> Result<bool, Fault> {
        let mut process = Process::start(self)?;
        match process.ask(&Ask::Reach(what), &[], self.limits.open) {
            Ok((Answer::Reached(reached), _)) => Ok(reached),
            Ok(_) => Err(process.nonsense()),
            // The system ended it before it got there.
            Err(Fault::Forbidden) => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_makes_no_sense_is_refused() {
        let text = |text: &str, boxes: Vec<[f32; 4]>| Text {
            text: text.into(),
            boxes,
            complete: true,
            missing: false,
        };
        assert!(sound(&text("aé", vec![[0.0; 4]; 2])));
        assert!(!sound(&text("aé", vec![[0.0; 4]; 3])));
        assert!(!sound(&text("a", vec![[0.0, 0.0, f32::NAN, 1.0]])));
    }
}
