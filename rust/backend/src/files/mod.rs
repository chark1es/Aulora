//! Files with a history: Office files, PDFs, pictures and text, and the same files in
//! Google Drive. The history and the sync are in `rust/files`. This module mounts them:
//! their tables, their jobs, who may use a file, and who hears of a change. See the
//! README.
mod act;
mod change;
mod drive;
mod edit;
mod engines;
mod grants;
mod host;
mod keep;
mod list;
mod live;
mod native;
mod pages;
mod picked;
mod restore;
mod rights;
mod search;
mod stream;
mod tells;
#[cfg(test)]
mod tests;

pub(crate) use drive::{behind, told};
use edit::Editor;
pub use engines::{WORKER, WorkerHealth, document_worker, examine_workers};
pub(crate) use grants::{
    Asked, Grants, TokenError, disconnecting, picked, switched_on, use_grants,
};
pub use pages::{PAGE_WORKER, examine_pages, page_worker};
pub(crate) use restore::{Checked, mark_restored, measure, verify_restore};

use crate::{
    Error, Inner, Module, Result, Settings, State,
    attachments::{
        GRACE_MS,
        storage::{Fault, Storage},
    },
};
use aulora_api::{Code, Failure, Id, documents::TextKind, files as api};
use aulora_crypto::{Context, Keyring};
use aulora_files::{Clock, Files, KeyProvider, ObjectStore, Policy, StoreError};
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak},
    time::Duration,
};
use tokio::sync::{OnceCell, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};
use zeroize::Zeroizing;

/// The largest file with a history. All of it is in memory while it is checked, sealed
/// or edited.
const MAX_FILE: usize = 100 * 1024 * 1024;
/// How many changes may hold a whole file in memory at once, sealed and plain, and how many of
/// them one person has.
const AT_ONCE: usize = 4;
const AT_ONCE_EACH: usize = 2;
/// And how many downloads run at once. Each has a part of about a megabyte in memory. A slow
/// reader keeps its place, so changes don't wait here, and nobody takes all of them.
const DOWNLOADS: usize = 16;
const DOWNLOADS_EACH: usize = 4;
/// How much of what files hold is kept in memory, for the parts of a view that a client
/// asks for next, and how long.
const VIEWS: usize = 128 * 1024 * 1024;
const VIEW_MS: i64 = 5 * 60 * 1000;
/// So many versions that can't be shown are remembered too, so that nobody has an engine fail at
/// the same one again and again.
const UNVIEWED: usize = 1_000;
/// How long a request waits for its place.
const PATIENCE: Duration = Duration::from_secs(30);

pub fn module() -> Module {
    Module::new()
        .migration(1300, "file log", aulora_files::SCHEMA)
        .migration(1301, "drive sync", aulora_drive_sync::SCHEMA)
        .migration(
            1310,
            "files on the server",
            include_str!("../../migrations/1310_files_server.sql"),
        )
        .migration(
            1311,
            "edits on the server",
            include_str!("../../migrations/1311_file_edits.sql"),
        )
        .migration(
            1312,
            "google documents",
            include_str!("../../migrations/1312_google_files.sql"),
        )
        .migration(
            1313,
            "edits of google documents",
            include_str!("../../migrations/1313_google_edits.sql"),
        )
        .migration(
            1314,
            "entries of file notices",
            include_str!("../../migrations/1314_file_notice_entries.sql"),
        )
        .migration(1315, "ended links to drive", aulora_drive_sync::ENDS)
        // The bytes of versions and what Drive's sync remembers are sealed with the
        // log's own keys. Those are sealed here, so nothing else has to change.
        .sealed("file_keys", "sealed", LOG_KEY, "version::text")
        .sealed("files", "name", host::NAME, "id")
        .sealed("drive_copies", "name", host::COPY, "''")
        .sealed("google_files", "name", native::NAME, "id")
        .sealed(
            "google_edits",
            "answer",
            live::ANSWER,
            "google_id || ':' || save_id",
        )
        .command::<api::Rename>()
        .command::<api::Move>()
        .command::<api::Share>()
        .command::<api::Delete>()
        .command::<api::Undelete>()
        .command::<api::RemoveGoogle>()
        .query::<api::List>()
        .query::<api::Search>()
        .query::<api::Open>()
        .query::<api::History>()
        .query::<api::Conflicts>()
        .query::<api::Content>()
        .query::<api::GetGoogleFiles>()
        .query::<api::GetTerms>()
        .query::<api::PreviewDisconnect>()
        .query::<api::GetNotices>()
        .query::<api::Readable>()
        .stream::<stream::OneFile>()
        .stream::<stream::Shelf>()
        .job::<keep::Keep>()
        .job::<drive::Turn>()
        .job::<drive::Now>()
        .job::<grants::Picked>()
        .cleanup::<keep::Personal>()
        .routes(act::routes())
}

/// What this module keeps for the life of the process.
#[derive(Default)]
pub(crate) struct Cache {
    log: OnceCell<Log>,
    sync: OnceCell<drive::Syncing>,
    /// The same adapter as in `sync`, so that both share its quota.
    google: OnceLock<Arc<aulora_google_drive::GoogleDrive>>,
    grants: OnceLock<Arc<dyn Grants>>,
    editors: OnceLock<Vec<Arc<dyn Editor>>>,
    changes: OnceLock<Seats>,
    downloads: OnceLock<Seats>,
    /// What is being done to a file right now, by name.
    turns: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    views: Mutex<VecDeque<Seen>>,
    /// Why a version can't be shown, and until when that is remembered.
    unviewed: Mutex<VecDeque<(View, i64, Failure)>>,
    /// Google documents as somebody saw them.
    docs: Mutex<VecDeque<live::KeptDoc>>,
    windows: Mutex<VecDeque<live::KeptWindow>>,
    decks: Mutex<VecDeque<live::KeptDeck>>,
    pages: OnceLock<Arc<pages::Desk>>,
}

/// A version, and how its name says that it is shown.
type View = (Id, i64, TextKind);

/// What a version holds, as JSON in parts.
struct Seen {
    view: View,
    until: i64,
    parts: Arc<Vec<Vec<u8>>>,
}

/// Nothing is left half done under these locks.
fn hold<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn busy() -> Error {
    let why = "The server is busy with other files. Try again in a moment.";
    Error::new(Code::Unavailable, why)
}

impl Cache {
    /// Who gives tokens for Drive, for the tests of the connections package.
    #[cfg(test)]
    pub(crate) fn grants(&self) -> Option<&Arc<dyn Grants>> {
        self.grants.get()
    }
    /// A place among the changes that hold a whole file.
    async fn room(&self, user: &Id) -> Result<Seat> {
        let seats = || Seats::new(AT_ONCE, AT_ONCE_EACH);
        self.changes.get_or_init(seats).take(user).await
    }
    async fn download(&self, user: &Id) -> Result<Seat> {
        let seats = || Seats::new(DOWNLOADS, DOWNLOADS_EACH);
        self.downloads.get_or_init(seats).take(user).await
    }

    /// Waits until nobody else in this process does the same.
    async fn turn(&self, name: String) -> Result<OwnedMutexGuard<()>> {
        let lock = {
            let mut turns = hold(&self.turns);
            turns.retain(|_, turn| turn.strong_count() > 0);
            let known = turns.get(&name).and_then(Weak::upgrade);
            known.unwrap_or_else(|| {
                let lock = Arc::default();
                turns.insert(name, Arc::downgrade(&lock));
                lock
            })
        };
        let turn = tokio::time::timeout(PATIENCE, lock.lock_owned()).await;
        turn.map_err(|_| busy())
    }

    /// What a version holds, if it was viewed a moment ago, or why that didn't work. The caller
    /// checks access.
    fn viewed(&self, view: &View, now: i64) -> Result<Option<Arc<Vec<Vec<u8>>>>> {
        let mut unviewed = hold(&self.unviewed);
        unviewed.retain(|(_, until, _)| *until > now);
        if let Some((.., why)) = unviewed.iter().find(|(own, ..)| own == view) {
            return Err(Error::Failure(why.clone()));
        }
        drop(unviewed);
        let mut views = hold(&self.views);
        views.retain(|seen| seen.until > now);
        let found = views.iter().find(|seen| seen.view == *view);
        Ok(found.map(|seen| seen.parts.clone()))
    }

    /// Remembers a refusal that is the file's own. Another moment can bring anything else.
    fn unviewed(&self, view: View, now: i64, why: Error) -> Error {
        if let Error::Failure(failure) = &why
            && failure.code == Code::Invalid
        {
            let mut unviewed = hold(&self.unviewed);
            unviewed.push_back((view, now + VIEW_MS, failure.clone()));
            if unviewed.len() > UNVIEWED {
                unviewed.pop_front();
            }
        }
        why
    }

    fn view(&self, view: View, now: i64, parts: Vec<Vec<u8>>) -> Arc<Vec<Vec<u8>>> {
        let parts = Arc::new(parts);
        let mut views = hold(&self.views);
        views.push_back(Seen {
            view,
            until: now + VIEW_MS,
            parts: parts.clone(),
        });
        let size = |seen: &Seen| seen.parts.iter().map(Vec::len).sum::<usize>();
        // The oldest go first.
        while views.iter().map(size).sum::<usize>() > VIEWS {
            views.pop_front();
        }
        parts
    }
}

/// Places for what costs the server much. One person never has all of them, so that somebody who
/// is slow, or means harm, doesn't stand in everybody's way.
struct Seats {
    all: Arc<Semaphore>,
    each: usize,
    own: Mutex<HashMap<Id, Weak<Semaphore>>>,
}

/// It is free again when this goes.
struct Seat {
    _own: OwnedSemaphorePermit,
    _all: OwnedSemaphorePermit,
}

impl Seats {
    fn new(all: usize, each: usize) -> Self {
        Self {
            all: Arc::new(Semaphore::new(all)),
            each,
            own: Mutex::default(),
        }
    }

    fn of(&self, user: &Id) -> Arc<Semaphore> {
        let mut own = hold(&self.own);
        own.retain(|_, seats| seats.strong_count() > 0);
        let known = own.get(user).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let seats = Arc::new(Semaphore::new(self.each));
            own.insert(user.clone(), Arc::downgrade(&seats));
            seats
        })
    }

    async fn take(&self, user: &Id) -> Result<Seat> {
        let wait = async {
            // One's own first, so that nobody waits with a place of everybody's in hand.
            let own = self.of(user).acquire_owned().await;
            let all = self.all.clone().acquire_owned().await;
            Ok::<_, Error>(Seat {
                _own: own.map_err(anyhow::Error::from)?,
                _all: all.map_err(anyhow::Error::from)?,
            })
        };
        let seat = tokio::time::timeout(PATIENCE, wait).await;
        seat.map_err(|_| busy())?
    }
}

type Log = Files<Bucket>;

/// The log on this server's tables, storage and keys, opened on first use.
async fn log(state: &State) -> Result<&Log> {
    state
        .files()
        .log
        .get_or_try_init(|| async {
            let storage = Storage::of(state)?;
            let server = Arc::downgrade(&state.0);
            open(
                state.pool(),
                state.keys(),
                state.settings(),
                Some(storage),
                server,
            )
            .await
        })
        .await
}

/// The log on a database. Without a server only what asks for nobody's rights works.
async fn open(
    pool: &PgPool,
    ring: &Keyring,
    settings: &Settings,
    storage: Option<Storage>,
    server: Weak<Inner>,
) -> Result<Log> {
    let days = settings.env.get("FILE_RETENTION_DAYS");
    let retention = days
        .and_then(|days| days.parse::<u64>().ok())
        .filter(|days| *days > 0)
        .map(|days| Duration::from_secs(days.max(30) * 24 * 60 * 60));
    let grace = Duration::from_millis(GRACE_MS.unsigned_abs());
    let policy = Policy::new(retention, grace).map_err(from_log)?;
    let opened = Files::hosted(
        pool.clone(),
        Arc::new(host::Desk(server)),
        Arc::new(Bucket(storage)),
        Arc::new(Keys::load(pool, ring).await?),
        Arc::new(Now(settings.clock.clone())),
        policy.max_bytes(MAX_FILE),
    );
    opened.await.map_err(from_log)
}

/// The bucket, in the log's words. None only where a restore finds no storage set up:
/// it is empty then, and nothing can be read from it.
pub(super) struct Bucket(Option<Storage>);

impl Bucket {
    fn there(&self) -> Result<&Storage, StoreError> {
        let missing = || StoreError::Failed("no storage is set up".into());
        self.0.as_ref().ok_or_else(missing)
    }
}

fn fault(fault: Fault) -> StoreError {
    match fault {
        Fault::Exists => StoreError::Exists,
        Fault::TooLarge => StoreError::TooLarge,
        Fault::Failed => StoreError::Failed("no answer or a refusal".into()),
        Fault::Held => StoreError::Failed("a copy only reads".into()),
    }
}

impl ObjectStore for Bucket {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        self.there()?.put(key, bytes).await.map_err(fault)
    }
    async fn get(&self, key: &str, max: usize) -> Result<Option<Vec<u8>>, StoreError> {
        self.there()?.get(key, max).await.map_err(fault)
    }
    async fn get_part(
        &self,
        key: &str,
        from: usize,
        length: usize,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        let part = self.there()?.get_part(key, from, length).await;
        part.map_err(fault)
    }
    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.there()?.delete(key).await.map_err(fault)
    }
    async fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        match &self.0 {
            Some(storage) => storage.list(prefix).await.map_err(fault),
            None => Ok(Vec::new()),
        }
    }
}

struct Now(crate::Clock);

impl Clock for Now {
    fn now_ms(&self) -> i64 {
        self.0.now()
    }
}

/// The log's keys: random ones in `file_keys`, sealed like everything else, so that a
/// rotation of the server's key only seals them again. Version 0 is the key of the
/// digests, and never changes.
struct Keys(BTreeMap<u32, Zeroizing<[u8; 32]>>);

const LOG_KEY: &str = "file.log.key";

fn key_context(version: i32) -> Context {
    Context::new(LOG_KEY).record(version.to_string())
}

impl Keys {
    async fn load(pool: &PgPool, ring: &Keyring) -> Result<Self> {
        for version in [0, 1] {
            let key = Zeroizing::new(rand::random::<[u8; 32]>());
            let text = Zeroizing::new(key.iter().map(|b| format!("{b:02x}")).collect::<String>());
            let sealed = ring.seal_string(&key_context(version), &text);
            // Of several processes that start at once, the first one's key is kept.
            sqlx::query("INSERT INTO file_keys VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(version)
                .bind(sealed.map_err(anyhow::Error::from)?)
                .execute(pool)
                .await?;
        }
        let rows: Vec<(i32, String)> = sqlx::query_as("SELECT version, sealed FROM file_keys")
            .fetch_all(pool)
            .await?;
        let mut keys = BTreeMap::new();
        for (version, sealed) in rows {
            let text = ring.open_string(&key_context(version), &sealed);
            let text = Zeroizing::new(text.map_err(anyhow::Error::from)?);
            let key = unhex(&text).ok_or_else(|| anyhow::anyhow!("a file key is malformed"))?;
            keys.insert(version.unsigned_abs(), key);
        }
        Ok(Self(keys))
    }
}

fn unhex(text: &str) -> Option<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    if text.len() != 64 {
        return None;
    }
    for (byte, digits) in key.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
    }
    Some(key)
}

impl KeyProvider for Keys {
    fn current(&self) -> u32 {
        self.0.keys().next_back().copied().unwrap_or(1)
    }
    fn key(&self, version: u32) -> Option<Zeroizing<[u8; 32]>> {
        self.0.get(&version).filter(|_| version > 0).cloned()
    }
    fn digest_key(&self) -> Zeroizing<[u8; 32]> {
        self.0[&0].clone()
    }
}

/// A restore couldn't bring this back.
const LOST: &str = "The content of this version was lost before a backup was restored. \
     Restore an older version, or save the file again.";

/// What the log answers, in words for people.
fn from_log(e: aulora_files::Error) -> Error {
    use aulora_files::Error as Log;
    let later = |why: &str| Error::new(Code::Unavailable, why);
    match e {
        Log::Denied => Error::not_found(),
        Log::Reused => Error::conflict("That save ID was already used for something else."),
        Log::Expired => Error::new(
            Code::Expired,
            "This was never saved, and it's too old to save now.",
        ),
        Log::Moved => {
            Error::conflict("Somebody changed the file meanwhile. Look at it again first.")
        }
        Log::Gone => Error::invalid("The content of that version is no longer kept."),
        Log::Lost => Error::invalid(LOST),
        Log::StageLost | Log::Unknown => later("That took too long. Try again."),
        Log::Full(why) => Error::conflict(why),
        Log::Closed => later("Files can't be changed while the server is being restored."),
        Log::Store(_) => later("The file storage didn't answer. Try again."),
        Log::Invalid(why) => Error::invalid(format!("That doesn't work: {why}.")),
        Log::Db(e) => Error::Database(e),
        e @ (Log::Missing
        | Log::Altered
        | Log::NoKey(_)
        | Log::Host(_)
        | Log::Migrate(_)
        | Log::Losses(_)) => Error::Internal(anyhow::anyhow!("the file log: {e}")),
    }
}

fn format_of(name: &str) -> Result<api::Format> {
    let value = serde_json::Value::from(name);
    Ok(serde_json::from_value(value)?)
}

fn to_format(format: api::Format) -> aulora_files::Format {
    use aulora_files::Format as Log;
    match format {
        api::Format::Docx => Log::Docx,
        api::Format::Xlsx => Log::Xlsx,
        api::Format::Pptx => Log::Pptx,
        api::Format::Pdf => Log::Pdf,
        api::Format::Png => Log::Png,
        api::Format::Jpeg => Log::Jpeg,
        api::Format::Gif => Log::Gif,
        api::Format::Webp => Log::Webp,
        api::Format::Text => Log::Text,
    }
}
