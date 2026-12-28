//! What a feature's importer works with.
use super::{
    fields::{clean, milliseconds},
    source::{BATCH_ROWS, Manifest, Source},
};
use crate::{Env, Error, Result, Settings, State};
use aulora_api::Id;
use aulora_crypto::{Context, Keyring, is_sealed};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use std::{
    collections::{BTreeMap, HashSet},
    pin::Pin,
    sync::Arc,
};

pub(super) type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

/// For statements that join whole tables. Freshly filled ones have no statistics, and if
/// Postgres takes a set for tiny, a nested loop compares each row with each other one, for
/// hours. Compiling a plan never pays off here either, and wrong costs could ask for it.
///
/// This doesn't make every join safe: join by one unique ID, and compare the rest after.
pub const LARGE_SETS: [&str; 2] = ["SET LOCAL enable_nestloop = off", "SET LOCAL jit = off"];

/// Where Better Auth kept accounts.
pub const USER: &str = "_components/betterAuth/user";

/// One row of 1.x.
#[derive(Clone, Debug)]
pub struct Old<T> {
    /// Convex's `_id`. Keep it, because encryption is bound to it.
    pub id: String,
    /// Convex's `_creationTime`, in whole milliseconds.
    pub created_at: i64,
    pub row: T,
}

/// Work on rows that are stored already, with a transaction of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The IDs that it is about, for example channels.
    pub of: Vec<String>,
    /// How much of the table that is, to show how far the import has come.
    pub rows: u64,
}

/// Moves one feature's part of one 1.x table.
///
/// The framework reads the table, checks references, writes each batch in one
/// transaction together with its checkpoint, and records what became of every
/// row. An interrupted batch leaves nothing behind and is simply run again.
pub trait Import: Send + Sync + 'static {
    /// The feature, by its name in `tables.rs`.
    const FEATURE: &'static str;
    /// The table, as the export's manifest names it.
    const TABLE: &'static str;
    /// Parts of other tables that must be complete before, as feature and
    /// table. What [`REFERENCES`](Self::REFERENCES) names is added by itself.
    const AFTER: &'static [(&'static str, &'static str)] = &[];
    /// How many rows share a transaction. Fewer for rows that take long: a run that
    /// stopped begins with the first row that wasn't committed.
    const BATCH: usize = BATCH_ROWS;
    /// A query for how many rows the [`parts`](Self::parts) have written, ever. Another
    /// connection asks it while one of them runs, so only something like a sequence works.
    const WRITTEN: Option<&'static str> = None;
    /// Fields that name rows of other tables, or people.
    const REFERENCES: &'static [Reference] = &[];
    /// The fields that this part needs. A row that doesn't fit is rejected.
    type Row: DeserializeOwned + Send;

    /// Stores a batch. What isn't stored must be named with [`Target::leave`],
    /// [`Target::pass`] or [`Target::reject`]. If Postgres refuses a value, the
    /// framework tries each row alone and rejects the ones at fault.
    fn store(to: &mut Target, rows: Vec<Old<Self::Row>>)
    -> impl Future<Output = Result<()>> + Send;

    /// What is left to do after the last row, if that is too much for one transaction.
    /// A run that stopped asks again, so what is done must not be named any more.
    fn parts(to: &mut Target) -> impl Future<Output = Result<Vec<Part>>> + Send {
        let _ = to;
        async { Ok(Vec::new()) }
    }

    /// Does one of the [`parts`](Self::parts). It is committed before the next one.
    fn part(to: &mut Target, part: Part) -> impl Future<Output = Result<()>> + Send {
        let _ = (to, part);
        async { Ok(()) }
    }

    /// Runs once after everything else, for what needs the whole table, such as
    /// rows that name each other. Use [`parts`](Self::parts) for a table that can have
    /// millions of rows.
    fn finish(to: &mut Target) -> impl Future<Output = Result<()>> + Send {
        let _ = to;
        async { Ok(()) }
    }

    /// Compares stored rows with the database for `--verify` and names each
    /// mismatch with [`Target::differs`]. Read the columns, don't store again.
    fn compare(
        to: &mut Target,
        rows: Vec<Old<Self::Row>>,
    ) -> impl Future<Output = Result<()>> + Send;
}

/// Compares what a whole feature decides after an import with 1.x.
pub trait Check: Send + Sync + 'static {
    const FEATURE: &'static str;
    /// Returns one sentence for the report, about what was compared.
    fn run(state: &State, to: &mut Target) -> impl Future<Output = Result<String>> + Send;
}

/// A field that holds an ID or a list of IDs.
#[derive(Clone, Copy, Debug)]
pub struct Reference {
    pub(super) field: &'static str,
    /// Feature and table. `None` means a person or bot.
    pub(super) to: Option<(&'static str, &'static str)>,
    pub(super) missing: Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Missing {
    /// The row means nothing without it and stays behind.
    Row,
    /// Only the field goes, or the one entry of a list.
    Field,
    /// Someone whose account 1.x deleted gets an empty, closed account.
    Former,
}

impl Reference {
    /// A row of another table. Without it, this row stays behind.
    pub const fn needs(field: &'static str, feature: &'static str, table: &'static str) -> Self {
        Self {
            field,
            to: Some((feature, table)),
            missing: Missing::Row,
        }
    }
    /// A row of another table. Without it, the field is dropped.
    pub const fn may(field: &'static str, feature: &'static str, table: &'static str) -> Self {
        Self {
            field,
            to: Some((feature, table)),
            missing: Missing::Field,
        }
    }
    /// A person whose account must still exist. Otherwise the row stays behind.
    pub const fn needs_person(field: &'static str) -> Self {
        Self {
            field,
            to: None,
            missing: Missing::Row,
        }
    }
    /// A person in shared history. 1.x deleted accounts completely, and 2.0
    /// keeps an empty row for them, so one is made if needed.
    pub const fn person(field: &'static str) -> Self {
        Self {
            field,
            to: None,
            missing: Missing::Former,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Stored,
    /// Another feature's part of the same table takes it.
    Passed,
    Left,
    Rejected,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Passed => "passed",
            Self::Left => "left",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Left,
    Rejected,
    /// A reference that led nowhere.
    Unresolved,
    Noted,
    /// The database isn't what the export says.
    Difference,
    /// Someone's access or sign-in isn't what it was.
    Changed,
    /// The same, but listed in `changes-from-1x.md`.
    Expected,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Rejected => "rejected",
            Self::Unresolved => "unresolved",
            Self::Noted => "noted",
            Self::Difference => "difference",
            Self::Changed => "changed",
            Self::Expected => "expected",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Note {
    pub row: String,
    pub kind: Kind,
    pub message: String,
}

/// The database and everything an importer may know. It can't queue jobs, send
/// mail or call another server, so an import has no effect outside. Only files go to
/// the server's own storage.
pub struct Target {
    pub(super) tx: Transaction<'static, Postgres>,
    source: Arc<Source>,
    now: i64,
    /// Rows that weren't simply stored.
    pub(super) outcomes: BTreeMap<String, Outcome>,
    pub(super) notes: Vec<Note>,
}

impl Target {
    pub(super) fn new(tx: Transaction<'static, Postgres>, source: Arc<Source>, now: i64) -> Self {
        Self {
            tx,
            source,
            now,
            outcomes: BTreeMap::new(),
            notes: Vec::new(),
        }
    }

    pub fn db(&mut self) -> &mut PgConnection {
        &mut self.tx
    }
    /// Plans the rest of this transaction for [`LARGE_SETS`]. Don't use it before looking
    /// up single rows of another table, because those want the loop.
    pub async fn large_sets(&mut self) -> Result<()> {
        for setting in LARGE_SETS {
            sqlx::query(setting).execute(self.db()).await?;
        }
        Ok(())
    }
    /// Opens what 1.x sealed, and seals what it left open.
    pub fn keys(&self) -> Arc<Keyring> {
        self.source.keys.clone()
    }
    /// The operator's variables, as the server will read them.
    pub fn env(&self) -> Env {
        self.source.settings.env.clone()
    }
    /// For the file storage, and for nothing else that is outside the database.
    pub(crate) fn settings(&self) -> &Settings {
        &self.source.settings
    }
    pub fn manifest(&self) -> &Manifest {
        &self.source.manifest
    }
    /// The export, for stored files.
    pub fn source(&self) -> Arc<Source> {
        self.source.clone()
    }
    pub fn now(&self) -> i64 {
        self.now
    }

    fn note(&mut self, row: &str, kind: Kind, message: impl Into<String>) {
        self.notes.push(Note {
            row: row.into(),
            kind,
            message: message.into(),
        });
    }

    /// The row stays behind, and nobody loses anything: it is a leftover that
    /// 1.x didn't use either.
    pub fn leave(&mut self, id: &str, why: impl Into<String>) {
        self.outcomes.insert(id.into(), Outcome::Left);
        self.note(id, Kind::Left, why);
    }
    /// The row should have been stored and can't be. The import can't be
    /// verified until the operator accepts that.
    pub fn reject(&mut self, id: &str, why: impl Into<String>) {
        self.outcomes.insert(id.into(), Outcome::Rejected);
        self.note(id, Kind::Rejected, why);
    }
    /// Another feature's part of this table takes the row.
    pub fn pass(&mut self, id: &str) {
        self.outcomes.insert(id.into(), Outcome::Passed);
    }
    /// The row is stored without something that it named, which is gone.
    pub fn unresolved(&mut self, id: &str, what: impl Into<String>) {
        self.note(id, Kind::Unresolved, what);
    }
    /// Something about a stored row that the operator should know.
    pub fn noted(&mut self, id: &str, what: impl Into<String>) {
        self.note(id, Kind::Noted, what);
    }
    /// The database doesn't hold what the export says. For verification.
    pub fn differs(&mut self, id: &str, what: impl Into<String>) {
        self.note(id, Kind::Difference, what);
    }
    /// This person's access or sign-in isn't what it was. Nothing may cause
    /// that, so it stops the import.
    pub fn changed(&mut self, user: &str, what: impl Into<String>) {
        self.note(user, Kind::Changed, what);
    }
    /// The same for a change that `changes-from-1x.md` lists.
    pub fn expected(&mut self, user: &str, what: impl Into<String>) {
        self.note(user, Kind::Expected, what);
    }

    /// Which of these IDs exist in another part that is complete.
    pub async fn stored<I: AsRef<str> + Sync>(
        &mut self,
        feature: &str,
        table: &str,
        ids: &[I],
    ) -> Result<HashSet<String>> {
        let ids: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM import_rows WHERE feature = $1 AND source = $2
             AND outcome = 'stored' AND id = ANY($3)",
        )
        .persistent(false)
        .bind(feature)
        .bind(table)
        .bind(ids)
        .fetch_all(self.db())
        .await?;
        Ok(found.into_iter().collect())
    }

    /// Which of these people and bots 1.x still had. Whoever only appears in
    /// shared history doesn't count.
    pub async fn people<I: AsRef<str> + Sync>(&mut self, ids: &[I]) -> Result<HashSet<String>> {
        let ids: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM users u WHERE id = ANY($1) AND NOT EXISTS (SELECT 1 FROM import_rows r
                WHERE r.feature = 'import' AND r.source = 'former' AND r.id = u.id)",
        )
        .persistent(false)
        .bind(ids)
        .fetch_all(self.db())
        .await?;
        Ok(found.into_iter().collect())
    }

    /// A whole table at once. Only for tables that stay small, or for a check
    /// that needs all of it. Rows that don't fit are left out, because they
    /// were rejected before.
    pub async fn table<T: DeserializeOwned>(&mut self, table: &str) -> Result<Vec<Old<T>>> {
        let mut rows = Vec::new();
        let mut batches = self.source.batches(table, 0, BATCH_ROWS);
        while let Some(batch) = batches.recv().await {
            for (number, text) in batch?.lines {
                if let Ok(raw) = Raw::parse(number, &text)
                    && let Ok(row) = serde_json::from_value(raw.value)
                {
                    rows.push(Old {
                        id: raw.id,
                        created_at: raw.created_at,
                        row,
                    });
                }
            }
        }
        Ok(rows)
    }

    /// A sealed value as 2.0 stores it. The envelope stays as it is. A value
    /// that 1.x never sealed, but still showed, is sealed now.
    pub fn sealed(
        &mut self,
        id: &str,
        what: &str,
        context: &Context,
        value: String,
    ) -> Result<String> {
        if !is_sealed(&value) {
            let sealed = self.source.keys.seal_string(context, &value);
            return Ok(sealed.map_err(anyhow::Error::from)?);
        }
        if let Err(e) = self.source.keys.open_string(context, &value) {
            // Every key was proven, so 1.x couldn't read this value either.
            self.noted(id, format!("{what} can't be opened, as in 1.x: {e}"));
        }
        Ok(value)
    }

    /// Whether two stored values say the same, one from 1.x and one from here.
    pub fn same_sealed(&self, context: &Context, old: Option<&str>, new: Option<&str>) -> bool {
        let (Some(old), Some(new)) = (old, new) else {
            return old.is_none() && new.is_none();
        };
        if old == new {
            return true;
        }
        let new = self.source.keys.open_string(context, new);
        !is_sealed(old) && new.is_ok_and(|new| new == old)
    }

    pub(super) fn mark(&self) -> (BTreeMap<String, Outcome>, usize) {
        (self.outcomes.clone(), self.notes.len())
    }
    pub(super) fn back_to(&mut self, (outcomes, notes): (BTreeMap<String, Outcome>, usize)) {
        self.outcomes = outcomes;
        self.notes.truncate(notes);
    }
}

/// A row before its feature has looked at it.
#[derive(Clone, Debug)]
pub(super) struct Raw {
    pub id: String,
    pub created_at: i64,
    pub value: Value,
}

impl Raw {
    /// An error holds the name to report the line under, and what is wrong.
    pub fn parse(number: u64, text: &str) -> std::result::Result<Self, (String, &'static str)> {
        let line = || format!("line {}", number + 1);
        let Ok(mut value) = serde_json::from_str::<Value>(text) else {
            return Err((line(), "it isn't JSON"));
        };
        clean(&mut value);
        let Some(id) = value["_id"].as_str().map(str::to_owned) else {
            return Err((line(), "it has no ID"));
        };
        if Id::new(&*id).is_none() {
            return Err((line(), "its ID has characters that no ID has"));
        }
        let Some(created_at) = milliseconds(&value["_creationTime"]) else {
            return Err((id, "it has no creation time"));
        };
        Ok(Self {
            id,
            created_at,
            value,
        })
    }
}

type BatchFn = for<'a> fn(&'a mut Target, Vec<Raw>) -> Boxed<'a, ()>;
type PartsFn = for<'a> fn(&'a mut Target) -> Boxed<'a, Vec<Part>>;
type PartFn = for<'a> fn(&'a mut Target, Part) -> Boxed<'a, ()>;
type FinishFn = for<'a> fn(&'a mut Target) -> Boxed<'a, ()>;
type CheckFn = for<'a> fn(&'a State, &'a mut Target) -> Boxed<'a, String>;

/// An [`Import`] as the framework calls it.
#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub(super) feature: &'static str,
    pub(super) table: &'static str,
    pub(super) after: &'static [(&'static str, &'static str)],
    pub(super) batch: usize,
    pub(super) references: &'static [Reference],
    pub(super) store: BatchFn,
    pub(super) written: Option<&'static str>,
    pub(super) parts: PartsFn,
    pub(super) part: PartFn,
    pub(super) finish: FinishFn,
    pub(super) compare: BatchFn,
}

impl Entry {
    pub(crate) fn new<I: Import>() -> Self {
        Self {
            feature: I::FEATURE,
            table: I::TABLE,
            after: I::AFTER,
            batch: I::BATCH,
            references: I::REFERENCES,
            store: store::<I>,
            written: I::WRITTEN,
            parts: parts::<I>,
            part: part::<I>,
            finish: finish::<I>,
            compare: compare::<I>,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CheckEntry {
    pub(super) feature: &'static str,
    pub(super) run: CheckFn,
}

impl CheckEntry {
    pub(crate) fn new<C: Check>() -> Self {
        Self {
            feature: C::FEATURE,
            run: check::<C>,
        }
    }
}

/// Serde's message can quote the value, which may be private. Only the name of
/// a missing field is safe.
fn misfit(e: &serde_json::Error) -> String {
    let message = e.to_string();
    if message.starts_with("missing field") {
        format!("it is malformed: {message}")
    } else {
        "it is malformed: a field has the wrong type".into()
    }
}

fn typed<I: Import>(rows: Vec<Raw>, mut misfits: impl FnMut(&str, String)) -> Vec<Old<I::Row>> {
    let mut fitting = Vec::with_capacity(rows.len());
    for raw in rows {
        match serde_json::from_value(raw.value) {
            Ok(row) => fitting.push(Old {
                id: raw.id,
                created_at: raw.created_at,
                row,
            }),
            Err(e) => misfits(&raw.id, misfit(&e)),
        }
    }
    fitting
}

fn store<I: Import>(to: &mut Target, rows: Vec<Raw>) -> Boxed<'_, ()> {
    let rows = typed::<I>(rows, |id, why| to.reject(id, why));
    Box::pin(I::store(to, rows))
}
fn parts<I: Import>(to: &mut Target) -> Boxed<'_, Vec<Part>> {
    Box::pin(I::parts(to))
}
fn part<I: Import>(to: &mut Target, part: Part) -> Boxed<'_, ()> {
    Box::pin(I::part(to, part))
}
fn finish<I: Import>(to: &mut Target) -> Boxed<'_, ()> {
    Box::pin(I::finish(to))
}
fn compare<I: Import>(to: &mut Target, rows: Vec<Raw>) -> Boxed<'_, ()> {
    let rows = typed::<I>(rows, |id, why| to.differs(id, why));
    Box::pin(I::compare(to, rows))
}
fn check<'a, C: Check>(state: &'a State, to: &'a mut Target) -> Boxed<'a, String> {
    Box::pin(C::run(state, to))
}

/// What Postgres refused about a value, or `None` if the fault lies elsewhere.
pub(super) fn refused(e: &Error) -> Option<String> {
    let Error::Database(sqlx::Error::Database(e)) = e else {
        return None;
    };
    let code = e.code()?;
    let data = code.starts_with("22") || code.starts_with("23");
    data.then(|| {
        let rule = e.constraint().unwrap_or(&code);
        format!("the database refuses it ({rule})")
    })
}
