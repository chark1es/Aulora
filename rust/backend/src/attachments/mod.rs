//! Uploaded files: chat attachments, card files, profile pictures and the logo.
//! See the README for how another feature uses them.
mod content;
mod drawing;
mod import;
mod import_bytes;
pub(crate) mod link;
mod messages;
pub(crate) mod pdf;
mod places;
mod reseal;
pub(crate) mod room;
pub(crate) mod serve;
pub(crate) mod storage;
mod store;
mod sweep;
#[cfg(test)]
pub(crate) mod tests;
mod upload;

pub(crate) use import_bytes::problem as import_problem;
pub(crate) use reseal::{reseal, sealed_by, sealing_versions};
#[allow(unused_imports)] // Some wait for the features that will call them.
pub(crate) use serve::describe;
#[allow(unused_imports)]
pub(crate) use store::{Holder, attach, copy, held, release};
pub(crate) use sweep::{GRACE_MS, NoBackup, adopt};
#[allow(unused_imports)]
pub(crate) use upload::max_bytes;

use crate::{Ctx, Error, Handle, Module, Result, State, access, people, seats::Seats};
use aulora_api::{
    Id,
    attachments::{self as api, Place, SetAvatar, SetLogo},
};
use axum::{
    Router,
    body::Bytes,
    routing::{get, put},
};
use tokio::sync::Mutex;
use upload::load;

/// How many downloads run at once, and how many of them one person has. Each has a part of up to
/// 4 MiB in memory, and twice that while it is opened. As many as a browser asks for at once
/// without waiting for itself.
const DOWNLOADS: usize = 32;
const DOWNLOADS_EACH: usize = 6;
/// Those of visitors, beside the others. They only load a logo from 1.x that is too large to keep.
const VISITORS: usize = 8;
/// The same for parts of up to 4 MiB that come in, and twice that while one is sealed. They have
/// places of their own, so that neither waits for the other. A client sends three parts of a
/// file at once.
const UPLOADS: usize = 24;
const UPLOADS_EACH: usize = 6;

/// What this module keeps for the life of the process.
pub(crate) struct Cache {
    downloads: Seats,
    uploads: Seats,
    /// The logo, by its ID. Everybody who comes to the sign-in page gets these same bytes, so
    /// visitors cost no memory. A file never changes, so another logo has another ID.
    logo: Mutex<Option<(Id, Bytes)>>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            downloads: Seats::new(DOWNLOADS, DOWNLOADS_EACH).with_visitors(VISITORS),
            uploads: Seats::new(UPLOADS, UPLOADS_EACH),
            logo: Mutex::default(),
        }
    }
}

pub fn module() -> Module {
    let parts = Router::new().route(
        "/v2/attachments/{upload}/{variant}/{index}",
        put(upload::receive),
    );
    import::importers(Module::new())
        .migration(
            500,
            "attachments",
            include_str!("../../migrations/0500_attachments.sql"),
        )
        .migration(
            501,
            "attachment imports",
            include_str!("../../migrations/0501_attachment_imports.sql"),
        )
        .migration(
            510,
            "attachment keys",
            include_str!("../../migrations/0510_attachment_keys.sql"),
        )
        .sealed("attachments", "name", store::NAME, "''")
        .sealed("attachments", "mime", store::MIME, "''")
        .sealed("attachments", "detected", store::MIME, "''")
        .sealed("attachments", "dimensions", store::DIMENSIONS, "''")
        .sealed("attachments", "blurhash", store::BLURHASH, "''")
        .command::<api::Start>()
        .command::<api::Finish>()
        .command::<api::Discard>()
        .command::<api::SetLogo>()
        .command::<api::SetAvatar>()
        .query::<api::Get>()
        .query::<api::GetProgress>()
        .query::<api::GetLimits>()
        .job::<sweep::Sweep>()
        .cleanup::<sweep::Uploads>()
        .message_hook::<messages::Files>()
        .routes(parts)
        .routes(
            Router::new()
                .route(&format!("{}/{{token}}", api::CONTENT), get(serve::download))
                .route(api::LOGO, get(serve::logo)),
        )
}

const LOGO: Holder<'static> = Holder {
    feature: "workspace",
    id: "logo",
};
/// For the logo and for a person's picture, as in 1.x.
const MAX_PICTURE: u64 = 4 * 1024 * 1024;

/// Refuses what every browser can't show, by what its bytes are.
fn picture(state: &State, row: &store::Row) -> Result<()> {
    let mime = store::open(state, store::MIME, row.mime.as_deref());
    if row.size <= MAX_PICTURE && mime.is_some_and(|mime| content::picture(&mime)) {
        return Ok(());
    }
    Err(Error::invalid(
        "It has to be a PNG, JPEG, GIF, WebP or AVIF picture of at most 4 MB.",
    ))
}

impl Handle for SetLogo {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        // Takes the policy lock alone, so it comes before everything else.
        access::set_logo(ctx, self.attachment.as_ref()).await?;
        let (user, now) = (ctx.user()?, ctx.now);
        release(ctx.db(), LOGO, None, now).await?;
        let Some(id) = &self.attachment else {
            return Ok(());
        };
        let row = store::lock(ctx.db(), id).await?;
        picture(&ctx.state, &row)?;
        let logo = std::slice::from_ref(id);
        attach(ctx.db(), &user, LOGO, &Place::Workspace, logo, now).await
    }
}

impl Handle for SetAvatar {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let before: Option<String> =
            sqlx::query_scalar("SELECT avatar FROM profiles WHERE user_id = $1")
                .bind(user.as_str())
                .fetch_optional(ctx.db())
                .await?
                .flatten();
        // Takes the policy lock, so it comes before the file. An error undoes it.
        people::set_avatar(ctx, Some(&self.attachment)).await?;
        let row = store::lock(ctx.db(), &self.attachment).await?;
        if row.uploader != user || row.place != Place::Profile || !row.ready {
            return Err(Error::not_found());
        }
        picture(&ctx.state, &row)?;
        // The sweep takes the one from before, unless something still shows it. If another
        // device was faster, it finds that one a day later.
        sqlx::query("UPDATE attachments SET idle_since = 0 WHERE id = $1 AND id <> $2")
            .bind(before)
            .bind(self.attachment.as_str())
            .execute(ctx.db())
            .await?;
        sqlx::query("UPDATE attachments SET idle_since = $2 WHERE id = $1")
            .bind(self.attachment.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        Ok(())
    }
}

/// All bytes of a finished upload of the caller's own, for a feature that keeps them
/// in a form of its own. The upload stays, so a repeat finds it again.
pub(crate) async fn take(state: &State, user: &Id, id: &Id, max: u64) -> Result<Vec<u8>> {
    let mut db = state.pool().acquire().await?;
    let row = store::find(&mut db, std::slice::from_ref(id)).await?.pop();
    let row = row
        .filter(|row| row.ready && row.uploader == *user)
        .ok_or_else(Error::not_found)?;
    if row.size > max {
        return Err(Error::invalid("The file is too large for this."));
    }
    drop(db);
    whole(state, &row).await
}

/// All of it at once. The caller has checked who asks, and that it isn't too large.
async fn whole(state: &State, row: &store::Row) -> Result<Vec<u8>> {
    let mut db = state.pool().acquire().await?;
    let parts = store::parts(&mut db, &row.id, api::Variant::Original).await?;
    drop(db);
    let mut bytes = Vec::with_capacity(row.size as usize);
    for part in &parts {
        bytes.extend_from_slice(&load(state, part).await?);
    }
    if bytes.len() as u64 != row.size {
        return Err(Error::not_found());
    }
    Ok(bytes)
}
