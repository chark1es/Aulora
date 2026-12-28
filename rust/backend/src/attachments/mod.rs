//! Uploaded files: chat attachments, card files, profile pictures and the logo.
//! See the README for how another feature uses them.
mod content;
mod import;
mod import_bytes;
pub(crate) mod link;
mod messages;
mod places;
pub(crate) mod serve;
pub(crate) mod storage;
mod store;
mod sweep;
#[cfg(test)]
pub(crate) mod tests;
mod upload;

#[allow(unused_imports)] // Some wait for the features that will call them.
pub(crate) use import_bytes::problem as import_problem;
pub(crate) use serve::describe;
#[allow(unused_imports)]
pub(crate) use store::{Holder, attach, copy, held, release};
pub(crate) use sweep::{GRACE_MS, NoBackup};
#[allow(unused_imports)]
pub(crate) use upload::{max_bytes, set_max_bytes};

use crate::{Ctx, Error, Handle, Module, Result, State, access};
use aulora_api::{
    Id,
    attachments::{self as api, Place, SetLogo},
};
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, put},
};
use upload::load;

pub fn module() -> Module {
    let parts = Router::new()
        .route(
            "/v2/attachments/{upload}/{variant}/{index}",
            put(upload::receive),
        )
        .layer(DefaultBodyLimit::max(api::PART as usize));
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
        .command::<api::Start>()
        .command::<api::Finish>()
        .command::<api::Discard>()
        .command::<api::SetLogo>()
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
/// As in 1.x.
const MAX_LOGO: u64 = 4 * 1024 * 1024;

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
        let mime = store::open(&ctx.state, store::MIME, row.mime.as_deref());
        let picture = mime.is_some_and(|mime| content::picture(&mime));
        if !picture || row.size > MAX_LOGO {
            return Err(Error::invalid(
                "A logo has to be a PNG, JPEG, GIF, WebP or AVIF picture of at most 4 MB.",
            ));
        }
        let logo = std::slice::from_ref(id);
        attach(ctx.db(), &user, LOGO, &Place::Workspace, logo, now).await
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
    let parts = store::parts(&mut db, id, api::Variant::Original).await?;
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
