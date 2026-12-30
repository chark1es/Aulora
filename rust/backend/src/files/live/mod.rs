//! Reading and editing Google documents where they are, in Drive.
//!
//! A person works with their own connection on what they picked. A client gets the same
//! models as for Office files and sends the same edits. Here they become requests of
//! Google's APIs, and afterwards the server reads the result back and says what is
//! different from what the person wanted.
//!
//! **Once, as far as that can be told.** Google has no name for a request, so each edit
//! leaves something in the document that nobody sees there and that is written in the same
//! step or not at all. After a lost answer that says whether the edit is in. The README has
//! the cases in which it can't be told.
mod cells;
mod deck;
mod doc;
mod docs;
mod fit;
mod grid;
mod journal;
mod plan;
mod proof;
mod shapes;
mod sheets;
mod slides;
mod whole;

use super::{
    act::{Act, author},
    edit::Refusal,
    from_log,
    native::own,
};
use crate::{Caller, Error, Result, State, access as policy, limit};
use aulora_api::{
    Code, Id,
    files::{self as api, EditedGoogle, GoogleContent, GoogleKind},
};
use aulora_drive_sync::{Call, DriveError};
use aulora_files::Digests;
use journal::Edit;

pub(super) use docs::Kept as KeptDoc;
pub(super) use journal::ANSWER;
pub(super) use sheets::Kept as KeptWindow;
pub(super) use slides::Kept as KeptDeck;

const READ_MS: i64 = 30_000;
const WRITE_MS: i64 = 60_000;
/// How long parts of one reading are given out.
const VIEW_MS: i64 = 5 * 60 * 1000;
/// How long what somebody saw is remembered. Google takes edits to a revision for several
/// minutes, and a little longer if nobody writes.
const KEPT_MS: i64 = 30 * 60 * 1000;
/// Of all documents together, about.
const KEPT: usize = 64 * 1024 * 1024;

/// What edits leave behind starts like this.
const MARK: &str = "aulora-";

/// The name that one edit leaves. Whoever has no key can't tell one from another.
fn mark(digests: &Digests, google: &Id, save: &str) -> String {
    let tag = digests.tag("google-mark", save.as_bytes());
    let tag: String = tag[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("{MARK}{google}-{tag}")
}

fn call(connection: &str, timeout_ms: i64) -> Call {
    Call {
        grant: connection.to_owned(),
        timeout_ms,
        shared_drive: None,
    }
}

fn unreached(e: DriveError) -> Error {
    match e {
        DriveError::Refused(403) => Error::new(
            Code::Denied,
            "In Google you may not do that with this document.",
        ),
        DriveError::Refused(_) => Error::invalid("Google didn't take that."),
        DriveError::RateLimited => Error::new(
            Code::Unavailable,
            "Google asks to slow down. Try again in a moment.",
        ),
        e => super::drive::from_sync(e.into()),
    }
}

fn refused(why: Refusal) -> Error {
    super::act::refused(why)
}

/// Each person has as many requests a minute as Google gives them.
async fn throttle(state: &State, caller: &Caller, what: &str) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let key = format!("files.google.{what}:{}", caller.user);
    limit::take(&mut db, state.now(), &key, 60, 60).await
}

fn expired() -> Error {
    from_log(aulora_files::Error::Expired)
}

fn on_its_way() -> Error {
    Error::new(
        Code::Unavailable,
        "This change is on its way already. Ask again in a moment.",
    )
}

fn unknown() -> Error {
    Error::new(
        Code::Unavailable,
        "Google hasn't said yet whether this change arrived. Ask again in a moment.",
    )
}

impl Act for api::ReadGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<GoogleContent> {
        let entry = own(state, caller, &self.google).await?;
        match entry.kind {
            GoogleKind::Document => docs::read(state, caller, &entry, &self).await,
            GoogleKind::Spreadsheet => sheets::read(state, caller, &entry, &self).await,
            GoogleKind::Presentation => slides::read(state, caller, &entry, &self).await,
        }
    }
}

/// One request to edit, on its way.
struct Trip<'a> {
    edit: Edit<'a>,
    connection: &'a str,
    drive_file: &'a str,
    mark: String,
}

impl Act for api::EditGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<EditedGoogle> {
        let actor = author(state, caller, &self.once)?;
        throttle(state, caller, "edit").await?;
        {
            // Not in a timeout.
            let mut db = state.pool().acquire().await?;
            policy::member(&mut db, &caller.user, true, state.now()).await?;
        }
        let entry = own(state, caller, &self.google).await?;
        let connection = entry.connection()?;
        let digests = super::log(state).await?.digests();
        let asked = serde_json::to_vec(&(&self.revision, &self.change))?;
        let trip = Trip {
            edit: Edit {
                state,
                google: &entry.id,
                save: &self.once.save,
                digest: digests.tag("google-edit", &asked),
            },
            connection,
            drive_file: &entry.drive_file,
            mark: mark(digests, &entry.id, self.once.save.as_str()),
        };
        // One after another, so that a repeat finds what the first one came to.
        let _turn = state.files().turn(format!("google:{}", entry.id)).await?;
        let fresh = actor.epoch == self.once.epoch;
        let revision = self.revision.as_deref();
        match entry.kind {
            GoogleKind::Document => trip.edit_doc(fresh, revision, self.change).await,
            GoogleKind::Spreadsheet => trip.edit_sheet(fresh, revision, self.change).await,
            GoogleKind::Presentation => trip.edit_deck(fresh, revision, self.change).await,
        }
    }
}
