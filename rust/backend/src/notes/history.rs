//! What each change of a note was, for the last 100 of them.
use super::read;
use crate::{Answer, Ctx, Error, Result, View, content, stored_id};
use aulora_api::{
    Id,
    notes::{
        GetRevision, MAX_REVISIONS, NoteHistory, NoteText, Revision, RevisionAction, RevisionEntry,
    },
};
use aulora_crypto::scope;

fn name(action: RevisionAction) -> &'static str {
    match action {
        RevisionAction::Created => "created",
        RevisionAction::Updated => "updated",
        RevisionAction::Renamed => "renamed",
        RevisionAction::Moved => "moved",
        RevisionAction::Tagged => "tagged",
        RevisionAction::Archived => "archived",
        RevisionAction::Restored => "restored",
        RevisionAction::Deleted => "deleted",
    }
}

/// The table allows no other names.
fn action(name: &str) -> RevisionAction {
    match name {
        "created" => RevisionAction::Created,
        "renamed" => RevisionAction::Renamed,
        "moved" => RevisionAction::Moved,
        "tagged" => RevisionAction::Tagged,
        "archived" => RevisionAction::Archived,
        "restored" => RevisionAction::Restored,
        "deleted" => RevisionAction::Deleted,
        _ => RevisionAction::Updated,
    }
}

/// Keeps a snapshot from before and after a change, and forgets the oldest.
/// The caller holds the note, so numbers follow each other.
pub(super) async fn record(
    ctx: &mut Ctx,
    note: &Id,
    number: i64,
    action: RevisionAction,
    before: Option<&NoteText>,
    after: &NoteText,
) -> Result<()> {
    let (id, actor, now) = (ctx.new_id(), ctx.user()?, ctx.now);
    let seal = |text| content::seal_json(&ctx.state, scope::NOTE_REVISION, &id, text);
    let (before, after) = (before.map(seal).transpose()?, seal(after)?);
    sqlx::query(
        "INSERT INTO note_revisions (id, note_id, number, actor, action, before, after, at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id.as_str())
    .bind(note.as_str())
    .bind(number)
    .bind(actor.as_str())
    .bind(name(action))
    .bind(before)
    .bind(after)
    .bind(now)
    .execute(ctx.db())
    .await?;
    sqlx::query("DELETE FROM note_revisions WHERE note_id = $1 AND number <= $2")
        .bind(note.as_str())
        .bind(number - MAX_REVISIONS as i64)
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// Revisions outlive their note until a job removes them, so ask for it first.
async fn check_note(view: &mut View, note: &Id) -> Result<()> {
    read(view).await?;
    sqlx::query("SELECT 1 FROM notes WHERE id = $1")
        .bind(note.as_str())
        .fetch_optional(view.db())
        .await?
        .map(|_| ())
        .ok_or_else(Error::not_found)
}

fn entry((number, actor, kind, at): (i64, String, String, i64)) -> Result<RevisionEntry> {
    Ok(RevisionEntry {
        number,
        actor: stored_id(actor)?,
        action: action(&kind),
        at,
    })
}

impl Answer for NoteHistory {
    async fn run(self, view: &mut View) -> Result<Vec<RevisionEntry>> {
        check_note(view, &self.note).await?;
        sqlx::query_as::<_, (i64, String, String, i64)>(
            "SELECT number, actor, action, at FROM note_revisions WHERE note_id = $1
             ORDER BY number DESC LIMIT $2",
        )
        .bind(self.note.as_str())
        .bind(MAX_REVISIONS as i64)
        .fetch_all(view.db())
        .await?
        .into_iter()
        .map(entry)
        .collect()
    }
}

type Row = (String, String, String, i64, Option<String>, Option<String>);

impl Answer for GetRevision {
    async fn run(self, view: &mut View) -> Result<Revision> {
        check_note(view, &self.note).await?;
        let row: Option<Row> = sqlx::query_as(
            "SELECT id, actor, action, at, before, after FROM note_revisions
             WHERE note_id = $1 AND number = $2",
        )
        .bind(self.note.as_str())
        .bind(self.number)
        .fetch_optional(view.db())
        .await?;
        let (id, actor, action, at, before, after) = row.ok_or_else(Error::not_found)?;
        let id = stored_id(id)?;
        let open = |sealed: Option<String>| -> Option<NoteText> {
            content::open_json(&view.state, scope::NOTE_REVISION, &id, &sealed?)
        };
        Ok(Revision {
            entry: entry((self.number, actor, action, at))?,
            before: open(before),
            after: open(after),
        })
    }
}
