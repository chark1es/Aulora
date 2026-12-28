//! The shared Markdown notes: a library of folders, tags and notes, with the
//! history of each note.
//!
//! **Order of locks.** Policy first, then [`hold`], then one note. Whoever
//! changes folders or tags has the library alone, so a note can't point at one
//! that is just being deleted, and two moves can't close a circle.
mod folders;
mod history;
mod import;
mod pages;
mod purge;
mod search;
mod stream;
mod tags;

use crate::{
    Ctx, Error, Module, Result, View,
    access::{self, Member, Permission, Scope},
};
use aulora_api::{Id, access::Addon, notes as api};
use aulora_crypto::scope;
use serde_json::json;

pub fn module() -> Module {
    Module::new()
        .migration(
            1000,
            "notes",
            include_str!("../../migrations/1000_notes.sql"),
        )
        .migration(
            1001,
            "folder revisions",
            include_str!("../../migrations/1001_folder_revisions.sql"),
        )
        .migration(
            1002,
            "tag revisions",
            include_str!("../../migrations/1002_tag_revisions.sql"),
        )
        .sealed("note_folders", "name", scope::NOTE_FOLDER, "id")
        .sealed("note_tags", "name", scope::NOTE_TAG, "id")
        .sealed("notes", "title", scope::NOTE_PAGE, "id")
        .sealed("notes", "body", scope::NOTE_PAGE, "id")
        .sealed("notes", "preview", scope::NOTE_PAGE, "id")
        .sealed("note_revisions", "before", scope::NOTE_REVISION, "id")
        .sealed("note_revisions", "after", scope::NOTE_REVISION, "id")
        .stream::<stream::Notes>()
        .job::<purge::PurgeNote>()
        .import::<import::Folders>()
        .import::<import::Tags>()
        .import::<import::Pages>()
        .import::<import::Revisions>()
        .command::<api::CreateFolder>()
        .command::<api::RenameFolder>()
        .command::<api::MoveFolder>()
        .command::<api::DeleteFolder>()
        .command::<api::CreateNote>()
        .command::<api::UpdateNote>()
        .command::<api::ArchiveNote>()
        .command::<api::DeleteNote>()
        .command::<api::CreateTag>()
        .command::<api::UpdateTag>()
        .command::<api::DeleteTag>()
        .query::<api::ListNotes>()
        .query::<api::GetNote>()
        .query::<api::NoteHistory>()
        .query::<api::GetRevision>()
        .query::<api::SearchNotes>()
}

const NOTES: &str = "notes";
/// The advisory lock of the library.
const LIBRARY: i64 = 0x006e_6f74_6573;

/// Opens a query or a stream.
async fn read(view: &mut View) -> Result<()> {
    let (user, now) = (view.caller.user.clone(), view.now);
    let (db, scope) = (view.db(), Scope::Workspace);
    access::allowed(db, &user, Permission::ViewNotes, &scope, now).await?;
    access::require_addon(db, Addon::Notes).await
}

/// Opens a command. As in 1.x, every permission here also needs `ViewNotes`.
async fn enter(ctx: &mut Ctx, permission: Permission) -> Result<Member> {
    let (user, now) = (ctx.user()?, ctx.now);
    let (db, scope) = (ctx.db(), Scope::Workspace);
    let member = access::require(db, &user, permission, &scope, now).await?;
    if !member.has(Permission::ViewNotes) {
        return Err(Error::denied());
    }
    access::require_addon(db, Addon::Notes).await?;
    Ok(member)
}

/// Keeps folders and tags as they are until the commit, or takes them `alone`
/// to change them.
async fn hold(ctx: &mut Ctx, alone: bool) -> Result<()> {
    sqlx::query(if alone {
        "SELECT pg_advisory_xact_lock($1)"
    } else {
        "SELECT pg_advisory_xact_lock_shared($1)"
    })
    .bind(LIBRARY)
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Something in the library is new, different or gone. The reader's own request
/// finds out which.
fn changed(ctx: &mut Ctx, kind: &'static str, id: &Id) {
    ctx.emit(NOTES, kind, json!({"id": id}));
}

fn full(what: &str, max: usize) -> Error {
    Error::conflict(format!("The workspace already has {max} {what}."))
}
