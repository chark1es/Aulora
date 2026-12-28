//! Files of 1.x: what messages and cards carry, profile pictures and the logo. First
//! the rows, then the bytes, one stored file at a time.
use super::{
    content, drawing,
    import_bytes::{self, Found, Wanted},
    places,
    storage::Storage,
    store::{self, BLURHASH, DIMENSIONS, MIME, NAME},
};
use crate::{
    Error, Module, Result,
    import::{Import, Ms, Old, Reference, Target, USER},
};
use aulora_api::{
    Id,
    attachments::{Place, Variant},
};
use aulora_crypto::Context;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

const FEATURE: &str = "files";
const STORAGE: &str = "_storage";

pub(super) fn importers(module: Module) -> Module {
    module
        .import::<Files>()
        .import::<Messages>()
        .import::<Avatars>()
        .import::<Logo>()
        .import::<Objects>()
}

/// Notes that an attachment waits for a stored file.
async fn wait(
    to: &mut Target,
    storage: &str,
    attachment: &str,
    variant: Variant,
    record: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO attachment_imports (storage_id, attachment_id, variant, record)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(storage)
    .bind(attachment)
    .bind(variant.as_str())
    .bind(record)
    .execute(to.db())
    .await?;
    Ok(())
}

/// What waits for each of these attachments: the stored file, the variant and the seal.
type Mapped = HashMap<String, Vec<(String, String, Option<String>)>>;

async fn mapped(to: &mut Target, attachments: &[String]) -> Result<Mapped> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT attachment_id, storage_id, variant, record FROM attachment_imports
         WHERE attachment_id = ANY($1)",
    )
    .bind(attachments)
    .fetch_all(to.db())
    .await?;
    let mut mapped = Mapped::new();
    for (attachment, storage, variant, record) in rows {
        let own = mapped.entry(attachment).or_default();
        own.push((storage, variant, record));
    }
    Ok(mapped)
}

/// The bytes are compared for each row of the mapping, so a row that is gone has to be
/// noticed here. `expected` comes from the export.
fn same_bytes(
    to: &mut Target,
    mapped: &Mapped,
    id: &str,
    attachment: &str,
    expected: &[(&str, Variant, Option<String>)],
) {
    let own = mapped.get(attachment).map(Vec::as_slice);
    let own = own.unwrap_or_default();
    let is_there = |(storage, variant, record): &(&str, Variant, Option<String>)| {
        own.iter()
            .any(|(has, kind, seal)| has == storage && kind == variant.as_str() && seal == record)
    };
    if own.len() != expected.len() || !expected.iter().all(is_there) {
        to.differs(id, "nobody knows any more which stored file it is");
    }
}

fn ids<T>(rows: &[Old<T>]) -> Vec<Id> {
    rows.iter().filter_map(|old| Id::new(&*old.id)).collect()
}

async fn found(to: &mut Target, ids: &[Id]) -> Result<HashMap<String, store::Row>> {
    let rows = store::find(to.db(), ids).await?;
    Ok(rows.into_iter().map(|r| (r.id.to_string(), r)).collect())
}

struct Files;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileRow {
    storage_id: String,
    /// What the seal is bound to: the upload, which is gone.
    sealed_storage_id: String,
    uploader_id: String,
    /// Whole, as every number of 1.x that counts something.
    size_bytes: Ms,
    name_ciphertext: Option<String>,
    mime_ciphertext: Option<String>,
    dimensions_ciphertext: Option<String>,
    blurhash_ciphertext: Option<String>,
    thumbnail_storage_id: Option<String>,
    channel_id: Option<String>,
    kanban_board_id: Option<String>,
}

impl FileRow {
    fn place(&self) -> Result<Place> {
        Ok(match (&self.kanban_board_id, &self.channel_id) {
            (Some(board), _) => Place::Board(crate::stored_id(board.clone())?),
            (None, Some(channel)) => Place::Channel(crate::stored_id(channel.clone())?),
            (None, None) => Place::Own,
        })
    }
}

fn sealed(
    to: &mut Target,
    id: &str,
    what: &str,
    scope: store::Column,
    value: Option<String>,
) -> Result<Option<String>> {
    let context = Context::new(scope);
    value.map(|v| to.sealed(id, what, &context, v)).transpose()
}

impl Import for Files {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "files";
    const REFERENCES: &'static [Reference] = &[
        Reference::person("uploaderId"),
        Reference::may("channelId", "access", "channels"),
        Reference::may("kanbanBoardId", "board", "kanbanBoards"),
    ];
    type Row = FileRow;

    async fn store(to: &mut Target, rows: Vec<Old<FileRow>>) -> Result<()> {
        let now = to.now();
        for old in rows {
            let (id, row) = (old.id, old.row);
            let place = row.place()?;
            let uploader = crate::stored_id(row.uploader_id)?;
            let (kind, key) = places::columns(&place, &uploader);
            let name = sealed(to, &id, "its name", NAME, row.name_ciphertext)?;
            let mime = sealed(to, &id, "its type", MIME, row.mime_ciphertext)?;
            let size = sealed(to, &id, "its size", DIMENSIONS, row.dimensions_ciphertext)?;
            let blur = sealed(to, &id, "its preview", BLURHASH, row.blurhash_ciphertext)?;
            // Nothing uses it so far. Whatever does says so later.
            sqlx::query(
                "INSERT INTO attachments (id, uploader, place, place_id, state, size, name, mime,
                    dimensions, blurhash, created_at, idle_since)
                 VALUES ($1, $2, $3, $4, 'ready', $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(&id)
            .bind(uploader.as_str())
            .bind(kind)
            .bind(key)
            .bind(row.size_bytes.0.max(0))
            .bind(name)
            .bind(mime)
            .bind(size)
            .bind(blur)
            .bind(old.created_at)
            .bind(now)
            .execute(to.db())
            .await?;
            let upload = row.sealed_storage_id;
            wait(to, &row.storage_id, &id, Variant::Original, Some(&upload)).await?;
            if let Some(preview) = row.thumbnail_storage_id {
                let record = format!("{upload}:thumb");
                wait(to, &preview, &id, Variant::Thumbnail, Some(&record)).await?;
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<FileRow>>) -> Result<()> {
        let mut stored = found(to, &ids(&rows)).await?;
        let files: Vec<String> = rows.iter().map(|old| old.id.clone()).collect();
        let mapped = mapped(to, &files).await?;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let Some(new) = stored.remove(&id) else {
                to.differs(&id, "the file is missing");
                continue;
            };
            let same = |scope: store::Column, old: &Option<String>, new: &Option<String>| {
                to.same_sealed(&Context::new(scope), old.as_deref(), new.as_deref())
            };
            let texts = same(NAME, &row.name_ciphertext, &new.name)
                && same(DIMENSIONS, &row.dimensions_ciphertext, &new.dimensions)
                && same(BLURHASH, &row.blurhash_ciphertext, &new.blurhash)
                && (same(MIME, &row.mime_ciphertext, &new.mime) || settled(to, &row, &new));
            let place = new.place == row.place()?;
            if !texts || !place || new.uploader.as_str() != row.uploader_id {
                to.differs(&id, "the file isn't the same");
            }
            if !new.ready || new.created_at != created_at {
                to.differs(&id, "the file has another state or time");
            }
            let upload = &row.sealed_storage_id;
            let mut expected = vec![(
                row.storage_id.as_str(),
                Variant::Original,
                Some(upload.clone()),
            )];
            if let Some(preview) = &row.thumbnail_storage_id {
                let record = format!("{upload}:thumb");
                expected.push((preview, Variant::Thumbnail, Some(record)));
            }
            same_bytes(to, &mapped, &id, &id, &expected);
        }
        Ok(())
    }
}

/// Whether the type is the one that the bytes gave it.
fn settled(to: &Target, old: &FileRow, new: &store::Row) -> bool {
    let (keys, context) = (to.keys(), Context::new(MIME));
    let open = |value: &Option<String>| {
        let value = value.as_deref()?;
        // What 1.x never sealed is there as it was.
        let opened = keys.open_string(&context, value).ok();
        opened.or_else(|| (!aulora_crypto::is_sealed(value)).then(|| value.to_owned()))
    };
    let declared = open(&old.mime_ciphertext).unwrap_or_default();
    let detected = open(&new.detected);
    open(&new.mime) == Some(content::settle(&declared, detected.as_deref()))
}

/// Which messages carry which files. Chat takes the messages themselves.
struct Messages;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageRow {
    #[serde(default)]
    attachment_ids: Vec<String>,
    deleted_at: Option<Ms>,
}

impl MessageRow {
    /// Each once, in their order. A deleted message has none.
    fn files(self) -> Vec<String> {
        if self.deleted_at.is_some() {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let mut files = self.attachment_ids;
        files.retain(|file| seen.insert(file.clone()));
        files
    }
}

impl Import for Messages {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "messages";
    const AFTER: &'static [(&'static str, &'static str)] = &[("chat", "messages")];
    const REFERENCES: &'static [Reference] = &[Reference::may("attachmentIds", FEATURE, "files")];
    type Row = MessageRow;

    async fn store(to: &mut Target, rows: Vec<Old<MessageRow>>) -> Result<()> {
        let messages: Vec<&str> = rows.iter().map(|old| old.id.as_str()).collect();
        let kept = to.stored("chat", "messages", &messages).await?;
        for old in rows {
            let files = old.row.files();
            if files.is_empty() || !kept.contains(&old.id) {
                to.pass(&old.id);
                continue;
            }
            sqlx::query(
                "INSERT INTO attachment_uses (feature, holder, attachment_id, position)
                 SELECT 'chat', $1, file, nth - 1 FROM unnest($2::text[])
                    WITH ORDINALITY AS files(file, nth)",
            )
            .bind(&old.id)
            .bind(&files)
            .execute(to.db())
            .await?;
            sqlx::query("UPDATE attachments SET idle_since = NULL WHERE id = ANY($1)")
                .bind(&files)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MessageRow>>) -> Result<()> {
        for old in rows {
            let held: Vec<String> = sqlx::query_scalar(
                "SELECT attachment_id FROM attachment_uses WHERE feature = 'chat' AND holder = $1
                 ORDER BY position",
            )
            .bind(&old.id)
            .fetch_all(to.db())
            .await?;
            if held != old.row.files() {
                to.differs(&old.id, "the message doesn't have the same files");
            }
        }
        Ok(())
    }
}

/// A picture that 1.x stored as it was, without a row of its own.
async fn picture(
    to: &mut Target,
    storage: &str,
    uploader: &str,
    place: &Place,
    created_at: i64,
) -> Result<bool> {
    let owner = crate::stored_id(uploader.to_owned())?;
    let (kind, key) = places::columns(place, &owner);
    let now = to.now();
    let made = sqlx::query(
        "INSERT INTO attachments (id, uploader, place, place_id, state, size, created_at,
            idle_since)
         VALUES ($1, $2, $3, $4, 'ready', 0, $5, $6) ON CONFLICT (id) DO NOTHING",
    )
    .bind(storage)
    .bind(uploader)
    .bind(kind)
    .bind(key)
    .bind(created_at)
    .bind(now)
    .execute(to.db())
    .await?;
    if made.rows_affected() == 0 {
        return Ok(false);
    }
    wait(to, storage, storage, Variant::Original, None).await?;
    Ok(true)
}

/// Profile pictures, and which profile shows them. People takes the rest of a profile.
struct Avatars;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemberRow {
    user_id: String,
    avatar_storage_id: Option<String>,
}

impl Import for Avatars {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "members";
    const AFTER: &'static [(&'static str, &'static str)] =
        &[("identity", USER), ("identity", "bots")];
    type Row = MemberRow;

    async fn store(to: &mut Target, rows: Vec<Old<MemberRow>>) -> Result<()> {
        let users: Vec<&str> = rows.iter().map(|old| old.row.user_id.as_str()).collect();
        let people = to.people(&users).await?;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let Some(avatar) = row.avatar_storage_id else {
                to.pass(&id);
                continue;
            };
            if !people.contains(&row.user_id) {
                to.leave(&id, "it has a picture of someone whose account is gone");
                continue;
            }
            if !picture(to, &avatar, &row.user_id, &Place::Profile, created_at).await? {
                to.reject(&id, "its picture is already somebody else's");
                continue;
            }
            // People may have made the row, or makes it later.
            sqlx::query(
                "INSERT INTO profiles (user_id, avatar) VALUES ($1, $2)
                 ON CONFLICT (user_id) DO UPDATE SET avatar = $2",
            )
            .bind(&row.user_id)
            .bind(&avatar)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MemberRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let avatar = row.avatar_storage_id.and_then(Id::new);
            let wanted: Vec<Id> = avatar.into_iter().collect();
            let kept = store::find(to.db(), &wanted).await?.pop();
            let shown: Option<String> = sqlx::query_scalar::<_, Option<String>>(
                "SELECT avatar FROM profiles WHERE user_id = $1",
            )
            .bind(&row.user_id)
            .fetch_optional(to.db())
            .await?
            .flatten();
            let same = kept.is_some_and(|new| {
                new.place == Place::Profile && new.uploader.as_str() == row.user_id
            });
            if !same || shown.as_deref() != wanted.first().map(Id::as_str) {
                to.differs(&id, "the profile picture isn't the same");
            }
            if let Some(avatar) = wanted.first().map(Id::to_string) {
                let mapped = mapped(to, std::slice::from_ref(&avatar)).await?;
                let expected = [(avatar.as_str(), Variant::Original, None)];
                same_bytes(to, &mapped, &id, &avatar, &expected);
            }
        }
        Ok(())
    }
}

struct Logo;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerRow {
    owner_id: String,
    logo_storage_id: Option<String>,
}

impl Import for Logo {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "server";
    const AFTER: &'static [(&'static str, &'static str)] = &[("access", "server")];
    const REFERENCES: &'static [Reference] = &[Reference::person("ownerId")];
    type Row = ServerRow;

    async fn store(to: &mut Target, rows: Vec<Old<ServerRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            // Access has chosen the row that counts.
            let workspace: Option<String> = sqlx::query_scalar("SELECT id FROM workspace")
                .fetch_one(to.db())
                .await?;
            let Some(logo) = row
                .logo_storage_id
                .filter(|_| workspace.as_ref() == Some(&id))
            else {
                to.pass(&id);
                continue;
            };
            if !picture(to, &logo, &row.owner_id, &Place::Workspace, created_at).await? {
                to.reject(&id, "its logo is already somebody's picture");
                continue;
            }
            sqlx::query("INSERT INTO attachment_uses VALUES ($1, $2, $3, 0)")
                .bind(super::LOGO.feature)
                .bind(super::LOGO.id)
                .bind(&logo)
                .execute(to.db())
                .await?;
            sqlx::query("UPDATE attachments SET idle_since = NULL WHERE id = $1")
                .bind(&logo)
                .execute(to.db())
                .await?;
            sqlx::query("UPDATE workspace SET logo = $1")
                .bind(&logo)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ServerRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let same: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM workspace w JOIN attachments a ON a.id = w.logo
                    JOIN attachment_uses u ON u.attachment_id = a.id
                    WHERE w.logo = $1 AND a.place = 'workspace' AND u.feature = $2
                        AND u.holder = $3)",
            )
            .bind(&row.logo_storage_id)
            .bind(super::LOGO.feature)
            .bind(super::LOGO.id)
            .fetch_one(to.db())
            .await?;
            if !same {
                to.differs(&id, "the logo isn't the same");
            }
            if let Some(logo) = row.logo_storage_id {
                let mapped = mapped(to, std::slice::from_ref(&logo)).await?;
                let expected = [(logo.as_str(), Variant::Original, None)];
                same_bytes(to, &mapped, &id, &logo, &expected);
            }
        }
        Ok(())
    }
}

/// The bytes. One stored file is one transaction, so a run that stops goes on with the
/// file that it was at.
struct Objects;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ObjectRow {
    /// Base64, as Convex writes it.
    sha256: String,
    content_type: Option<String>,
}

type Waiting = (String, String, Option<String>, String);

async fn waiting(to: &mut Target, storage: &str) -> Result<Vec<Waiting>> {
    let rows = sqlx::query_as(
        "SELECT attachment_id, variant, record, state FROM attachment_imports
         WHERE storage_id = $1 ORDER BY attachment_id, variant",
    )
    .bind(storage)
    .fetch_all(to.db())
    .await?;
    Ok(rows)
}

impl ObjectRow {
    fn wanted(&self, storage: &str, waiting: &Waiting) -> Result<Wanted> {
        let sha256 = STANDARD.decode(&self.sha256).ok();
        let sha256 = sha256.and_then(|digest| digest.try_into().ok());
        Ok(Wanted {
            storage: storage.to_owned(),
            // The check before the import refuses a list without it.
            sha256: sha256.ok_or_else(|| anyhow::anyhow!("a stored file has no digest"))?,
            attachment: crate::stored_id(waiting.0.clone())?,
            variant: Variant::parse(&waiting.1).ok_or_else(Error::not_found)?,
            record: waiting.2.clone(),
        })
    }
}

impl Import for Objects {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = STORAGE;
    const AFTER: &'static [(&'static str, &'static str)] = &[
        (FEATURE, "files"),
        (FEATURE, "members"),
        (FEATURE, "server"),
    ];
    const BATCH: usize = 1;
    type Row = ObjectRow;

    async fn store(to: &mut Target, rows: Vec<Old<ObjectRow>>) -> Result<()> {
        let storage = Storage::new(to.settings())?;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let waiting = waiting(to, &id).await?;
            if waiting.is_empty() {
                to.leave(&id, "nothing in the workspace uses this stored file");
            }
            for one in &waiting {
                let wanted = row.wanted(&id, one)?;
                let drawn = redraw(to, &storage, &wanted).await?;
                let name = if drawn.is_some() { "drawn" } else { "copied" };
                let found = match drawn {
                    Some(found) => found,
                    None => import_bytes::copy(to, &storage, &wanted).await?,
                };
                let state = match found {
                    Found::Whole { size, detected } => {
                        // What 1.x called an SVG says nothing about the drawing.
                        let kind = row.content_type.as_deref().filter(|_| name == "copied");
                        arrived(to, &wanted, kind, created_at, size, detected).await?;
                        name
                    }
                    Found::Damaged => {
                        let what = "its content can't be opened, as in 1.x";
                        to.noted(&id, format!("{what} (file {})", wanted.attachment));
                        "damaged"
                    }
                };
                sqlx::query(
                    "UPDATE attachment_imports SET state = $4
                     WHERE storage_id = $1 AND attachment_id = $2 AND variant = $3",
                )
                .bind(&id)
                .bind(wanted.attachment.as_str())
                .bind(wanted.variant.as_str())
                .bind(state)
                .execute(to.db())
                .await?;
            }
        }
        Ok(())
    }

    /// Whoever still waits names a file that the old server had lost.
    async fn finish(to: &mut Target) -> Result<()> {
        let lost: Vec<(String, String)> = sqlx::query_as(
            "UPDATE attachment_imports SET state = 'lost' WHERE state = 'waiting'
             RETURNING storage_id, attachment_id",
        )
        .fetch_all(to.db())
        .await?;
        for (storage, attachment) in lost {
            let what = "the old server had lost this stored file";
            to.noted(&storage, format!("{what} (file {attachment})"));
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ObjectRow>>) -> Result<()> {
        let storage = Storage::new(to.settings())?;
        for Old { id, row, .. } in rows {
            for one in waiting(to, &id).await? {
                let wanted = row.wanted(&id, &one)?;
                if let Some(what) = import_bytes::compare(to, &storage, &wanted, &one.3).await? {
                    to.differs(&id, format!("{what} (file {})", wanted.attachment));
                }
            }
        }
        Ok(())
    }
}

/// Draws a logo or profile picture that is an SVG. None for everything else, and for
/// one that can't be drawn, which is then kept as it was.
async fn redraw(to: &mut Target, storage: &Storage, wanted: &Wanted) -> Result<Option<Found>> {
    // Only pictures were stored without a seal.
    if wanted.record.is_some() {
        return Ok(None);
    }
    let most = usize::try_from(super::MAX_PICTURE).unwrap_or_default();
    let Some(content) = import_bytes::small(to, wanted, most).await? else {
        return Ok(None);
    };
    if !drawing::looks_like_svg(&content) {
        return Ok(None);
    }
    let id = std::slice::from_ref(&wanted.attachment);
    let row = store::find(to.db(), id).await?.pop();
    let (what, longest) = match row.map(|row| row.place) {
        Some(Place::Workspace) => ("the logo", drawing::LOGO),
        _ => ("this profile picture", drawing::AVATAR),
    };
    match drawing::drawn(content, longest).await {
        Ok(drawing) => {
            let kept = import_bytes::replace(to, storage, wanted, &drawing.png).await?;
            let font = if drawing.replaced {
                ", drawn with a replacement font. Compare it with the old one"
            } else {
                ""
            };
            to.noted(
                &wanted.storage,
                format!("{what} was an SVG, and is a PNG now{font}"),
            );
            Ok(Some(kept))
        }
        Err(why) => {
            to.noted(
                &wanted.storage,
                format!("{what} couldn't be drawn as a PNG: {why}"),
            );
            Ok(None)
        }
    }
}

/// What only the bytes could tell.
async fn arrived(
    to: &mut Target,
    wanted: &Wanted,
    kind: Option<&str>,
    created_at: i64,
    size: u64,
    detected: Option<&'static str>,
) -> Result<()> {
    let id = &wanted.attachment;
    if wanted.variant == Variant::Thumbnail {
        // An empty one is no preview.
        sqlx::query("UPDATE attachments SET thumbnail_size = nullif($2, 0) WHERE id = $1")
            .bind(id.as_str())
            .bind(size as i64)
            .execute(to.db())
            .await?;
        return Ok(());
    }
    let row = store::find(to.db(), std::slice::from_ref(id)).await?.pop();
    let row = row.ok_or_else(Error::not_found)?;
    let keys = to.keys();
    let context = Context::new(MIME);
    let seal = |text: &str| {
        keys.seal_string(&context, text)
            .map_err(anyhow::Error::from)
    };
    let bare = wanted.record.is_none();
    // A type that can't be opened stays as it is, like in 1.x.
    let declared = match &row.mime {
        Some(mime) => keys.open_string(&context, mime).ok(),
        None => Some(kind.filter(|_| bare).unwrap_or_default().to_owned()),
    };
    let mut mime = None;
    if let Some(declared) = declared {
        let settled = content::settle(&declared, detected);
        if bare && !content::picture(&settled) {
            let what = "browsers don't show this picture, so it is only offered to save";
            to.noted(&wanted.storage, what);
        }
        if settled != declared {
            mime = Some(seal(&settled)?);
        }
    }
    sqlx::query(
        "UPDATE attachments SET size = $2, detected = $3, mime = coalesce($4, mime),
            created_at = CASE WHEN $5 THEN $6 ELSE created_at END WHERE id = $1",
    )
    .bind(id.as_str())
    .bind(size as i64)
    .bind(detected.map(seal).transpose()?)
    .bind(mime)
    .bind(bare)
    .bind(created_at)
    .execute(to.db())
    .await?;
    Ok(())
}
