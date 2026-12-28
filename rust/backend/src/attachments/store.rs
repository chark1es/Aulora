//! The rows, and what other features do with them inside their own transactions.
use super::places::{self, Want};
use crate::{
    Ctx, Error, Result, State,
    hub::{self, Wake},
    new_id, stored_id,
};
use aulora_api::{
    Id,
    attachments::{Place, Variant},
};
use aulora_crypto::{Context, scope};
use sqlx::{PgConnection, Row as _, postgres::PgRow};

pub(super) type Column = &'static str;

pub(super) fn seal(state: &State, scope: Column, text: &str) -> Result<String> {
    let sealed = state.keys().seal_string(&Context::new(scope), text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// `None` if there is nothing, or if it can't be opened: one damaged name must not
/// hide a whole conversation.
pub(super) fn open(state: &State, scope: Column, sealed: Option<&str>) -> Option<String> {
    let opened = state.keys().open_string(&Context::new(scope), sealed?);
    opened
        .inspect_err(|e| eprintln!("a stored {scope} can't be opened: {e}"))
        .ok()
}

#[derive(Clone, Debug)]
pub(super) struct Row {
    pub id: Id,
    pub uploader: Id,
    pub place: Place,
    pub ready: bool,
    pub size: u64,
    pub thumbnail_size: Option<u64>,
    pub name: Option<String>,
    pub mime: Option<String>,
    pub detected: Option<String>,
    pub dimensions: Option<String>,
    pub blurhash: Option<String>,
    pub created_at: i64,
    /// Something uses it, as far as `attachment_uses` says.
    pub held: bool,
}

fn row(row: &PgRow) -> Result<Row> {
    let (kind, key): (String, Option<String>) = (row.try_get("place")?, row.try_get("place_id")?);
    let place = match (kind.as_str(), key) {
        ("own", _) => Place::Own,
        ("channel", Some(id)) => Place::Channel(stored_id(id)?),
        ("board", Some(id)) => Place::Board(stored_id(id)?),
        ("profile", _) => Place::Profile,
        ("workspace", _) => Place::Workspace,
        _ => return Err(anyhow::anyhow!("a stored place is unknown").into()),
    };
    let size = |n: i64| u64::try_from(n).unwrap_or(0);
    Ok(Row {
        id: stored_id(row.try_get("id")?)?,
        uploader: stored_id(row.try_get("uploader")?)?,
        place,
        ready: row.try_get::<String, _>("state")? == "ready",
        size: size(row.try_get("size")?),
        thumbnail_size: row.try_get::<Option<i64>, _>("thumbnail_size")?.map(size),
        name: row.try_get("name")?,
        mime: row.try_get("mime")?,
        detected: row.try_get("detected")?,
        dimensions: row.try_get("dimensions")?,
        blurhash: row.try_get("blurhash")?,
        created_at: row.try_get("created_at")?,
        held: row.try_get::<Option<i64>, _>("idle_since")?.is_none(),
    })
}

/// In the order asked for. What doesn't exist is left out.
pub(super) async fn find(db: &mut PgConnection, ids: &[Id]) -> Result<Vec<Row>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let rows = sqlx::query(
        "SELECT a.* FROM unnest($1::text[]) WITH ORDINALITY AS asked(id, nth)
         JOIN attachments a USING (id) ORDER BY asked.nth",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    rows.iter().map(row).collect()
}

/// One row, locked against the sweep and every other change.
pub(super) async fn lock(db: &mut PgConnection, id: &Id) -> Result<Row> {
    let found = sqlx::query("SELECT * FROM attachments WHERE id = $1 FOR UPDATE")
        .bind(id.as_str())
        .fetch_optional(db)
        .await?;
    row(&found.ok_or_else(Error::not_found)?)
}

/// What holds attachments: `chat` and a message's ID, for example.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Holder<'a> {
    pub feature: &'static str,
    pub id: &'a str,
}

/// Attaches files to something in `place`, in this order, after what is there.
///
/// Call it in your transaction, once you have checked what the change itself needs.
/// It checks that `user` may add files there, and that each file is finished
/// and either theirs and not attached yet, or in that place already. From then on
/// whoever reads the place reads the files.
pub(crate) async fn attach(
    db: &mut PgConnection,
    user: &Id,
    holder: Holder<'_>,
    place: &Place,
    ids: &[Id],
    now: i64,
) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    places::check(db, user, user, place, Want::Commit, now).await?;
    let first: i32 = sqlx::query_scalar(
        "SELECT coalesce(max(position) + 1, 0) FROM attachment_uses
         WHERE feature = $1 AND holder = $2",
    )
    .bind(holder.feature)
    .bind(holder.id)
    .fetch_one(&mut *db)
    .await?;
    // Rows are locked by ID, whatever order they are shown in.
    let mut sorted: Vec<(&Id, i32)> = ids.iter().zip(first..).collect();
    sorted.sort_unstable();
    for (id, position) in sorted {
        let row = match lock(db, id).await {
            Ok(row) if row.ready && takes(&row, user, place) => row,
            Ok(_) => return Err(unavailable()),
            Err(e) if e.code() == aulora_api::Code::NotFound => return Err(unavailable()),
            Err(e) => return Err(e),
        };
        let (kind, key) = places::columns(place, &row.uploader);
        sqlx::query(
            "UPDATE attachments SET place = $2, place_id = $3, idle_since = NULL WHERE id = $1",
        )
        .bind(id.as_str())
        .bind(kind)
        .bind(key)
        .execute(&mut *db)
        .await?;
        sqlx::query(
            "INSERT INTO attachment_uses (feature, holder, attachment_id, position)
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(holder.feature)
        .bind(holder.id)
        .bind(id.as_str())
        .bind(position)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

/// Someone else's file can be used again where it already is, and nowhere else.
fn takes(row: &Row, user: &Id, place: &Place) -> bool {
    let theirs = row.uploader == *user;
    match (&row.place, place) {
        // Each profile is a place of its own.
        (Place::Profile, Place::Profile) => theirs,
        (Place::Own, _) => theirs,
        (from, to) => from == to && (theirs || row.held),
    }
}

fn unavailable() -> Error {
    Error::new(
        aulora_api::Code::NotFound,
        "One of the files isn't available here. Upload it again.",
    )
}

/// Lets go of files, or of all of them. What nothing holds any more is deleted a
/// day later. Whoever calls it has checked that the caller may.
pub(crate) async fn release(
    db: &mut PgConnection,
    holder: Holder<'_>,
    only: Option<&[Id]>,
    now: i64,
) -> Result<()> {
    let only: Option<Vec<&str>> = only.map(|ids| ids.iter().map(Id::as_str).collect());
    // The same order as in `attach`.
    sqlx::query(
        "SELECT 1 FROM attachments WHERE id IN (SELECT attachment_id FROM attachment_uses
            WHERE feature = $1 AND holder = $2 AND ($3::text[] IS NULL OR attachment_id = ANY($3)))
         ORDER BY id FOR UPDATE",
    )
    .bind(holder.feature)
    .bind(holder.id)
    .bind(&only)
    .execute(&mut *db)
    .await?;
    let gone: Vec<String> = sqlx::query_scalar(
        "DELETE FROM attachment_uses WHERE feature = $1 AND holder = $2
            AND ($3::text[] IS NULL OR attachment_id = ANY($3)) RETURNING attachment_id",
    )
    .bind(holder.feature)
    .bind(holder.id)
    .bind(&only)
    .fetch_all(&mut *db)
    .await?;
    let unheld: Vec<String> = sqlx::query_scalar(
        "UPDATE attachments a SET idle_since = $2 WHERE id = ANY($1)
            AND NOT EXISTS (SELECT FROM attachment_uses u WHERE u.attachment_id = a.id)
         RETURNING id",
    )
    .bind(&gone)
    .bind(now)
    .fetch_all(&mut *db)
    .await?;
    released(db, &unheld).await
}

/// Tells every server, once this commits, that nobody reads these any more who could before.
/// What was made of them, such as drawn pages, goes then.
pub(super) async fn released(db: &mut PgConnection, ids: &[String]) -> Result<()> {
    // As many as fit into one message with IDs of the longest kind.
    for ids in ids.chunks(100) {
        let ids = ids.iter().cloned().map(stored_id).collect::<Result<_>>()?;
        hub::notify(db, &Wake::Released(ids)).await?;
    }
    Ok(())
}

/// The files that something holds, in order.
#[allow(dead_code)] // For features that keep no list of their own.
pub(crate) async fn held(db: &mut PgConnection, holder: Holder<'_>) -> Result<Vec<Id>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT attachment_id FROM attachment_uses WHERE feature = $1 AND holder = $2
         ORDER BY position",
    )
    .bind(holder.feature)
    .bind(holder.id)
    .fetch_all(db)
    .await?;
    ids.into_iter().map(stored_id).collect()
}

/// Copies files that the caller can read, for use in another place: a forwarded
/// message, or a card made from one. The copies are the caller's own uploads, and
/// share the stored bytes. Attach them next.
#[allow(dead_code)] // As above.
pub(crate) async fn copy(ctx: &mut Ctx, ids: &[Id]) -> Result<Vec<Id>> {
    let (user, now) = (ctx.user()?, ctx.now);
    let rows = find(ctx.db(), ids).await?;
    if rows.len() != ids.len() || rows.iter().any(|row| !row.ready) {
        return Err(unavailable());
    }
    let mut copies = Vec::with_capacity(rows.len());
    for row in rows {
        // Locked against the sweep, which could be deleting it.
        let row = lock(ctx.db(), &row.id).await?;
        may_read(ctx.db(), &row, &user, now).await?;
        let id = new_id(now);
        sqlx::query(
            "INSERT INTO attachments (id, uploader, place, state, size, thumbnail_size, name, mime,
                detected, dimensions, blurhash, created_at, idle_since)
             SELECT $2, $3, 'own', state, size, thumbnail_size, name, mime, detected, dimensions,
                blurhash, $4, $4 FROM attachments WHERE id = $1",
        )
        .bind(row.id.as_str())
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        sqlx::query(
            "INSERT INTO attachment_parts (attachment_id, variant, idx, key)
             SELECT $2, variant, idx, key FROM attachment_parts WHERE attachment_id = $1",
        )
        .bind(row.id.as_str())
        .bind(id.as_str())
        .execute(ctx.db())
        .await?;
        copies.push(id);
    }
    Ok(copies)
}

/// Whether `reader` may read this file.
pub(super) async fn may_read(
    db: &mut PgConnection,
    row: &Row,
    reader: &Id,
    now: i64,
) -> Result<()> {
    if !row.ready {
        return Err(Error::not_found());
    }
    // Before it is sent, and as soon as its last message is deleted, a file of a channel
    // is only its uploader's.
    if !row.held && matches!(row.place, Place::Channel(_)) && row.uploader != *reader {
        return Err(Error::not_found());
    }
    places::check(db, reader, &row.uploader, &row.place, Want::Read, now).await
}

/// One stored part.
#[derive(Clone, Debug)]
pub(super) struct Part {
    pub key: String,
    pub record: String,
    pub size: i64,
    pub bytes: i64,
}

pub(super) async fn parts(db: &mut PgConnection, id: &Id, variant: Variant) -> Result<Vec<Part>> {
    let rows = sqlx::query_as::<_, (String, String, i64, i64)>(
        "SELECT o.key, o.record, o.size, o.bytes FROM attachment_parts p
         JOIN attachment_objects o ON o.key = p.key AND o.state = 'stored'
         WHERE p.attachment_id = $1 AND p.variant = $2 ORDER BY p.idx",
    )
    .bind(id.as_str())
    .bind(variant.as_str())
    .fetch_all(db)
    .await?;
    let part = |(key, record, size, bytes)| Part {
        key,
        record,
        size,
        bytes,
    };
    Ok(rows.into_iter().map(part).collect())
}

/// The scopes of 1.x.
pub(super) const NAME: Column = scope::FILE_NAME;
pub(super) const MIME: Column = scope::FILE_MIME;
pub(super) const DIMENSIONS: Column = scope::FILE_DIMENSIONS;
pub(super) const BLURHASH: Column = scope::FILE_BLURHASH;
