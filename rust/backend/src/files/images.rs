//! One picture out of a presentation, for whoever may read the file. A stranger has made what is
//! read here, so it happens in the worker of the engines, one picture for each request, and what
//! can't be decoded isn't given out.
use super::{
    act::{Act, editor, refused, token, version, work},
    from_log,
    host::actor,
    log,
    pages::hand_out,
};
use crate::{
    Caller, Error, Result, State,
    attachments::{link, serve},
    limit,
};
use aulora_api::{
    Id,
    files::{Format, GetImages, Images},
};
use aulora_files::Actor;
use axum::{
    body::Bytes,
    extract::{Path, Query, State as Shared},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;

/// So many pictures at once, and then so many a minute. A slide seldom has more than a dozen.
const AT_ONCE: u32 = 120;
const A_MINUTE: u32 = 240;
/// No part of a file has a longer name.
const LONGEST: usize = 512;

const NONE: &str = "This server can't show pictures of files of this kind.";

impl Act for GetImages {
    async fn act(self, state: &State, caller: &Caller) -> Result<Images> {
        let actor = actor(caller, 0);
        let log = log(state).await?;
        let known = log.revision(&actor, self.file.as_str(), self.revision);
        known.await.map_err(from_log)?;
        if editor(state, &self.file).await?.format != Format::Pptx {
            return Err(Error::invalid(NONE));
        }
        let url = token(state, caller, &self.file, self.revision)?;
        Ok(Images {
            url: format!("{url}/image"),
        })
    }
}

#[derive(Deserialize)]
pub(super) struct Wanted {
    part: String,
}

/// What the bytes are, by themselves and not by any name.
fn mime(bytes: &[u8]) -> Option<&'static str> {
    use aulora_plain::ImageKind;
    Some(match ImageKind::of(bytes)? {
        ImageKind::Png => "image/png",
        ImageKind::Jpeg => "image/jpeg",
        ImageKind::Webp => "image/webp",
    })
}

pub(super) async fn image(
    Shared(state): Shared<State>,
    Path(token): Path<String>,
    Query(Wanted { part }): Query<Wanted>,
    headers: HeaderMap,
) -> Result<Response> {
    let ticket = link::redeem(&state, &token)?;
    let mut named = ticket.what.split(':');
    let (Some("version"), Some(file), Some(revision)) = (named.next(), named.next(), named.next())
    else {
        return Err(Error::not_found());
    };
    let revision: i64 = revision.parse().map_err(|_| Error::not_found())?;
    let file = Id::new(file).ok_or_else(Error::not_found)?;
    if part.len() > LONGEST {
        return Err(Error::not_found());
    }
    let mut db = state.pool().acquire().await?;
    let key = format!("files.images:{}", ticket.user);
    limit::take(&mut db, state.now(), &key, AT_ONCE, A_MINUTE).await?;
    drop(db);
    // The first is kept until the last byte is out. Whoever takes the bytes slowly holds up no
    // change, which only needs the second.
    let seat = state.files().image(&ticket.user).await?;
    let room = state.files().room(&ticket.user).await?;
    // The log proves the session, and asks for access again for every picture.
    let session = ticket.session().as_str().as_bytes().to_vec();
    let actor = Actor::new(ticket.user.as_str(), session, 0);
    let bytes = version(&state, &actor, &file, revision).await?;
    let engine = editor(&state, &file).await?;
    let found = work(move || engine.editor.image(engine.format, &part, &bytes)).await?;
    drop(room);
    let found = Bytes::from(found.map_err(refused)?);
    let mime = mime(&found).ok_or_else(Error::not_found)?;
    let size = found.len() as u64;
    let Ok(range) = serve::range(&headers, size) else {
        return serve::unsatisfiable(size);
    };
    let sending = serve::Sending {
        name: None,
        mime,
        size,
        range: range.clone(),
        inline: true,
    };
    let bytes = match range {
        Some(range) => found.slice(range.start as usize..range.end as usize),
        None => found,
    };
    sending.response(hand_out(bytes, seat))
}
