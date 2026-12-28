//! Taking a file in: a row, then its parts in any order, then the word that it is
//! complete. Each part is sealed before it leaves for the bucket.
use super::{
    content,
    places::{self, Want},
    reseal, room,
    storage::{Fault, Storage},
    store::{self, BLURHASH, DIMENSIONS, MIME, NAME, Row, lock, seal},
};
use crate::{
    Address, Answer, Caller, Ctx, Error, Handle, Result, State, View, administration, limit,
    new_id,
    seats::{Broken, drain, fill},
};
use aulora_api::{
    Code, Id,
    attachments::{
        Discard, Finish, GetLimits, GetProgress, Limits, MAX_THUMBNAIL, PART, Progress, Start,
        Started, Variant, parts,
    },
};
use aulora_crypto::Context;
use axum::{
    body::{Body, BodyDataStream, HttpBody as _},
    extract::{Path, State as Shared},
    http::StatusCode,
};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

fn mebibytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1024 * 1024))
}

/// The largest file that this server takes: what an owner saved, or else the
/// deployment's setting.
pub(crate) async fn max_bytes(state: &State, db: &mut PgConnection) -> Result<u64> {
    let limits = administration::limits(state, db).await?;
    Ok(limits.max_upload_bytes.unsigned_abs())
}

/// So many uploads somebody can begin at once, and in how many milliseconds as many come back.
/// Whole folders come this way. What protects a server is the space for files and the size of
/// each.
const USUAL: (u32, u32) = (300, 30_000);
/// The same in 1.x, and still for parts that are sent again: nobody needs hundreds of those.
const BEFORE: (u32, u32) = (30, 60_000);

/// From the two variables of 1.x: how many uploads at once, and how many come back in a minute.
/// Whoever has set one of them meant it together with what 1.x had for the other, so that one
/// still counts. `usual` is for whoever has set neither.
fn rate(limit: Option<u32>, window: Option<u32>, usual: (u32, u32)) -> (u32, f64) {
    let (limit, window) = (limit.filter(|n| *n > 0), window.filter(|n| *n > 0));
    let (burst, window) = match (limit, window) {
        (None, None) => usual,
        _ => (limit.unwrap_or(BEFORE.0), window.unwrap_or(BEFORE.1)),
    };
    (burst, f64::from(burst) * 60_000.0 / f64::from(window))
}

async fn throttle(
    state: &State,
    db: &mut PgConnection,
    key: &str,
    usual: (u32, u32),
    times: u32,
    now: i64,
) -> Result<()> {
    let set = |name: &str| state.env().get(name)?.parse::<u32>().ok();
    let (limit, window) = (set("UPLOAD_RATE_LIMIT"), set("UPLOAD_RATE_WINDOW_MS"));
    let (burst, per_minute) = rate(limit, window, usual);
    let per_minute = (per_minute * f64::from(times)).ceil() as u32;
    let burst = burst.saturating_mul(times);
    limit::take(db, now, key, burst, per_minute.max(1)).await
}

/// Text that goes with a file. It is shown to people, so nothing invisible.
fn label(value: &str, what: &str, max: usize) -> Result<String> {
    let value = value.trim();
    let shown = !value.chars().any(char::is_control);
    if value.is_empty() || value.chars().count() > max || !shown {
        return Err(Error::invalid(format!("{what} isn't valid.")));
    }
    Ok(value.into())
}

fn small(value: Option<&String>, what: &str) -> Result<Option<String>> {
    value.map(|value| label(value, what, 256)).transpose()
}

impl Handle for Start {
    async fn run(self, ctx: &mut Ctx) -> Result<Started> {
        let (user, now, state) = (ctx.user()?, ctx.now, ctx.state.clone());
        places::check(ctx.db(), &user, &user, &self.place, Want::Commit, now).await?;
        throttle(&state, ctx.db(), &format!("upload:{user}"), USUAL, 1, now).await?;
        let name = label(&self.name, "The file's name", 255)?;
        let dimensions = small(self.dimensions.as_ref(), "The picture's size")?;
        let blurhash = small(self.blurhash.as_ref(), "The preview")?;
        let max = max_bytes(&state, ctx.db()).await?;
        if self.size > max {
            return Err(Error::invalid(format!(
                "The file is too large. This server takes up to {}.",
                mebibytes(max)
            )));
        }
        let small = 1..=MAX_THUMBNAIL;
        if self
            .thumbnail_size
            .is_some_and(|size| !small.contains(&size))
        {
            return Err(Error::invalid("The preview picture is too large."));
        }
        // Without storage it is better to say so now than after the first part.
        Storage::of(&state)?.writable()?;
        let whole = self
            .size
            .saturating_add(self.thumbnail_size.unwrap_or_default());
        let whole = i64::try_from(whole).unwrap_or(i64::MAX);
        if let Some(why) = room::refusal(ctx.db(), whole, now).await? {
            return Err(Error::conflict(why));
        }
        let id = ctx.new_id();
        let (kind, key) = places::columns(&self.place, &user);
        let sealed = |scope, text: Option<&String>| -> Result<Option<String>> {
            text.map(|text| seal(&state, scope, text)).transpose()
        };
        sqlx::query(
            "INSERT INTO attachments (id, uploader, place, place_id, state, size, thumbnail_size,
                name, mime, dimensions, blurhash, created_at, idle_since)
             VALUES ($1, $2, $3, $4, 'open', $5, $6, $7, $8, $9, $10, $11, $11)",
        )
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(kind)
        .bind(key)
        .bind(self.size as i64)
        .bind(self.thumbnail_size.map(|size| size as i64))
        .bind(sealed(NAME, Some(&name))?)
        .bind(sealed(MIME, Some(&content::declared(&self.mime)))?)
        .bind(sealed(DIMENSIONS, dimensions.as_ref())?)
        .bind(sealed(BLURHASH, blurhash.as_ref())?)
        .bind(now)
        .execute(ctx.db())
        .await?;
        Ok(Started {
            id,
            part_size: PART,
            parts: parts(self.size),
        })
    }
}

/// How many bytes this part has to have. `None` if there is no such part.
fn expected(row: &Row, variant: Variant, index: u32) -> Option<u64> {
    match variant {
        Variant::Thumbnail => row.thumbnail_size.filter(|_| index == 0),
        Variant::Original => {
            let start = u64::from(index) * PART;
            (index < parts(row.size)).then(|| (row.size - start).min(PART))
        }
    }
}

/// The caller's own upload while it is open.
fn open_upload(row: &Row, user: &Id) -> Result<()> {
    if row.uploader != *user {
        return Err(Error::not_found());
    }
    if row.ready {
        return Err(Error::conflict("That upload is already finished."));
    }
    Ok(())
}

/// `PUT` of one part. Sending it again replaces it, so a client that lost the answer
/// simply repeats it. The bytes from before stay in the bucket for some days, so that has the
/// limits of a new upload.
pub(super) async fn receive(
    Shared(state): Shared<State>,
    caller: Caller,
    address: Address,
    Path(which): Path<(String, String, u32)>,
    body: Body,
) -> Result<StatusCode> {
    let told = body.size_hint().exact();
    let mut from = body.into_data_stream();
    let done = take_in(&state, &caller, &address, which, (told, &mut from)).await;
    // An answer can get lost if the connection ends with something unread. Whoever is refused
    // for good has to hear that, or they send the part again and again. And whoever hears nothing
    // takes that for "later", which is right if the server is only busy.
    if done.as_ref().is_err_and(|e| e.code() != Code::Unavailable) {
        drain(&mut from, PART as usize).await;
    }
    done
}

/// `told` is how many bytes there will be, if the client says so.
async fn take_in(
    state: &State,
    caller: &Caller,
    address: &Address,
    (id, variant, index): (String, String, u32),
    (told, from): (Option<u64>, &mut BodyDataStream),
) -> Result<StatusCode> {
    let id = Id::new(id).ok_or_else(Error::not_found)?;
    let variant = Variant::parse(&variant).ok_or_else(Error::not_found)?;
    let mut db = state.pool().acquire().await?;
    let row = store::find(&mut db, std::slice::from_ref(&id)).await?.pop();
    drop(db);
    let row = row.ok_or_else(Error::not_found)?;
    open_upload(&row, &caller.user)?;
    let size = expected(&row, variant, index).ok_or_else(Error::not_found)?;
    let other = |arrived: u64| {
        let words = format!("This part has to have {size} bytes, and {arrived} arrived.");
        Error::invalid(words)
    };
    if let Some(told) = told.filter(|told| *told != size) {
        return Err(other(told));
    }
    // Before anything of it is in memory, and until it is stored.
    let _seat = state.attachments().uploads.take(&caller.places()).await?;
    let body = match fill(from, size as usize).await {
        Ok(body) if body.len() as u64 == size => body,
        Ok(body) => return Err(other(body.len() as u64)),
        Err(Broken::TooLarge) => return Err(other(size + 1)),
        Err(Broken::Gone | Broken::Busy) => {
            let why = "This part broke off. Send it again.";
            return Err(Error::new(Code::Unavailable, why));
        }
    };
    // That can have taken a while.
    let now = state.now();
    let mut db = state.pool().acquire().await?;
    if index == 0 && variant == Variant::Original {
        for (network, times) in address.networks() {
            let key = format!("upload.address:{network}");
            throttle(state, &mut db, &key, USUAL, 5 * times, now).await?;
        }
    }
    let user = &caller.user;
    places::check(&mut db, user, user, &row.place, Want::Add, now).await?;
    let record = format!("{id}:{}:{index}", variant.as_str());
    if !is_first(&mut db, &record, now).await? {
        throttle(
            state,
            &mut db,
            &format!("upload.again:{user}"),
            BEFORE,
            1,
            now,
        )
        .await?;
        // Its own bytes are promised since the start. Only what is deleted grows.
        if let Some(why) = room::refusal(&mut db, 0, now).await? {
            return Err(Error::conflict(why));
        }
    }
    // The row comes first, so that no object is ever stored that nobody knows of.
    let key = format!("a/{}{:020x}", new_id(now), rand::random::<u64>());
    sqlx::query(
        "INSERT INTO attachment_objects (key, record, size, state, changed_at)
         VALUES ($1, $2, $3, 'staged', $4)",
    )
    .bind(&key)
    .bind(&record)
    .bind(size as i64)
    .bind(now)
    .execute(&mut *db)
    .await?;
    drop(db);
    let detected = match (variant, index) {
        (Variant::Original, 0) => content::detect(&body),
        _ => None,
    };
    if variant == Variant::Thumbnail && !content::detect(&body).is_some_and(content::picture) {
        return Err(Error::invalid("The preview isn't a picture."));
    }
    let sealing = (state.clone(), record);
    let sealed = tokio::task::spawn_blocking(move || {
        let (state, record) = sealing;
        state.keys().seal_bytes(&Context::file(record), &body)
    });
    let sealed = sealed
        .await
        .map_err(anyhow::Error::from)?
        .map_err(anyhow::Error::from)?;
    let (sha256, bytes) = (Sha256::digest(&sealed).to_vec(), sealed.len() as i64);
    let version = reseal::version(&sealed);
    Storage::of(state)?.put(&key, sealed).await?;
    let stored = Stored {
        id,
        variant,
        index,
        key,
        sha256,
        bytes,
        version,
        detected,
    };
    record_part(state, caller, stored).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether nobody has sent this part yet, also not in a request that still runs. It is one
/// statement, so of several that come together only one is the first.
async fn is_first(db: &mut PgConnection, record: &str, now: i64) -> Result<bool> {
    let key = format!("upload.part:{record}");
    match limit::take_hourly(db, now, &key, 1, 1).await {
        Ok(()) => {}
        Err(e) if e.code() == Code::RateLimited => return Ok(false),
        Err(e) => return Err(e),
    }
    // It forgets after an hour, and an upload can take longer.
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM attachment_parts p JOIN attachment_objects o USING (key)
            WHERE p.attachment_id = split_part($1, ':', 1) AND o.record = $1)",
    )
    .bind(record)
    .fetch_one(db)
    .await?;
    Ok(!known)
}

struct Stored {
    id: Id,
    variant: Variant,
    index: u32,
    key: String,
    sha256: Vec<u8>,
    bytes: i64,
    /// Of the server's key.
    version: Option<String>,
    detected: Option<&'static str>,
}

/// Puts a stored object in its place, and dooms the one that it replaces.
async fn record_part(state: &State, caller: &Caller, new: Stored) -> Result<()> {
    let mut ctx = Ctx::begin(state, Some(caller.clone())).await?;
    let now = ctx.now;
    // Whoever lost their session or their rights meanwhile adds nothing.
    caller.again(ctx.db(), now, true).await?;
    let row = lock(ctx.db(), &new.id).await?;
    open_upload(&row, &caller.user)?;
    let user = &caller.user;
    places::check(ctx.db(), user, user, &row.place, Want::Add, now).await?;
    // It may have waited so long that the sweep gave it up.
    let kept = sqlx::query(
        "UPDATE attachment_objects SET state = 'stored', sha256 = $2, bytes = $3, changed_at = $4,
            key_version = $5 WHERE key = $1 AND state = 'staged'",
    )
    .bind(&new.key)
    .bind(&new.sha256)
    .bind(new.bytes)
    .bind(now)
    .bind(&new.version)
    .execute(ctx.db())
    .await?;
    if kept.rows_affected() == 0 {
        return Err(Error::new(
            Code::Unavailable,
            "That took too long. Try again.",
        ));
    }
    let index = i32::try_from(new.index).map_err(|_| Error::not_found())?;
    let old: Option<String> = sqlx::query_scalar(
        "SELECT key FROM attachment_parts WHERE attachment_id = $1 AND variant = $2 AND idx = $3",
    )
    .bind(new.id.as_str())
    .bind(new.variant.as_str())
    .bind(index)
    .fetch_optional(ctx.db())
    .await?;
    sqlx::query(
        "INSERT INTO attachment_parts (attachment_id, variant, idx, key) VALUES ($1, $2, $3, $4)
         ON CONFLICT (attachment_id, variant, idx) DO UPDATE SET key = excluded.key",
    )
    .bind(new.id.as_str())
    .bind(new.variant.as_str())
    .bind(index)
    .bind(&new.key)
    .execute(ctx.db())
    .await?;
    if let Some(old) = old {
        doom(ctx.db(), &[old], now).await?;
    }
    if new.index == 0 && new.variant == Variant::Original {
        let detected = new.detected.map(|mime| seal(state, MIME, mime));
        sqlx::query("UPDATE attachments SET detected = $2 WHERE id = $1")
            .bind(new.id.as_str())
            .bind(detected.transpose()?)
            .execute(ctx.db())
            .await?;
    }
    // It is being worked on, so it isn't abandoned.
    sqlx::query("UPDATE attachments SET idle_since = $2 WHERE id = $1")
        .bind(new.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    ctx.commit().await
}

/// Marks objects that no part names any more. The sweep deletes them once no backup
/// needs them.
pub(super) async fn doom(db: &mut PgConnection, keys: &[String], now: i64) -> Result<()> {
    sqlx::query(
        "UPDATE attachment_objects o SET state = 'doomed', changed_at = $2 WHERE key = ANY($1)
            AND state <> 'doomed'
            AND NOT EXISTS (SELECT FROM attachment_parts p WHERE p.key = o.key)",
    )
    .bind(keys)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

async fn arrived(db: &mut PgConnection, id: &Id, variant: Variant) -> Result<Vec<u32>> {
    let found: Vec<i32> = sqlx::query_scalar(
        "SELECT idx FROM attachment_parts WHERE attachment_id = $1 AND variant = $2 ORDER BY idx",
    )
    .bind(id.as_str())
    .bind(variant.as_str())
    .fetch_all(db)
    .await?;
    Ok(found
        .into_iter()
        .filter_map(|index| u32::try_from(index).ok())
        .collect())
}

impl Answer for GetProgress {
    async fn run(self, view: &mut View) -> Result<Progress> {
        let user = view.caller.user.clone();
        let row = store::find(view.db(), std::slice::from_ref(&self.id)).await?;
        let row = row.into_iter().find(|row| row.uploader == user);
        let row = row.ok_or_else(Error::not_found)?;
        Ok(Progress {
            finished: row.ready,
            original: arrived(view.db(), &self.id, Variant::Original).await?,
            thumbnail: arrived(view.db(), &self.id, Variant::Thumbnail).await?,
        })
    }
}

impl Handle for Finish {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (user, now, state) = (ctx.user()?, ctx.now, ctx.state.clone());
        // The place first, which takes the policy lock, and then the row.
        let row = store::find(ctx.db(), std::slice::from_ref(&self.id)).await?;
        let row = row.into_iter().next().ok_or_else(Error::not_found)?;
        if row.uploader != user {
            return Err(Error::not_found());
        }
        places::check(ctx.db(), &user, &user, &row.place, Want::Commit, now).await?;
        let row = lock(ctx.db(), &self.id).await?;
        // Two devices, or a second operation, may finish the same upload.
        if row.ready {
            return Ok(self.id);
        }
        let original = arrived(ctx.db(), &self.id, Variant::Original).await?;
        let thumbnail = arrived(ctx.db(), &self.id, Variant::Thumbnail).await?;
        let complete = original.len() as u64 == u64::from(parts(row.size))
            && thumbnail.len() == usize::from(row.thumbnail_size.is_some());
        if !complete {
            return Err(Error::conflict("Some parts of the file haven't arrived."));
        }
        let detected = store::open(&state, MIME, row.detected.as_deref());
        let declared = store::open(&state, MIME, row.mime.as_deref()).unwrap_or_default();
        let mime = content::settle(&declared, detected.as_deref());
        sqlx::query(
            "UPDATE attachments SET state = 'ready', mime = $2, idle_since = $3 WHERE id = $1",
        )
        .bind(self.id.as_str())
        .bind(seal(&state, MIME, &mime)?)
        .bind(now)
        .execute(ctx.db())
        .await?;
        places::finished(ctx, &row.place, &self.id).await?;
        Ok(self.id)
    }
}

impl Handle for Discard {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let row = lock(ctx.db(), &self.id).await?;
        if row.uploader != user {
            return Err(Error::not_found());
        }
        let used: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM attachment_uses WHERE attachment_id = $1)",
        )
        .bind(self.id.as_str())
        .fetch_one(ctx.db())
        .await?;
        // The board and profiles keep lists of their own.
        if used || places::shown(ctx.db(), &row.place, &self.id).await? {
            return Err(Error::conflict("Something still uses that file."));
        }
        places::deleted(ctx.db(), &row.place, &self.id).await?;
        remove(ctx.db(), &[self.id.to_string()], now).await
    }
}

/// Deletes attachments that the caller has locked, and dooms what only they had.
pub(super) async fn remove(db: &mut PgConnection, ids: &[String], now: i64) -> Result<()> {
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT key FROM attachment_parts WHERE attachment_id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut *db)
    .await?;
    sqlx::query("DELETE FROM attachments WHERE id = ANY($1)")
        .bind(ids)
        .execute(&mut *db)
        .await?;
    store::released(db, ids).await?;
    doom(db, &keys, now).await
}

impl Answer for GetLimits {
    async fn run(self, view: &mut View) -> Result<Limits> {
        let state = view.state.clone();
        Ok(Limits {
            max_bytes: max_bytes(&state, view.db()).await?,
            part_size: PART,
            max_thumbnail: MAX_THUMBNAIL,
        })
    }
}

/// Reads one stored part and opens it. The seal covers all of it, so nothing is
/// given out before all of it has been checked.
pub(super) async fn load(state: &State, part: &store::Part) -> Result<Vec<u8>> {
    let (_, opened) = load_with_version(state, part).await?;
    Ok(opened)
}

/// The same with the version of the key that sealed it.
pub(super) async fn load_with_version(
    state: &State,
    part: &store::Part,
) -> Result<(Option<String>, Vec<u8>)> {
    let lost = |why: &str| Error::Internal(anyhow::anyhow!("a stored file part is {why}"));
    let max = usize::try_from(part.bytes).map_err(|_| lost("too large"))?;
    let storage = Storage::of(state)?;
    let sealed = match storage.get(&part.key, max).await {
        // One more time: a connection that was kept open may just have ended.
        Err(Fault::Failed) => storage.get(&part.key, max).await?,
        // Asking again wouldn't help.
        Err(Fault::TooLarge) => return Err(lost("of another length")),
        found => found?,
    };
    let sealed = sealed.ok_or_else(|| lost("missing"))?;
    let version = reseal::version(&sealed);
    let (state, record) = (state.clone(), part.record.clone());
    let opened = tokio::task::spawn_blocking(move || {
        state.keys().open_bytes(&Context::file(record), &sealed)
    });
    let opened = opened.await.map_err(anyhow::Error::from)?;
    let opened = opened.map_err(|e| anyhow::anyhow!("a stored file part can't be opened: {e}"))?;
    if opened.len() as i64 != part.size {
        return Err(lost("of another length"));
    }
    Ok((version, opened))
}

#[cfg(test)]
mod tests {
    use super::{BEFORE, USUAL, rate};

    #[test]
    fn an_owner_who_set_one_of_the_variables_keeps_what_they_had() {
        for (limit, window, wanted) in [
            (None, None, (300, 600.0)),
            // The other one is that of 1.x.
            (Some(100), None, (100, 100.0)),
            (None, Some(10_000), (30, 180.0)),
            (Some(30), Some(60_000), (30, 30.0)),
            (Some(300), Some(30_000), (300, 600.0)),
            // Nothing at all, or no limit, is no choice.
            (Some(0), Some(0), (300, 600.0)),
            (Some(0), Some(10_000), (30, 180.0)),
        ] {
            assert_eq!(rate(limit, window, USUAL), wanted, "{limit:?} {window:?}");
        }
        // Parts that are sent again follow the owner too, and otherwise 1.x.
        assert_eq!(rate(None, None, BEFORE), (30, 30.0));
        assert_eq!(rate(Some(100), None, BEFORE), (100, 100.0));
    }
}
