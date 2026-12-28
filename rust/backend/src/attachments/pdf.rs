//! A PDF in a message or on a card, for who draws its pages. The rights are those of a
//! download: whoever may read the place, as long as something there holds the file.
use super::{
    link,
    store::{self, MIME, Row, open},
    whole,
};
use crate::{Error, Result, State};
use aulora_api::{Code, Id};

const PDF: &str = "application/pdf";

/// Whether they may read it right now with this session, and whether it is a PDF of at most
/// `max` bytes.
pub(crate) async fn check(state: &State, user: &Id, session: &Id, id: &Id, max: u64) -> Result<()> {
    find(state, user, session, id, max).await.map(drop)
}

/// The same with its bytes.
pub(crate) async fn bytes(
    state: &State,
    user: &Id,
    session: &Id,
    id: &Id,
    max: u64,
) -> Result<Vec<u8>> {
    let row = find(state, user, session, id, max).await?;
    whole(state, &row).await
}

async fn find(state: &State, user: &Id, session: &Id, id: &Id, max: u64) -> Result<Row> {
    let now = state.now();
    let mut db = state.pool().acquire().await?;
    if !link::stands(&mut db, user, session, now).await? {
        return Err(Error::new(Code::SignInRequired, "Sign in again."));
    }
    let row = store::find(&mut db, std::slice::from_ref(id)).await?.pop();
    let row = row.ok_or_else(Error::not_found)?;
    store::may_read(&mut db, &row, user, now).await?;
    // What its bytes are, and for one from 1.x also what its uploader said.
    let kinds = [row.detected.as_deref(), row.mime.as_deref()];
    let pdf = |kind| open(state, MIME, kind).is_some_and(|mime| mime == PDF);
    if !kinds.into_iter().any(pdf) {
        return Err(Error::invalid("Only a PDF has pages here."));
    }
    if row.size > max {
        let why = "This PDF is too large to be shown here. Save it to open it.";
        return Err(Error::invalid(why));
    }
    Ok(row)
}
