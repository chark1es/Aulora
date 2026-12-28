//! Google Docs, Sheets and Slides. They stay in Drive. A person keeps those that they
//! picked in a list of their own, looks at them here, and has Google write a copy as an
//! Office file or a PDF.
//!
//! **Nothing goes from here to the Google document.** A copy is a file like any other. When
//! it is fetched again that is a new version, and if somebody has changed the copy
//! meanwhile, the two wait beside each other for a decision.
use super::{
    act::{Act, author, saved, work},
    drive::{from_sync, google, throttle},
    edit, from_log,
    host::access,
    live::ANSWER,
    log,
    picked::done,
    rights::{self, Hold},
    to_format,
};
use crate::{
    Answer, Caller, Ctx, Error, Handle, Result, State, View, access as policy, connections, new_id,
    stored_id,
};
use aulora_api::{
    Code, Id,
    documents::TextKind,
    files::{
        self as api, CopyOf, Format, GoogleFile, GoogleKind, GoogleView, OpenedGoogle, Refreshed,
        Saved,
    },
};
use aulora_crypto::Context;
use aulora_drive_sync::{Call, DriveError};
use aulora_files::{Attach, Receipt, Step};
use aulora_google_drive::Native;
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection};

pub(super) const NAME: &str = "file.google.name";
/// An export takes Google a while.
const EXPORT_MS: i64 = 60_000;
const LOOK_MS: i64 = 15_000;
/// More than anybody keeps in a list that they made by hand.
const MOST: i64 = 500;

pub(super) fn kind_of(mime: &str) -> Option<GoogleKind> {
    match mime.strip_prefix("application/vnd.google-apps.")? {
        "document" => Some(GoogleKind::Document),
        "spreadsheet" => Some(GoogleKind::Spreadsheet),
        "presentation" => Some(GoogleKind::Presentation),
        _ => None,
    }
}

fn kind_name(kind: GoogleKind) -> &'static str {
    match kind {
        GoogleKind::Document => "document",
        GoogleKind::Spreadsheet => "spreadsheet",
        GoogleKind::Presentation => "presentation",
    }
}

fn read_kind(name: &str) -> Result<GoogleKind> {
    Ok(serde_json::from_value(name.into())?)
}

/// The Office format that Google writes it in.
fn office(kind: GoogleKind) -> Format {
    match kind {
        GoogleKind::Document => Format::Docx,
        GoogleKind::Spreadsheet => Format::Xlsx,
        GoogleKind::Presentation => Format::Pptx,
    }
}

/// An ID as Google makes them, which can't leave its place in an address.
fn plain(drive_file: &str) -> bool {
    let fine = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (1..=256).contains(&drive_file.len()) && drive_file.bytes().all(fine)
}

fn call(connection: &str, timeout_ms: i64) -> Call {
    Call {
        grant: connection.to_owned(),
        timeout_ms,
        shared_drive: None,
    }
}

/// What it is right now, with its time in milliseconds.
pub(super) async fn look(
    state: &State,
    connection: &str,
    drive_file: &str,
) -> Result<(Native, i64)> {
    let google = google(state).await?;
    let found = google.native(&call(connection, LOOK_MS), drive_file).await;
    let found = found.map_err(|e| from_sync(e.into()))?;
    let at: jiff::Timestamp = found.modified.parse().map_err(anyhow::Error::from)?;
    Ok((found, at.as_millisecond()))
}

/// Has Google write it in this format.
async fn export(
    state: &State,
    connection: &str,
    drive_file: &str,
    native: &Native,
    format: Format,
) -> Result<Vec<u8>> {
    if native.trashed {
        return Err(Error::invalid("It is in Google Drive's trash."));
    }
    if !native.can_download {
        return Err(Error::invalid("Its owner doesn't let you copy it."));
    }
    let google = google(state).await?;
    let mut call = call(connection, EXPORT_MS);
    call.shared_drive = native.drive_id.clone();
    let bytes = google.export(&call, drive_file, to_format(format).mime());
    bytes.await.map_err(|e| match e {
        DriveError::Refused(_) => {
            Error::invalid("Google doesn't write a copy of this one. Above 10 MB it never does.")
        }
        e => from_sync(e.into()),
    })
}

/// One document in somebody's list.
pub(super) struct Entry {
    pub id: Id,
    /// None if the connection has ended.
    connection: Option<String>,
    pub drive_file: String,
    pub kind: GoogleKind,
    name: String,
    modified_at: i64,
    added_at: i64,
}

type Row = (String, Option<String>, String, String, String, i64, i64);
const ENTRY: &str = "SELECT g.id, c.id, g.drive_file, g.kind, g.name, g.modified_at, g.added_at
     FROM google_files g
     LEFT JOIN connections c ON c.id = g.connection_id AND c.user_id = g.user_id
        AND c.service = 'google_drive' AND c.lost IS NULL
     WHERE g.user_id = $1";

fn entry(row: Row) -> Result<Entry> {
    let (id, connection, drive_file, kind, name, modified_at, added_at) = row;
    Ok(Entry {
        id: stored_id(id)?,
        connection,
        drive_file,
        kind: read_kind(&kind)?,
        name,
        modified_at,
        added_at,
    })
}

impl Entry {
    fn shown(self, state: &State) -> GoogleFile {
        let context = Context::new(NAME).record(self.id.as_str());
        let name = state.keys().open_string(&context, &self.name);
        GoogleFile {
            name: name
                .inspect_err(|e| eprintln!("a stored name can't be opened: {e}"))
                .ok(),
            kind: self.kind,
            modified_at: self.modified_at,
            added_at: self.added_at,
            connected: self.connection.is_some(),
            id: self.id,
        }
    }

    pub fn connection(&self) -> Result<&str> {
        self.connection.as_deref().ok_or_else(|| {
            Error::invalid("Connect Google Drive and pick this one again to see it here.")
        })
    }
}

/// The caller's own, and nobody else's.
pub(super) async fn own(state: &State, caller: &Caller, id: &Id) -> Result<Entry> {
    let mut db = state.pool().acquire().await?;
    policy::member(&mut db, &caller.user, false, state.now()).await?;
    let row: Option<Row> = sqlx::query_as(AssertSqlSafe(format!("{ENTRY} AND g.id = $2")))
        .bind(caller.user.as_str())
        .bind(id.as_str())
        .fetch_optional(&mut *db)
        .await?;
    entry(row.ok_or_else(Error::not_found)?)
}

/// Writes down what Drive just said, and gives the entry with it.
async fn note(
    state: &State,
    caller: &Caller,
    connection: &str,
    drive_file: &str,
    native: &Native,
    modified_at: i64,
) -> Result<Entry> {
    let kind = kind_of(&native.mime).ok_or_else(|| {
        Error::invalid("Only Google Docs, Sheets and Slides can be kept here like this.")
    })?;
    let now = state.now();
    let mut tx = state.pool().begin().await?;
    // Two that add the same one wait for each other, and it keeps its first ID.
    let id: String = sqlx::query_scalar(
        "INSERT INTO google_files (id, user_id, connection_id, drive_file, kind, name,
            modified_at, added_at)
         VALUES ($1, $2, $3, $4, $5, '', $6, $7)
         ON CONFLICT (user_id, drive_file) DO UPDATE SET connection_id = $3, kind = $5,
            modified_at = $6
         RETURNING id",
    )
    .bind(new_id(now).as_str())
    .bind(caller.user.as_str())
    .bind(connection)
    .bind(drive_file)
    .bind(kind_name(kind))
    .bind(modified_at)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    let context = Context::new(NAME).record(id.as_str());
    let name = state.keys().seal_string(&context, &native.name);
    sqlx::query("UPDATE google_files SET name = $2 WHERE id = $1")
        .bind(&id)
        .bind(name.map_err(anyhow::Error::from)?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    own(state, caller, &stored_id(id)?).await
}

impl Act for api::AddGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<GoogleFile> {
        throttle(state, caller).await?;
        if !plain(&self.drive_file) {
            return Err(Error::invalid("That isn't a file in Google Drive."));
        }
        {
            let mut db = state.pool().acquire().await?;
            let (user, now) = (&caller.user, state.now());
            policy::member(&mut db, user, true, now).await?;
            connections::require_pick(&mut db, user, &self.connection, &self.drive_file, now)
                .await?;
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM google_files WHERE user_id = $1")
                    .bind(user.as_str())
                    .fetch_one(&mut *db)
                    .await?;
            if count >= MOST {
                return Err(Error::invalid(
                    "Your list is full. Remove a document that you don't need here first.",
                ));
            }
        }
        let connection = self.connection.as_str();
        let (native, at) = look(state, connection, &self.drive_file).await?;
        if native.trashed {
            return Err(Error::invalid("It is in Google Drive's trash."));
        }
        let entry = note(state, caller, connection, &self.drive_file, &native, at).await?;
        Ok(entry.shown(state))
    }
}

impl Answer for api::GetGoogleFiles {
    async fn run(self, view: &mut View) -> Result<Vec<GoogleFile>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        policy::member(view.db(), &user, false, now).await?;
        let rows: Vec<Row> = sqlx::query_as(AssertSqlSafe(format!(
            "{ENTRY} ORDER BY g.modified_at DESC, g.id"
        )))
        .bind(user.as_str())
        .fetch_all(view.db())
        .await?;
        let entries = rows.into_iter().map(entry);
        entries.map(|entry| Ok(entry?.shown(&state))).collect()
    }
}

impl Handle for api::RemoveGoogle {
    /// Copies stay. They only can't be fetched again.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = ctx.user()?;
        sqlx::query("DELETE FROM google_files WHERE id = $1 AND user_id = $2")
            .bind(self.google.as_str())
            .bind(user.as_str())
            .execute(ctx.db())
            .await?;
        ctx.emit(
            format!("user:{user}"),
            "google_file",
            json!({"id": self.google}),
        );
        Ok(())
    }
}

/// The files here that Google wrote from it and that this person may still read.
async fn copies(state: &State, user: &Id, google: &Id) -> Result<Vec<Id>> {
    let mut db = state.pool().acquire().await?;
    let files: Vec<String> = sqlx::query_scalar(
        "SELECT file_id FROM google_copies WHERE google_file = $1 ORDER BY fetched_at DESC, file_id
         LIMIT 100",
    )
    .bind(google.as_str())
    .fetch_all(&mut *db)
    .await?;
    let mut seen = Vec::new();
    for file in files {
        match rights::reads(&mut db, user, &file, Hold::No, state.now()).await {
            Ok(_) => seen.push(stored_id(file)?),
            Err(Error::Failure(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(seen)
}

impl Act for api::OpenGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<OpenedGoogle> {
        throttle(state, caller).await?;
        let entry = own(state, caller, &self.google).await?;
        let connection = entry.connection()?;
        let (native, at) = look(state, connection, &entry.drive_file).await?;
        let trashed = native.trashed;
        let can_copy = native.can_download && !trashed;
        let entry = note(state, caller, connection, &entry.drive_file, &native, at).await?;
        Ok(OpenedGoogle {
            copies: copies(state, &caller.user, &entry.id).await?,
            formats: match can_copy {
                true => vec![office(entry.kind), Format::Pdf],
                false => Vec::new(),
            },
            trashed,
            file: entry.shown(state),
        })
    }
}

impl Act for api::ViewGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<GoogleView> {
        let entry = own(state, caller, &self.google).await?;
        let connection = entry.connection()?;
        let format = office(entry.kind);
        let editor = edit::editor(state, format)
            .ok_or_else(|| Error::invalid("This server can't show files of this kind."))?;
        let files = state.files();
        let key = |at: i64| (entry.id.clone(), at, TextKind::Text);
        // The next part of what they have just seen, a few minutes at most.
        let known = |at: i64| {
            let parts = files.viewed(&key(at), state.now())?;
            Ok::<_, Error>(parts.map(|parts| (at, parts)))
        };
        let seen = match self.modified_at {
            Some(at) => known(at)?,
            None => None,
        };
        let (modified_at, parts) = match seen {
            Some(found) => found,
            None => {
                throttle(state, caller).await?;
                let _turn = files.turn(format!("google:{}", entry.id)).await?;
                let (native, at) = look(state, connection, &entry.drive_file).await?;
                match known(at)? {
                    Some(found) => found,
                    None => {
                        let _room = files.room(&caller.user).await?;
                        let bytes = export(state, connection, &entry.drive_file, &native, format);
                        let bytes = bytes.await?;
                        let made =
                            work(move || editor.view(format, TextKind::Text, &bytes)).await?;
                        let made = made.map_err(super::act::refused)?;
                        (at, files.view(key(at), state.now(), made))
                    }
                }
            }
        };
        let part = parts
            .get(self.part)
            .ok_or_else(|| Error::invalid("There is no such part."))?;
        Ok(GoogleView {
            modified_at,
            parts: parts.len(),
            content: serde_json::from_slice(part)?,
        })
    }
}

/// That a refresh found nothing new, if it did, and the time that it said. A repeat has to
/// hear the same, also if somebody has written in Google since. It stands with the answers to
/// edits: under the name of the request, sealed, and gone after a month.
async fn unchanged(db: &mut PgConnection, state: &State, save: &str) -> Result<Option<i64>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT google_id, answer FROM google_edits WHERE save_id = $1 AND answer IS NOT NULL",
    )
    .bind(save)
    .fetch_optional(db)
    .await?;
    let Some((google, answer)) = row else {
        return Ok(None);
    };
    let context = Context::new(ANSWER).record(format!("{google}:{save}"));
    let answer = state.keys().open_string(&context, &answer);
    let answer = serde_json::from_str(&answer.map_err(anyhow::Error::from)?)?;
    Ok(match answer {
        Refreshed::Unchanged { modified_at } => Some(modified_at),
        Refreshed::Saved { .. } => None,
    })
}

async fn keep_unchanged(state: &State, google: &Id, save: &str, modified_at: i64) -> Result<()> {
    let context = Context::new(ANSWER).record(format!("{google}:{save}"));
    let answer = serde_json::to_string(&Refreshed::Unchanged { modified_at })?;
    let answer = state.keys().seal_string(&context, &answer);
    let digest = log(state).await?.digests();
    sqlx::query(
        "INSERT INTO google_edits (google_id, save_id, digest, base, sent_at, answer)
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
    )
    .bind(google.as_str())
    .bind(save)
    .bind(digest.tag("google", save.as_bytes()))
    .bind(modified_at.to_string())
    .bind(state.now())
    .bind(answer.map_err(anyhow::Error::from)?)
    .execute(state.pool())
    .await?;
    Ok(())
}

/// The row of a copy, written together with the version that Google wrote.
struct Fetched<'a> {
    save: &'a str,
    google: &'a Id,
    file: &'a Id,
    /// The version that Google wrote before. None for a new copy.
    before: Option<i64>,
    modified_at: i64,
    now: i64,
}

impl Attach for Fetched<'_> {
    /// Two that fetch at once: the second finds another version than it started from. Both
    /// would else wait beside each other, though nobody has changed anything.
    fn lock<'a>(&'a self, db: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async move {
            // The same request, on another server, has said that nothing is new.
            let said: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT FROM google_edits WHERE save_id = $1)")
                    .bind(self.save)
                    .fetch_one(&mut *db)
                    .await?;
            if said {
                return Err(aulora_files::Error::Moved);
            }
            let revision: Option<i64> = sqlx::query_scalar(
                "SELECT revision FROM google_copies WHERE file_id = $1 FOR UPDATE",
            )
            .bind(self.file.as_str())
            .fetch_optional(db)
            .await?;
            match revision == self.before {
                true => Ok(()),
                false => Err(aulora_files::Error::Moved),
            }
        })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, receipt: &'a Receipt) -> Step<'a> {
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO google_copies (file_id, google_file, revision, modified_at, fetched_at)
                 VALUES ($1, (SELECT id FROM google_files WHERE id = $2), $3, $4, $5)
                 ON CONFLICT (file_id) DO UPDATE SET revision = $3, modified_at = $4,
                    fetched_at = $5",
            )
            .bind(self.file.as_str())
            .bind(self.google.as_str())
            .bind(receipt.revision)
            .bind(self.modified_at)
            .bind(self.now)
            .execute(db)
            .await?;
            Ok(())
        })
    }
}

/// The save ID of a request. It says what was asked, so a repeat is known without asking
/// Google, whose next export is never the same bytes.
async fn save_id(state: &State, asked: &impl serde::Serialize) -> Result<String> {
    let digest = log(state)
        .await?
        .digests()
        .tag("google", &serde_json::to_vec(asked)?);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

impl Act for api::CopyGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        throttle(state, caller).await?;
        let actor = author(state, caller, &self.once)?;
        let asked = (
            &caller.user,
            &self.once.save,
            &self.google,
            self.format,
            &self.place,
            &self.people,
        );
        let save = save_id(state, &asked).await?;
        let _turn = state.files().turn(format!("import:{}", self.file)).await?;
        if let Some(done) = done(state, caller, &self.file, &save).await? {
            return Ok(done);
        }
        if actor.epoch != self.once.epoch {
            return Err(from_log(aulora_files::Error::Expired));
        }
        let entry = own(state, caller, &self.google).await?;
        let connection = entry.connection()?;
        if self.format != office(entry.kind) && self.format != Format::Pdf {
            return Err(Error::invalid(
                "A copy is an Office file of the same kind, or a PDF.",
            ));
        }
        let _room = state.files().room(&caller.user).await?;
        // Its time first: what changes while Google writes then counts as newer, and is
        // fetched the next time.
        let (native, modified_at) = look(state, connection, &entry.drive_file).await?;
        let bytes = export(state, connection, &entry.drive_file, &native, self.format).await?;
        let format = to_format(self.format);
        let command = aulora_files::Create {
            file: self.file.to_string(),
            save: save.clone(),
            epoch: self.once.epoch,
            name: aulora_files::fitting_name(&format!("{}.{}", native.name, format.as_str())),
            format,
            access: access(&caller.user, &self.place, &self.people),
        };
        let row = Fetched {
            save: &save,
            google: &entry.id,
            file: &self.file,
            before: None,
            modified_at,
            now: state.now(),
        };
        let log = log(state).await?;
        let made = log.create_with(&actor, command, &bytes, &row).await;
        saved(made.map_err(from_log)?)
    }
}

/// Which version a new one from Google goes over: the current one if it holds what Google
/// wrote last, or else that older one, and then the two wait for a decision.
async fn base(db: &mut PgConnection, file: &Id, wrote: i64) -> Result<i64> {
    let (head, same): (i64, bool) = sqlx::query_as(
        "SELECT h.revision_id, now.digest = old.digest FROM file_heads h
         JOIN file_revisions now ON now.id = h.revision_id
         JOIN file_revisions old ON old.id = $2 WHERE h.file_id = $1",
    )
    .bind(file.as_str())
    .bind(wrote)
    .fetch_one(db)
    .await?;
    Ok(if same { head } else { wrote })
}

impl Act for api::RefreshCopy {
    async fn act(self, state: &State, caller: &Caller) -> Result<Refreshed> {
        throttle(state, caller).await?;
        let actor = author(state, caller, &self.once)?;
        let asked = (&caller.user, &self.once.save, &self.file);
        let save = save_id(state, &asked).await?;
        let _turn = state.files().turn(format!("edit:{}", self.file)).await?;
        if let Some(saved) = done(state, caller, &self.file, &save).await? {
            return Ok(Refreshed::Saved { saved });
        }
        {
            let mut db = state.pool().acquire().await?;
            if let Some(modified_at) = unchanged(&mut db, state, &save).await? {
                return Ok(Refreshed::Unchanged { modified_at });
            }
        }
        if actor.epoch != self.once.epoch {
            return Err(from_log(aulora_files::Error::Expired));
        }
        let (google, format, wrote, seen_at, base) = {
            let mut db = state.pool().acquire().await?;
            let (user, file) = (&caller.user, self.file.as_str());
            let right = rights::reads(&mut db, user, file, Hold::No, state.now()).await?;
            if !right.edit {
                return Err(Error::denied());
            }
            let row: Option<(String, String, i64, i64)> = sqlx::query_as(
                "SELECT g.id, f.format, c.revision, c.modified_at FROM google_copies c
                 JOIN google_files g ON g.id = c.google_file JOIN files f ON f.id = c.file_id
                 WHERE c.file_id = $1 AND g.user_id = $2",
            )
            .bind(file)
            .bind(user.as_str())
            .fetch_optional(&mut *db)
            .await?;
            let (google, format, wrote, seen_at) = row.ok_or_else(|| {
                Error::invalid(
                    "Only whoever has the Google document in their list and made this copy can \
                     fetch it again.",
                )
            })?;
            if !super::list::open_conflicts(&mut db, &self.file)
                .await?
                .is_empty()
            {
                return Err(Error::new(
                    Code::Conflict,
                    "Two versions of this file wait for a decision. Decide first.",
                ));
            }
            let base = base(&mut db, &self.file, wrote).await?;
            let format = super::format_of(&format)?;
            (stored_id(google)?, format, wrote, seen_at, base)
        };
        let entry = own(state, caller, &google).await?;
        let connection = entry.connection()?;
        let _room = state.files().room(&caller.user).await?;
        let (native, modified_at) = look(state, connection, &entry.drive_file).await?;
        if modified_at == seen_at {
            keep_unchanged(state, &entry.id, &save, modified_at).await?;
            return Ok(Refreshed::Unchanged { modified_at });
        }
        let bytes = export(state, connection, &entry.drive_file, &native, format).await?;
        let command = aulora_files::Save {
            file: self.file.to_string(),
            save: save.clone(),
            epoch: self.once.epoch,
            base,
        };
        let row = Fetched {
            save: &save,
            google: &entry.id,
            file: &self.file,
            before: Some(wrote),
            modified_at,
            now: state.now(),
        };
        let log = log(state).await?;
        let made = log.save_with(&actor, command, &bytes, &row).await;
        let saved = saved(made.map_err(from_log)?)?;
        Ok(Refreshed::Saved { saved })
    }
}

/// What a file's readers learn of where it comes from. Whose document it was and what it
/// is called stays with the person who has it.
pub(super) async fn copy_of(db: &mut PgConnection, user: &Id, file: &Id) -> Result<Option<CopyOf>> {
    let row: Option<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT c.modified_at, c.fetched_at, g.id FROM google_copies c
         LEFT JOIN google_files g ON g.id = c.google_file AND g.user_id = $2
         WHERE c.file_id = $1",
    )
    .bind(file.as_str())
    .bind(user.as_str())
    .fetch_optional(db)
    .await?;
    let copy = row.map(|(modified_at, fetched_at, google)| {
        Ok(CopyOf {
            modified_at,
            fetched_at,
            google: google.map(stored_id).transpose()?,
        })
    });
    copy.transpose()
}

/// With an account goes its list. Copies stay with whoever has them.
pub(super) async fn ended(ctx: &mut Ctx, user: &Id) -> Result<()> {
    sqlx::query("DELETE FROM google_files WHERE user_id = $1")
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ids_and_kinds_that_google_has_are_taken() {
        for odd in [
            "",
            "a/b",
            "../x",
            "a?b",
            "a#b",
            "a b",
            "é",
            &"a".repeat(257),
        ] {
            assert!(!plain(odd), "{odd}");
        }
        assert!(plain("a_B-9"));
        // The names are the same in the database and on the wire.
        for kind in [
            GoogleKind::Document,
            GoogleKind::Spreadsheet,
            GoogleKind::Presentation,
        ] {
            assert_eq!(read_kind(kind_name(kind)).unwrap(), kind);
            let mime = format!("application/vnd.google-apps.{}", kind_name(kind));
            assert_eq!(kind_of(&mime), Some(kind));
        }
        for other in ["application/pdf", "application/vnd.google-apps.form"] {
            assert_eq!(kind_of(other), None);
        }
    }
}
