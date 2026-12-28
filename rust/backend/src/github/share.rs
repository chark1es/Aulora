//! References on cards and in messages.
//!
//! What someone sees through their account reaches others only here, and only
//! after they were shown exactly what that is. Everyone else who opens a link
//! sees what their own account may see.
use super::{
    links::{self, address, link},
    read::{Live, Reader, item, one},
};
use crate::{
    Ctx, Error, Result, access,
    connections::{Trouble, open, seal},
    new_id,
};
use aulora_api::{
    Id,
    access::Addon,
    github::{GetPreview, MAX_LINKS, Preview, Resolve, Resolved, Shared},
};

pub(super) const PREVIEW: &str = "github.preview";
const PREVIEW_MS: i64 = 10 * 60 * 1000;

/// The current state of a link, for this reader.
async fn look(reader: &Reader, link: &links::Link) -> Result<Shared, Trouble> {
    let repository = &link.repository;
    let Some((kind, number)) = link.item else {
        let got = reader.get(&format!("/repos/{repository}")).await?;
        let name = got.value["full_name"].as_str().unwrap_or(repository);
        return Ok(Shared {
            url: address(repository, None),
            title: name.to_owned(),
            kind: None,
            state: None,
        });
    };
    let value = one(reader, repository, kind, number).await?;
    let item = item(repository, kind, &value).ok_or(Trouble::Unanswered)?;
    Ok(Shared {
        url: item.url,
        title: item.title,
        kind: Some(kind),
        state: Some(item.state),
    })
}

impl Live for GetPreview {
    async fn run(self, reader: &Reader) -> Result<Preview, Trouble> {
        let link = link(&self.url).ok_or_else(|| {
            Error::invalid("Use a link to a repository, issue or pull request on github.com.")
        })?;
        let shared = look(reader, &link).await?;
        let got = reader.get(&format!("/repos/{}", link.repository)).await?;
        let state = &reader.state;
        let now = state.now();
        let id = new_id(now);
        let kept = sqlx::query(
            "INSERT INTO github_previews (id, user_id, connection_id, shared, expires_at)
             SELECT $1, $2, id, $4, $5 FROM connections WHERE id = $3 AND tokens IS NOT NULL
             FOR KEY SHARE",
        )
        .bind(id.as_str())
        .bind(reader.user.as_str())
        .bind(got.connection.as_str())
        .bind(seal(state, PREVIEW, id.as_str(), &shared)?)
        .bind(now + PREVIEW_MS)
        .execute(state.pool())
        .await?;
        if kept.rows_affected() == 0 {
            return Err(Trouble::NotConnected);
        }
        Ok(Preview {
            id,
            // Unknown counts as private.
            private: got.value["private"] != false,
            shared,
        })
    }
}

/// **For the board and chat.** What the caller agreed to share, for the command
/// that puts it on a card or into a message. It works once, and only for the
/// person who saw the preview. Seal it with the card or message. It never
/// changes by itself.
///
/// A plain link needs none of this. It shows nothing but its address.
#[allow(dead_code)] // The board and chat packages call it.
pub(crate) async fn shared(ctx: &mut Ctx, preview: &Id) -> Result<Shared> {
    let (user, now) = (ctx.user()?, ctx.now);
    access::require_addon(ctx.db(), Addon::Github).await?;
    let sealed: Option<String> = sqlx::query_scalar(
        "DELETE FROM github_previews WHERE id = $1 AND user_id = $2 AND expires_at > $3
         RETURNING shared",
    )
    .bind(preview.as_str())
    .bind(user.as_str())
    .bind(now)
    .fetch_optional(ctx.db())
    .await?;
    let sealed = sealed.ok_or_else(|| Error::invalid("That preview has ended. Look again."))?;
    open(&ctx.state, PREVIEW, preview.as_str(), &sealed)
}

impl Live for Resolve {
    async fn run(self, reader: &Reader) -> Result<Vec<Resolved>, Trouble> {
        if self.urls.len() > MAX_LINKS {
            return Err(Error::invalid("That's too many links at once.").into());
        }
        let mut list = Vec::with_capacity(self.urls.len());
        // One after the other, as GitHub asks.
        for url in self.urls {
            let now = match link(&url) {
                Some(link) => match look(reader, &link).await {
                    Ok(shared) => Some(shared),
                    Err(Trouble::Refused(_) | Trouble::Moved(_)) => None,
                    Err(trouble) => return Err(trouble),
                },
                None => None,
            };
            list.push(Resolved { url, now });
        }
        Ok(list)
    }
}
