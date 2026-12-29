//! Pages of a PDF as pictures and text, for clients without a renderer of their own.
//!
//! PDFium draws them. It is C++ and reads files from strangers, so it never runs in this
//! process: each open PDF has a process of its own, which gives up everything but its
//! two pipes before it gets the file. See [`rust/pdf-pages`](aulora_pdf_pages). The
//! server believes nothing that comes back, and makes the pictures from bare pixels.
use super::{
    MAX_FILE,
    act::{Act, version},
    busy,
    engines::{self, Place, Places, WorkerHealth},
    from_log, hold, log,
};
use crate::{
    Caller, Error, Result, State,
    attachments::{link, pdf, serve},
    hub::Wake,
    limit,
    seats::{Seat, Seats, tap},
};
use aulora_api::{
    Code, Failure, Id,
    files::{self as api, MOST_WIDE, PageSource, PageText, Pages},
};
use aulora_files::Actor;
use aulora_pdf_pages::{Area, Fault, Limits, MOST_SIDE, Pages as Open, Setup, Size};
use axum::{
    body::{Body, Bytes},
    extract::{Path, State as Shared},
    http::HeaderMap,
    response::Response,
};
use image::{
    ExtendedColorType, ImageEncoder, ImageResult,
    codecs::{jpeg::JpegEncoder, webp::WebPEncoder},
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::sync::{
    Mutex as Turn, OwnedMutexGuard,
    broadcast::{Receiver, error::RecvError},
};

/// The argument that makes this program the process that draws.
pub const PAGE_WORKER: &str = "page-worker";
/// Where the server's image has PDFium, unless `PDFIUM_LIBRARY` says otherwise.
const LIBRARY: &str = "/usr/lib/aulora/libpdfium.so";
/// Beside it: for Chinese, Japanese and Korean, and for Greek, Cyrillic and Hebrew.
const FONT: &str = "DroidSansFallback.ttf";
const LETTERS: &str = "LiberationSans-Regular.ttf";
/// Pictures come in these widths, so that the same few are asked for again and again.
const WIDTHS: [u32; 7] = [160, 320, 640, 960, 1280, 1600, MOST_WIDE];
/// Of one picture.
const MOST_PIXELS: f32 = 16.0 * 1024.0 * 1024.0;
/// WebP has no room for more than 16,383.
const MOST_HIGH: f32 = 16_000.0;
/// Text without any loss takes far fewer bytes for each pixel than this. Whatever takes
/// more is a scan or a photograph, and much smaller as a JPEG.
const PLAIN: f64 = 0.5;
const QUALITY: u8 = 85;
/// For all pictures that are kept in memory together, and how long.
const KEPT: usize = 32 * 1024 * 1024;
const KEPT_MS: i64 = 5 * 60 * 1000;
/// What an address of pages begins with. One of a file's bytes begins with something else.
const TICKET: &str = "pages:";
/// How long a process waits for the next page of its file.
const IDLE: Duration = Duration::from_secs(60);
/// How long a request waits for a process that draws something else.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long a process may take to start and to read its file.
const OPENING: Duration = Duration::from_secs(10);
/// Nothing new is begun for a request that has had a process for so long. With the slowest answer
/// behind it, which may take ten seconds, that is still less than others wait.
const TURN: Duration = Duration::from_secs(15);
/// How many answers of a process one person gets at once, and then in a minute. Whoever scrolls
/// needs two for each page. A picture that is still in memory doesn't count.
const BURST: u32 = 240;
const A_MINUTE: u32 = 600;
/// How many pictures go out at once, and how many of them to one person: as many as a browser asks
/// for at once without waiting for itself. Each is in memory until it is written, up to a few MiB.
const READERS: usize = 32;
const READERS_EACH: usize = 6;
/// How long a page or a file that a process failed at isn't tried again, and how many of them are
/// remembered. A new version is another file here.
const FAILED_MS: i64 = 2 * 60 * 1000;
const FAILED: usize = 1_000;
/// What a process may use on top of its file, in MiB.
const MEMORY: u64 = 256;

/// Runs this process as one that draws, until the server closes the pipe.
pub fn page_worker() -> ExitCode {
    match aulora_pdf_pages::run_worker() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// Who asks, and with which session.
struct Reader {
    user: Id,
    session: Id,
}

impl Reader {
    fn of(caller: &Caller) -> Self {
        Self {
            user: caller.user.clone(),
            session: caller.session.clone(),
        }
    }

    /// For the log, which proves the session each time.
    fn actor(&self) -> Actor {
        let session = self.session.as_str().as_bytes().to_vec();
        Actor::new(self.user.as_str(), session, 0)
    }
}

/// One picture: of what, which page, and how wide.
type Sheet = (PageSource, u32, u32);

/// What of a file a process works on. Without one it is all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Picture(u32),
    Text(u32),
}

/// What a process has failed at, and what the next one who asks hears.
struct Failed {
    of: PageSource,
    part: Option<Part>,
    until: i64,
    why: Failure,
}

/// A process with its file, and the memory that both have until it has ended.
struct Process {
    open: Open,
    _place: Place,
}

/// A place for one process, and the PDF that it has open.
struct Slot<P = Process> {
    open: Option<(PageSource, P)>,
    /// Counts every use, to tell later whether there was another.
    used: u64,
}

impl<P> Default for Slot<P> {
    fn default() -> Self {
        Self {
            open: None,
            used: 0,
        }
    }
}

impl<P> Slot<P> {
    fn holds(&self, of: &PageSource) -> bool {
        self.open.as_ref().is_some_and(|(open, _)| open == of)
    }
}

struct Kept {
    of: Sheet,
    until: i64,
    picture: Picture,
}

#[derive(Clone)]
struct Picture {
    bytes: Bytes,
    mime: &'static str,
}

/// All processes that draw, and the latest pictures.
pub(super) struct Desk {
    program: PathBuf,
    library: PathBuf,
    /// For Chinese, Japanese and Korean without a font of their own. It is beside PDFium.
    font: Option<PathBuf>,
    /// For other letters that a font lacks. It is beside PDFium too.
    letters: Option<PathBuf>,
    slots: Vec<Arc<Turn<Slot>>>,
    /// Memory for them, which the editors take theirs from too.
    places: Arc<Places>,
    /// Whoever has something drawn, one place each. All of them have a file in memory at most, so
    /// there is only one more than processes.
    seats: Seats,
    /// Whoever gets a picture, from before it is in memory until it is written.
    readers: Seats,
    failed: Mutex<VecDeque<Failed>>,
    /// The operator doesn't want any pages drawn.
    off: bool,
    /// Counts every time that somebody's access may have ended. What was drawn before is
    /// neither kept nor given out again.
    ends: AtomicU64,
    /// What each slot had open last, and when, with the oldest first. Only to choose one.
    order: Mutex<Vec<(usize, Option<PageSource>)>>,
    kept: Mutex<VecDeque<Kept>>,
}

impl Desk {
    fn of(state: &State) -> &Arc<Self> {
        state.files().pages.get_or_init(|| {
            let env = state.env();
            let path = |name: &str| env.get(name).map(PathBuf::from);
            let program = path("DOCUMENT_WORKER").or_else(|| std::env::current_exe().ok());
            // Two on any machine with 2 GB, and one on a smaller one.
            let slots = if engines::half() >= 1000 { 2 } else { 1 };
            let library = path("PDFIUM_LIBRARY").unwrap_or_else(|| LIBRARY.into());
            let beside = |name| Some(library.with_file_name(name)).filter(|font| font.is_file());
            let (font, letters) = (beside(FONT), beside(LETTERS));
            let desk = Arc::new(Self {
                off: env.get("PDF_PREVIEWS") == Some("false"),
                ends: AtomicU64::new(0),
                program: program.unwrap_or_else(|| "aulora".into()),
                library,
                font,
                letters,
                slots: (0..slots).map(|_| Arc::default()).collect(),
                places: state.files().places(env),
                seats: Seats::new(slots + 1, 1),
                readers: Seats::new(READERS, READERS_EACH),
                failed: Mutex::default(),
                order: Mutex::new((0..slots).map(|at| (at, None)).collect()),
                kept: Mutex::default(),
            });
            let own = Arc::downgrade(&desk);
            desk.places.lend(Box::new(move || {
                if let Some(desk) = own.upgrade() {
                    desk.give_back();
                }
            }));
            desk.listen(state.hub().subscribe());
            desk
        })
    }

    /// Lets go of everything as soon as anybody's access changes, on whichever server that
    /// happened, or a file is deleted. That is rare, and a page is drawn again quickly. A
    /// message is deleted more often, and then only its own attachments go.
    fn listen(self: &Arc<Self>, mut news: Receiver<Arc<Wake>>) {
        let desk = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                match news.recv().await {
                    Ok(wake) => match &*wake {
                        Wake::Released(gone) => {
                            let Some(desk) = desk.upgrade() else { return };
                            desk.forget(|of| match of {
                                PageSource::Attachment { attachment } => gone.contains(attachment),
                                PageSource::File { .. } => false,
                            });
                            continue;
                        }
                        Wake::Access(_) | Wake::Resync => {}
                        Wake::Stream(_) | Wake::Guests(_) | Wake::Signal { .. } => continue,
                    },
                    Err(RecvError::Closed) => return,
                    // Something was missed.
                    Err(RecvError::Lagged(_)) => {}
                }
                let Some(desk) = desk.upgrade() else { return };
                desk.forget(|_| true);
            }
        });
    }

    /// Lets go of what `gone` says.
    fn forget(&self, gone: impl Fn(&PageSource) -> bool) {
        {
            let mut kept = hold(&self.kept);
            self.ends.fetch_add(1, Relaxed);
            kept.retain(|one| !gone(&one.of.0));
        }
        for slot in &self.slots {
            // One that draws right now sees the new number when it is done.
            if let Ok(mut slot) = slot.clone().try_lock_owned()
                && let Some(open) = slot.open.take_if(|(of, _)| gone(of))
            {
                // This waits for the process to end.
                tokio::task::spawn_blocking(move || drop(open));
            }
        }
    }

    /// Ends the processes that draw nothing right now, and waits for that. One that does gives
    /// its memory back when it is done, if somebody still waits.
    fn give_back(&self) {
        for slot in &self.slots {
            if let Ok(mut slot) = slot.clone().try_lock_owned() {
                drop(slot.open.take());
            }
        }
    }

    /// The process that has this one open, or else the one that was used longest ago.
    /// If all are drawing, whichever is done first.
    async fn slot(&self, of: &PageSource) -> Result<OwnedMutexGuard<Slot>> {
        let order = hold(&self.order).clone();
        let known = order.iter().find(|(_, last)| last.as_ref() == Some(of));
        let choice: Vec<usize> = match known {
            Some((at, _)) => vec![*at],
            None => order.iter().map(|(at, _)| *at).collect(),
        };
        let each = choice.into_iter().map(|at| {
            let slot = self.slots[at].clone();
            Box::pin(async move { (at, slot.lock_owned().await) })
        });
        let first = futures_util::future::select_all(each);
        let waited = tokio::time::timeout(PATIENCE, first).await;
        let ((at, slot), ..) = waited.map_err(|_| busy())?;
        let mut order = hold(&self.order);
        order.retain(|(other, _)| *other != at);
        order.push((at, Some(of.clone())));
        Ok(slot)
    }

    /// A process for this person, and the file's bytes if it hasn't got them.
    ///
    /// All that can take long without a process comes first: one's own place, and reading the file.
    /// So nobody holds a process while nothing is drawn, and nobody holds two.
    async fn turn<F: Future<Output = Result<Vec<u8>>>>(
        &self,
        user: &Id,
        of: &PageSource,
        read: impl FnOnce() -> F,
    ) -> Result<(Seat, OwnedMutexGuard<Slot>, Option<Vec<u8>>)> {
        let seat = self.seats.take(user.as_str()).await?;
        let known = |(_, last): &(usize, Option<PageSource>)| last.as_ref() == Some(of);
        let known = hold(&self.order).iter().any(known);
        if known {
            let slot = self.slot(of).await?;
            if slot.holds(of) {
                return Ok((seat, slot, None));
            }
            // It has ended since. Somebody else can have this place while the file is read.
        }
        let bytes = read().await?;
        let slot = self.slot(of).await?;
        Ok((seat, slot, Some(bytes)))
    }

    /// Why a process has just failed at this.
    fn failure(&self, of: &PageSource, part: Option<Part>, now: i64) -> Result<()> {
        let mut failed = hold(&self.failed);
        failed.retain(|one| one.until > now);
        let same = |one: &&Failed| one.of == *of && (one.part.is_none() || one.part == part);
        match failed.iter().find(same) {
            Some(one) => Err(Error::Failure(one.why.clone().into())),
            None => Ok(()),
        }
    }

    /// Remembers it if the file is to blame, and says why.
    fn fail(&self, of: &PageSource, part: Option<Part>, now: i64, fault: &Fault) -> Error {
        let why = faulty(fault);
        let own = match fault {
            // The process goes on after that, unless it can't open the file at all.
            Fault::No(_) => part.is_none(),
            Fault::TooSlow
            | Fault::TooMuchMemory
            | Fault::Ended
            | Fault::Forbidden
            | Fault::Nonsense => true,
            Fault::Unguarded | Fault::Broken(_) | Fault::Io(_) => false,
        };
        if own && let Error::Failure(failure) = &why {
            let mut failed = hold(&self.failed);
            failed.push_back(Failed {
                of: of.clone(),
                part,
                until: now + FAILED_MS,
                why: Failure::clone(failure),
            });
            if failed.len() > FAILED {
                failed.pop_front();
            }
        }
        why
    }

    /// `memory` is in MiB.
    fn setup(&self, memory: u64) -> Setup {
        Setup {
            worker: self.program.clone(),
            argument: Some(PAGE_WORKER),
            library: self.library.clone(),
            fallback: self.font.clone(),
            letters: self.letters.clone(),
            limits: Limits {
                memory,
                open: OPENING,
                ..Limits::default()
            },
        }
    }

    fn known(&self, of: &Sheet, now: i64) -> Option<Picture> {
        let mut kept = hold(&self.kept);
        kept.retain(|one| one.until > now);
        let found = kept.iter().find(|one| one.of == *of);
        found.map(|one| one.picture.clone())
    }

    /// `ends` is the number from before access was checked.
    fn keep(&self, of: Sheet, ends: u64, now: i64, picture: Picture) {
        let mut kept = hold(&self.kept);
        if self.ends.load(Relaxed) != ends {
            return;
        }
        kept.push_back(Kept {
            of,
            until: now + KEPT_MS,
            picture,
        });
        // The oldest go first.
        while kept
            .iter()
            .map(|one| one.picture.bytes.len())
            .sum::<usize>()
            > KEPT
        {
            kept.pop_front();
        }
    }
}

/// What a process may use for a file of so many bytes, in MiB: with room for it to grow while it
/// arrives.
fn needed(bytes: usize) -> u64 {
    MEMORY + 2 * (bytes as u64 >> 20)
}

/// Ends the process if nobody asks for another page.
fn rest<P: Send + 'static>(slot: &Arc<Turn<Slot<P>>>, used: u64, idle: Duration) {
    let slot = Arc::downgrade(slot);
    tokio::spawn(async move {
        tokio::time::sleep(idle).await;
        let Some(slot) = slot.upgrade() else { return };
        // Whoever holds it now will see to it.
        let Ok(mut slot) = slot.try_lock_owned() else {
            return;
        };
        if slot.used == used {
            let open = slot.open.take();
            // This waits for the process to end.
            let _ = tokio::task::spawn_blocking(move || drop(open)).await;
        }
    });
}

/// For the operator. Without such a filter PDFium could reach the network with a stranger's file.
const UNGUARDED: &str = "this system can't close the process that draws pages, so none are drawn. \
                         That needs seccomp filters: Linux on x86-64 or ARM64 whose kernel has \
                         CONFIG_SECCOMP_FILTER, and a container runtime that lets a program set one";

/// Draws an empty page and says how that went, for `aulora doctor`.
pub async fn examine_pages(state: &State) -> (WorkerHealth, String) {
    let desk = Desk::of(state);
    if desk.off {
        let why = "PDF_PREVIEWS is false, so the web and phones show no pages of a PDF";
        return (WorkerHealth::Ok, why.into());
    }
    if !desk.library.is_file() {
        let why = "PDFium isn't there, so the web and phones can't show pages of a PDF. Check \
                   PDFIUM_LIBRARY if it is set";
        return (WorkerHealth::Warning, why.into());
    }
    let own = desk.clone();
    let drawn = tokio::task::spawn_blocking(move || {
        let place = own.places.take_some(needed(0), PATIENCE)?;
        let drawn = Open::open(&own.setup(place.memory), &aulora_pdf::blank(), None);
        Some(drawn.and_then(|mut open| {
            draw(&mut open, 0, WIDTHS[0], Instant::now()).map(|_| open.guard())
        }))
    });
    let drawn = match drawn.await {
        Ok(None) => {
            let why = "the documents of others took all the memory, so no page was drawn to try it";
            return (WorkerHealth::Warning, why.into());
        }
        Ok(Some(drawn)) => Ok(drawn),
        Err(e) => Err(e),
    };
    match drawn {
        Ok(Ok(guard)) if guard.ends => {
            let held = "the process that draws pages works, and can open nothing";
            (WorkerHealth::Ok, held.into())
        }
        Ok(Ok(_)) => {
            let held = "the process that draws pages works, but this system has only a part of \
                        what keeps it in";
            (WorkerHealth::Warning, held.into())
        }
        Ok(Err(Fault::Unguarded)) => (
            WorkerHealth::Warning,
            format!("{UNGUARDED}. The web and phones offer to save the file instead"),
        ),
        Ok(Err(fault)) => (
            WorkerHealth::Broken,
            format!("no page can be drawn: {fault}"),
        ),
        Err(_) => (WorkerHealth::Broken, "no page can be drawn".into()),
    }
}

fn faulty(fault: &Fault) -> Error {
    match fault {
        // The reasons are fixed sentences without anything from the file.
        Fault::No(why) => Error::invalid(format!("That doesn't work: {why}.")),
        Fault::TooSlow | Fault::TooMuchMemory | Fault::Ended | Fault::Nonsense => {
            Error::invalid("This page can't be shown. Save the file to open it.")
        }
        Fault::Unguarded => {
            eprintln!("{UNGUARDED}");
            missing()
        }
        Fault::Forbidden | Fault::Broken(_) | Fault::Io(_) => {
            // The kind of failure only: nothing of the file.
            eprintln!("a page couldn't be drawn: {fault}");
            missing()
        }
    }
}

fn missing() -> Error {
    let why = "This server can't draw pages. Save the file to open it.";
    Error::new(Code::Unavailable, why)
}

/// Whether they may read it right now, and whether it has pages at all.
async fn check(state: &State, reader: &Reader, of: &PageSource) -> Result<()> {
    let (file, revision) = match of {
        PageSource::File { file, revision } => (file, *revision),
        PageSource::Attachment { attachment } => {
            let Reader { user, session } = reader;
            return pdf::check(state, user, session, attachment, MAX_FILE as u64).await;
        }
    };
    let actor = reader.actor();
    let known = log(state).await?.revision(&actor, file.as_str(), revision);
    known.await.map_err(from_log)?;
    let format: String = sqlx::query_scalar("SELECT format FROM files WHERE id = $1")
        .bind(file.as_str())
        .fetch_one(state.pool())
        .await?;
    match super::format_of(&format)? {
        api::Format::Pdf => Ok(()),
        _ => Err(Error::invalid("Only a PDF has pages here.")),
    }
}

/// With a place among the changes, which hold whole files in memory too.
async fn load(state: &State, reader: &Reader, of: &PageSource) -> Result<Vec<u8>> {
    let _room = state.files().room(&reader.user).await?;
    match of {
        PageSource::File { file, revision } => {
            version(state, &reader.actor(), file, *revision).await
        }
        PageSource::Attachment { attachment } => {
            let Reader { user, session } = reader;
            pdf::bytes(state, user, session, attachment, MAX_FILE as u64).await
        }
    }
}

/// The same after the work, which can take a while. If access has ended in the meantime,
/// nothing of it stays behind.
async fn again(state: &State, reader: &Reader, of: &PageSource) -> Result<()> {
    let still = check(state, reader, of).await;
    if still.is_err() {
        Desk::of(state).forget(|known| known == of);
    }
    still
}

/// Does something with an open PDF, on a thread where that may take its time. It gets the moment at
/// which its turn began. The caller has checked access.
async fn with<T: Send + 'static>(
    state: &State,
    reader: &Reader,
    of: &PageSource,
    part: Option<Part>,
    work: impl FnOnce(&mut Open, Instant) -> Result<T, Fault> + Send + 'static,
) -> Result<T> {
    let desk = Desk::of(state);
    if desk.off || !desk.library.is_file() {
        return Err(missing());
    }
    desk.failure(of, part, state.now())?;
    {
        let mut db = state.pool().acquire().await?;
        let key = format!("files.pages:{}", reader.user);
        limit::take(&mut db, state.now(), &key, BURST, A_MINUTE).await?;
    }
    let ends = desk.ends.load(Relaxed);
    let read = || load(state, reader, of);
    let (seat, mut slot, bytes) = desk.turn(&reader.user, of, read).await?;
    // Somebody else may have found out while this waited.
    let now = state.now();
    desk.failure(of, part, now)?;
    slot.used += 1;
    let (own, of) = (desk.clone(), of.clone());
    // All in one, so that the places stay taken until the process is done, also if whoever asked
    // has gone.
    let done = tokio::task::spawn_blocking(move || {
        let _seat = seat;
        let mut begun = Instant::now();
        let (used, place) = (slot.used, OwnedMutexGuard::mutex(&slot).clone());
        if let Some(bytes) = bytes.filter(|_| !slot.holds(&of)) {
            // First, so that there are never two processes for one slot. This waits for its end.
            drop(slot.open.take());
            let memory = own.places.take_some(needed(bytes.len()), TURN);
            let memory = memory.ok_or_else(busy)?;
            begun = Instant::now();
            let open = Open::open(&own.setup(memory.memory), &bytes, None);
            let open = open.map_err(|fault| own.fail(&of, None, now, &fault))?;
            let process = Process {
                open,
                _place: memory,
            };
            slot.open = Some((of.clone(), process));
        }
        let Some((_, Process { open, .. })) = &mut slot.open else {
            return Err(faulty(&Fault::Ended));
        };
        let done = work(open, begun);
        let gone = done.as_ref().is_err_and(|e| !matches!(e, Fault::No(_)));
        // Its process is gone, somebody may not read the file any more, or an editor waits for
        // the memory. The next request gets a new one.
        if gone || own.ends.load(Relaxed) != ends || own.places.is_wanted() {
            slot.open = None;
        }
        rest(&place, used, IDLE);
        done.map_err(|fault| own.fail(&of, part, now, &fault))
    });
    done.await.map_err(anyhow::Error::from)?
}

/// How large a page is drawn: as wide as asked for, unless that is too high.
fn fitted(size: Size, width: u32) -> Option<(f32, u32, u32)> {
    if !(size.width > 0.0 && size.height > 0.0) {
        return None;
    }
    let scale = width as f32 / size.width;
    let most = (MOST_PIXELS / (size.width * size.height)).sqrt();
    let scale = scale.min(most).min(MOST_HIGH / size.height);
    let side = |points: f32| (points * scale).round().max(1.0) as u32;
    let (width, height) = (side(size.width), side(size.height));
    // A line of a page that is all width still is one pixel high, and the other way round.
    (width <= MOST_SIDE).then_some((scale, width, height))
}

struct Pixels {
    width: u32,
    height: u32,
    /// Red, green and blue.
    rgb: Vec<u8>,
}

/// `begun` is when its turn did.
fn draw(open: &mut Open, page: u32, width: u32, begun: Instant) -> Result<Pixels, Fault> {
    let size = open.sizes().get(page as usize).copied();
    let size = size.ok_or(Fault::No(aulora_pdf_pages::Refusal::NoSuchPage))?;
    let fitted = fitted(size, width);
    let (scale, width, height) = fitted.ok_or(Fault::No(aulora_pdf_pages::Refusal::Damaged))?;
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for top in (0..height).step_by(MOST_SIDE as usize) {
        if begun.elapsed() > TURN {
            return Err(Fault::TooSlow);
        }
        let area = Area {
            x: 0,
            y: top as i32,
            width,
            height: MOST_SIDE.min(height - top),
        };
        let tile = open.tile(page, scale, area)?;
        let (pixels, _) = tile.pixels.as_chunks::<4>();
        rgb.extend(
            pixels
                .iter()
                .flat_map(|[blue, green, red, _]| [*red, *green, *blue]),
        );
    }
    Ok(Pixels { width, height, rgb })
}

fn encode(pixels: &Pixels) -> ImageResult<Picture> {
    let (width, height) = (pixels.width, pixels.height);
    let mut bytes = Vec::new();
    WebPEncoder::new_lossless(&mut bytes).write_image(
        &pixels.rgb,
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    let plain = f64::from(width) * f64::from(height) * PLAIN;
    if bytes.len() as f64 <= plain {
        return Ok(Picture {
            bytes: bytes.into(),
            mime: "image/webp",
        });
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, QUALITY).write_image(
        &pixels.rgb,
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    Ok(Picture {
        bytes: bytes.into(),
        mime: "image/jpeg",
    })
}

impl Act for api::GetPages {
    async fn act(self, state: &State, caller: &Caller) -> Result<Pages> {
        let (reader, of) = (Reader::of(caller), self.of);
        check(state, &reader, &of).await?;
        let sizes = with(state, &reader, &of, None, |open, _| {
            Ok(open.sizes().to_vec())
        })
        .await?;
        again(state, &reader, &of).await?;
        let what = format!("{TICKET}{}", serde_json::to_string(&of)?);
        let token = link::issue(state, caller, what, state.now())?;
        let sizes = sizes.iter().map(|size| (size.width, size.height));
        Ok(Pages {
            sizes: sizes.collect(),
            url: format!("{}/{token}", api::CONTENT),
        })
    }
}

impl Act for api::GetPageText {
    async fn act(self, state: &State, caller: &Caller) -> Result<PageText> {
        let (reader, of, page) = (Reader::of(caller), self.of, self.page);
        check(state, &reader, &of).await?;
        let found = with(
            state,
            &reader,
            &of,
            Some(Part::Text(page)),
            move |open, _| open.text(page),
        )
        .await?;
        again(state, &reader, &of).await?;
        // A tenth of a point is far less than anybody sees, and half as long to send.
        let short = |place: &[f32; 4]| place.map(|side| (side * 10.0).round() / 10.0);
        Ok(PageText {
            boxes: found.boxes.iter().map(short).collect(),
            text: found.text,
            complete: found.complete,
            missing: found.missing,
        })
    }
}

/// Gives a picture out. It is let go of with the place, also if somebody has stopped reading and the
/// connection hasn't noticed yet: only copies of two pieces are on their way.
pub(super) fn hand_out(bytes: Bytes, seat: Seat) -> Body {
    let (tap, body) = tap();
    tokio::spawn(async move {
        tap.pour(&bytes).await;
        drop(bytes);
        drop(seat);
    });
    body
}

/// One page for a token from [`api::Pages`].
pub(super) async fn picture(
    Shared(state): Shared<State>,
    Path((token, page, width)): Path<(String, u32, u32)>,
    headers: HeaderMap,
) -> Result<Response> {
    let ticket = link::redeem(&state, &token)?;
    let of = ticket.what.strip_prefix(TICKET);
    let of = of.and_then(|of| serde_json::from_str::<PageSource>(of).ok());
    let of = of.ok_or_else(Error::not_found)?;
    // The next one that is wide enough.
    let width = WIDTHS.into_iter().find(|wide| *wide >= width.max(1));
    let width = width.ok_or_else(|| Error::invalid("A page is at most 2,048 pixels wide."))?;
    // The session is proven for every picture anew.
    let reader = Reader {
        user: ticket.user.clone(),
        session: ticket.session().clone(),
    };
    let desk = Desk::of(&state).clone();
    // Before the picture is in memory, or those who wait would keep one each. And before access is
    // checked, which can end while somebody waits.
    let seat = desk.readers.take(reader.user.as_str()).await?;
    let ends = desk.ends.load(Relaxed);
    check(&state, &reader, &of).await?;
    let key = (of.clone(), page, width);
    let picture = match desk.known(&key, state.now()) {
        Some(picture) => picture,
        None => {
            let part = Some(Part::Picture(page));
            let drawn = with(&state, &reader, &of, part, move |open, begun| {
                let pixels = draw(open, page, width, begun)?;
                // Still in its slot, so that only so many are made at once.
                encode(&pixels).map_err(|e| Fault::Io(std::io::Error::other(e)))
            });
            let picture = drawn.await?;
            again(&state, &reader, &of).await?;
            desk.keep(key, ends, state.now(), picture.clone());
            picture
        }
    };
    let size = picture.bytes.len() as u64;
    let Ok(range) = serve::range(&headers, size) else {
        return serve::unsatisfiable(size);
    };
    let sending = serve::Sending {
        name: None,
        mime: picture.mime,
        size,
        range: range.clone(),
        inline: true,
    };
    let bytes = match range {
        Some(range) => picture
            .bytes
            .slice(range.start as usize..range.end as usize),
        None => picture.bytes,
    };
    sending.response(hand_out(bytes, seat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seats::{STALLED, read_all};

    fn size(width: f32, height: f32) -> Size {
        Size { width, height }
    }

    #[test]
    fn a_page_is_as_wide_as_asked_for_unless_it_is_too_high() {
        assert_eq!(
            fitted(size(595.0, 842.0), 1280).map(|it| (it.1, it.2)),
            Some((1280, 1811))
        );
        // A receipt of ten metres.
        let found = fitted(size(200.0, 28_000.0), 2048);
        assert_eq!(found.map(|it| (it.1, it.2)), Some((114, 16_000)));
        // A poster.
        let (_, width, height) = fitted(size(2000.0, 8000.0), 2048).unwrap();
        assert_eq!(width, MOST_WIDE);
        assert!(u64::from(width) * u64::from(height) <= 17 << 20, "{height}");
        // A page of nothing but width still has a line.
        assert_eq!(fitted(size(10_000.0, 0.01), 320).map(|it| it.2), Some(1));
        for odd in [size(0.0, 0.0), size(100.0, 0.0), size(f32::NAN, 10.0)] {
            assert_eq!(fitted(odd, 320), None);
        }
    }

    #[test]
    fn text_loses_nothing_and_a_photograph_becomes_a_jpeg() {
        let (width, height) = (200, 200);
        let picture = |light: fn(u32) -> u8| Pixels {
            width,
            height,
            rgb: (0..width * height).flat_map(|at| [light(at); 3]).collect(),
        };
        let lines = encode(&picture(|at| if at / 200 % 9 == 0 { 0 } else { 255 })).unwrap();
        assert_eq!(
            (lines.mime, &lines.bytes[8..12]),
            ("image/webp", &b"WEBP"[..])
        );
        let noise = encode(&picture(|at| {
            let mixed = at.wrapping_mul(2_654_435_761);
            ((mixed ^ (mixed >> 15)).wrapping_mul(2_246_822_519) >> 24) as u8
        }))
        .unwrap();
        assert_eq!(
            (noise.mime, &noise.bytes[..2]),
            ("image/jpeg", &b"\xff\xd8"[..])
        );
    }

    fn desk(slots: usize) -> Desk {
        Desk {
            off: false,
            ends: AtomicU64::new(0),
            program: PathBuf::new(),
            library: PathBuf::new(),
            font: None,
            letters: None,
            slots: (0..slots).map(|_| Arc::default()).collect(),
            places: Places::new(1000),
            seats: Seats::new(slots + 1, 1),
            readers: Seats::new(READERS, READERS_EACH),
            failed: Mutex::default(),
            order: Mutex::new((0..slots).map(|at| (at, None)).collect()),
            kept: Mutex::default(),
        }
    }

    /// Reads a file as the server does, with a place among the changes.
    async fn read(changes: &Seats, user: &Id) -> Result<Vec<u8>> {
        changes.take(user.as_str()).await.map(|_| vec![1])
    }

    #[tokio::test]
    async fn whoever_waits_for_their_own_places_holds_no_process() {
        let [mira, theo] = ["mira", "theo"].map(|name| Id::new(name).unwrap());
        let [a, b, c] = ["a", "b", "c"].map(version_of);
        for slots in [1, 2] {
            let (desk, changes) = (desk(slots), Seats::new(4, 2));
            // Mira changes two files, and asks for the pages of two others.
            let _changing = (
                changes.take(mira.as_str()).await.unwrap(),
                changes.take(mira.as_str()).await.unwrap(),
            );
            let first = desk.turn(&mira, &a, || read(&changes, &mira));
            let second = desk.turn(&mira, &b, || read(&changes, &mira));
            let third = desk.turn(&theo, &c, || read(&changes, &theo));
            let third = tokio::time::timeout(Duration::from_secs(5), third);
            tokio::select! {
                biased;
                _ = first => panic!("there was no place to read the first file"),
                _ = second => panic!("there was no place to read the second file"),
                theirs = third => {
                    let (.., bytes) = theirs.expect("it waited for Mira").unwrap();
                    assert_eq!(bytes, Some(vec![1]));
                }
            }
        }
    }

    #[tokio::test]
    async fn nobody_has_two_processes_at_once() {
        let [mira, theo] = ["mira", "theo"].map(|name| Id::new(name).unwrap());
        let [a, b, c] = ["a", "b", "c"].map(version_of);
        let (desk, changes) = (desk(2), Seats::new(4, 2));
        let drawing = desk.turn(&mira, &a, || read(&changes, &mira)).await;
        let drawing = drawing.unwrap();
        let soon = Duration::from_millis(50);
        let second = desk.turn(&mira, &b, || read(&changes, &mira));
        assert!(tokio::time::timeout(soon, second).await.is_err());
        let theirs = desk.turn(&theo, &c, || read(&changes, &theo));
        let theirs = tokio::time::timeout(Duration::from_secs(5), theirs).await;
        theirs.expect("it waited for Mira").unwrap();
        // Hers is next as soon as the first is done.
        drop(drawing);
        let second = desk.turn(&mira, &b, || read(&changes, &mira));
        let second = tokio::time::timeout(Duration::from_secs(5), second).await;
        second.expect("it still waits").unwrap();
    }

    /// A picture that says how often it is still in memory.
    struct Held(Arc<Vec<u8>>);

    impl AsRef<[u8]> for Held {
        fn as_ref(&self) -> &[u8] {
            &self.0
        }
    }

    #[tokio::test]
    async fn whoever_stops_reading_keeps_no_picture_and_no_place() {
        let desk = desk(1);
        let picture = Arc::new(vec![7; 4 << 20]);
        let mut unread = Vec::new();
        for _ in 0..READERS_EACH {
            let seat = desk.readers.take("mira").await.unwrap();
            let bytes = Bytes::from_owner(Held(picture.clone()));
            unread.push(hand_out(bytes, seat));
        }
        assert_eq!(Arc::strong_count(&picture), 1 + READERS_EACH);
        let soon = |who| tokio::time::timeout(Duration::from_millis(50), desk.readers.take(who));
        assert!(soon("mira").await.is_err(), "she has no place left");
        let theirs = soon("theo").await.expect("it waited for Mira").unwrap();
        let read = hand_out(Bytes::from_owner(Held(picture.clone())), theirs);
        let read = read_all(read).await.unwrap();
        assert!(read == *picture);
        // The connections are still there, and nothing of hers is.
        let free = async {
            while Arc::strong_count(&picture) > 1 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let free = tokio::time::timeout(3 * STALLED, free).await;
        free.expect("the pictures are still in memory");
        assert!(soon("mira").await.is_ok());
        assert_eq!(unread.len(), READERS_EACH);
    }

    #[test]
    fn what_a_process_failed_at_is_not_tried_again_at_once() {
        let desk = desk(1);
        let (a, b) = (version_of("a"), version_of("b"));
        let newer = PageSource::File {
            file: Id::new("a").unwrap(),
            revision: 2,
        };
        let [third, fourth] = [3, 4].map(|page| Some(Part::Picture(page)));
        let said = |why: Error| match why {
            Error::Failure(why) => why,
            other => panic!("{other:?}"),
        };
        let why = said(desk.fail(&a, third, 0, &Fault::TooSlow));
        assert_eq!(said(desk.failure(&a, third, 1).unwrap_err()), why);
        // Only that page, and what it says can still be read.
        for part in [None, fourth, Some(Part::Text(3))] {
            assert!(desk.failure(&a, part, 1).is_ok(), "{part:?}");
        }
        assert!(desk.failure(&newer, third, 1).is_ok());
        assert!(desk.failure(&a, third, FAILED_MS).is_ok());

        // Nothing is left of a file that can't be opened.
        let damaged = Fault::No(aulora_pdf_pages::Refusal::Damaged);
        desk.fail(&b, None, 0, &damaged);
        for part in [None, third] {
            assert!(desk.failure(&b, part, 1).is_err(), "{part:?}");
        }
        // A page that isn't there costs nothing, and the server's own trouble is no file's fault.
        desk.fail(
            &a,
            third,
            0,
            &Fault::No(aulora_pdf_pages::Refusal::NoSuchPage),
        );
        desk.fail(&a, None, 0, &Fault::Broken("no library".into()));
        desk.fail(&a, None, 0, &Fault::Unguarded);
        assert!(desk.failure(&a, third, 1).is_ok());
        for page in 0..FAILED as u32 + 5 {
            desk.fail(&a, Some(Part::Text(page)), 0, &Fault::Ended);
        }
        assert_eq!(hold(&desk.failed).len(), FAILED);
    }

    fn version_of(name: &str) -> PageSource {
        PageSource::File {
            file: Id::new(name).unwrap(),
            revision: 1,
        }
    }

    /// Which of the slots this is.
    fn place(desk: &Desk, slot: &OwnedMutexGuard<Slot>) -> Option<usize> {
        let own = OwnedMutexGuard::mutex(slot);
        desk.slots.iter().position(|slot| Arc::ptr_eq(slot, own))
    }

    #[tokio::test]
    async fn a_file_goes_back_to_its_process_and_a_new_one_to_the_oldest() {
        let desk = desk(2);
        let (a, b, c) = (version_of("a"), version_of("b"), version_of("c"));
        let mut places = Vec::new();
        for version in [&a, &b, &a, &c, &a, &b] {
            let slot = desk.slot(version).await.unwrap();
            places.push(place(&desk, &slot).unwrap());
        }
        assert_eq!(places, [0, 1, 0, 1, 0, 1]);
        // Two that draw at once are in two places, and a third waits for either.
        let first = desk.slot(&a).await.unwrap();
        let second = desk.slot(&c).await.unwrap();
        let freed = place(&desk, &second);
        let (third, ()) = tokio::join!(desk.slot(&b), async { drop(second) });
        assert_eq!(place(&desk, &third.unwrap()), freed);
        drop(first);
    }

    #[tokio::test]
    async fn a_process_ends_when_nobody_asks_for_more() {
        let short = Duration::from_millis(20);
        let process = Arc::new(());
        let slot = Arc::new(Turn::new(Slot {
            open: Some((version_of("a"), process.clone())),
            used: 1,
        }));
        rest(&slot, 1, short);
        slot.lock().await.used += 1;
        tokio::time::sleep(short * 10).await;
        assert!(slot.lock().await.open.is_some(), "there was another page");
        rest(&slot, 2, short);
        let gone = async {
            while Arc::strong_count(&process) > 1 {
                tokio::time::sleep(short).await;
            }
        };
        let gone = tokio::time::timeout(Duration::from_secs(20), gone);
        gone.await.expect("it is still there");
        assert!(slot.lock().await.open.is_none());
    }

    #[test]
    fn pictures_are_kept_for_a_while_and_not_without_end() {
        let desk = desk(1);
        let key = |page| (version_of("a"), page, 640);
        let picture = |size: usize| Picture {
            bytes: vec![0; size].into(),
            mime: "image/webp",
        };
        desk.keep(key(0), 0, 0, picture(KEPT / 2));
        desk.keep(key(1), 0, 0, picture(KEPT / 2));
        assert!(desk.known(&key(0), 1).is_some() && desk.known(&key(2), 1).is_none());
        desk.keep(key(2), 0, 0, picture(1));
        assert!(desk.known(&key(0), 1).is_none() && desk.known(&key(1), 1).is_some());
        assert!(desk.known(&key(1), KEPT_MS).is_none());
        assert!(hold(&desk.kept).is_empty());
    }

    #[tokio::test]
    async fn everything_goes_as_soon_as_somebody_s_access_ends() {
        let desk = Arc::new(desk(1));
        let key = |page| (version_of("a"), page, 640);
        let picture = || Picture {
            bytes: vec![0; 10].into(),
            mime: "image/webp",
        };
        let (news, listener) = tokio::sync::broadcast::channel(8);
        desk.listen(listener);
        desk.keep(key(0), 0, 0, picture());
        // News of something else changes nothing.
        news.send(Arc::new(Wake::Stream("chat:a".into()))).unwrap();
        news.send(Arc::new(Wake::Access(None))).unwrap();
        let gone = async {
            while desk.known(&key(0), 1).is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let gone = tokio::time::timeout(Duration::from_secs(20), gone);
        gone.await.expect("it is still there");
        assert_eq!(desk.ends.load(Relaxed), 1);
        // Drawn before that and done after it.
        desk.keep(key(1), 0, 0, picture());
        assert!(desk.known(&key(1), 1).is_none());
        desk.keep(key(1), 1, 0, picture());
        assert!(desk.known(&key(1), 1).is_some());
    }

    #[tokio::test]
    async fn a_deleted_message_takes_only_its_own_pages() {
        let desk = Arc::new(desk(1));
        let attached = |name: &str| PageSource::Attachment {
            attachment: Id::new(name).unwrap(),
        };
        let picture = || Picture {
            bytes: vec![0; 10].into(),
            mime: "image/webp",
        };
        let (news, listener) = tokio::sync::broadcast::channel(8);
        desk.listen(listener);
        for of in [attached("a"), attached("b"), version_of("a")] {
            desk.keep((of, 0, 640), 0, 0, picture());
        }
        let gone = vec![Id::new("a").unwrap()];
        news.send(Arc::new(Wake::Released(gone))).unwrap();
        let waits = async {
            while desk.known(&(attached("a"), 0, 640), 1).is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waits = tokio::time::timeout(Duration::from_secs(20), waits);
        waits.await.expect("it is still there");
        // Not another one, nor a file whose ID happens to be the same.
        assert!(desk.known(&(attached("b"), 0, 640), 1).is_some());
        assert!(desk.known(&(version_of("a"), 0, 640), 1).is_some());
        assert_eq!(desk.ends.load(Relaxed), 1);
    }
}
