//! The notes themselves.
use super::{changed, enter, folders, full, history, hold, purge::PurgeNote, read, tags};
use crate::{
    Answer, Ctx, Error, Handle, Result, State, View,
    access::{Permission, audit, text},
    content, stored_id,
};
use aulora_api::{
    Id,
    access::Cursor,
    notes::{
        ArchiveNote, CreateNote, DeleteNote, GetNote, ListNotes, MAX_BODY, MAX_NOTES, MAX_TITLE,
        Note, NotePage, NoteSummary, NoteText, RevisionAction, UpdateNote,
    },
};
use aulora_crypto::scope;
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection};

/// Notes in one list may take this many bytes. The rest of a frame is for the
/// folders and tags.
const BUDGET: usize = 3 << 20;

type Row = (
    String,
    Option<String>,
    String,
    String,
    Vec<String>,
    String,
    String,
    i64,
    i64,
    i64,
    bool,
);
const COLUMNS: &str = "id, folder_id, title, preview, tag_ids, creator, last_editor, created_at,
    updated_at, revision, archived";

fn summary(
    state: &State,
    (
        id,
        folder,
        title,
        preview,
        tags,
        creator,
        last_editor,
        created_at,
        updated_at,
        revision,
        archived,
    ): Row,
) -> Result<NoteSummary> {
    let id = stored_id(id)?;
    let title = content::open(state, scope::NOTE_PAGE, &id, &title);
    let preview = content::open(state, scope::NOTE_PAGE, &id, &preview);
    Ok(NoteSummary {
        folder: folder.map(stored_id).transpose()?,
        damaged: title.is_none(),
        title: title.unwrap_or_default(),
        preview: preview.unwrap_or_default(),
        tags: tags.into_iter().map(stored_id).collect::<Result<_>>()?,
        creator: stored_id(creator)?,
        last_editor: stored_id(last_editor)?,
        created_at,
        updated_at,
        revision,
        archived,
        id,
    })
}

/// Those of `wanted` that exist.
pub(super) async fn load(
    state: &State,
    db: &mut PgConnection,
    wanted: &[Id],
) -> Result<Vec<NoteSummary>> {
    let wanted: Vec<&str> = wanted.iter().map(Id::as_str).collect();
    let sql = format!("SELECT {COLUMNS} FROM notes WHERE id = ANY($1)");
    let rows: Vec<Row> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(wanted)
        .fetch_all(db)
        .await?;
    rows.into_iter().map(|row| summary(state, row)).collect()
}

/// Last changed first, as many as fit in one message.
pub(super) async fn page(
    state: &State,
    db: &mut PgConnection,
    before: Option<Cursor>,
) -> Result<NotePage> {
    let (at, id) = content::position(before);
    let sql = format!(
        "SELECT {COLUMNS} FROM notes WHERE $1::bigint IS NULL OR (updated_at, id) < ($1, $2)
         ORDER BY updated_at DESC, id DESC LIMIT $3"
    );
    let rows: Vec<Row> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(at)
        .bind(id)
        .bind(MAX_NOTES as i64 + 1)
        .fetch_all(db)
        .await?;
    let total = rows.len();
    let (mut notes, mut size) = (Vec::new(), 0);
    for row in rows.into_iter().take(MAX_NOTES) {
        let note = summary(state, row)?;
        size += serde_json::to_string(&note)?.len() + 1;
        if size > BUDGET {
            break;
        }
        notes.push(note);
    }
    let next = notes
        .last()
        .filter(|_| notes.len() < total)
        .map(|last| Cursor {
            at: last.updated_at,
            id: last.id.to_string(),
        });
    Ok(NotePage { notes, next })
}

impl Answer for ListNotes {
    async fn run(self, view: &mut View) -> Result<NotePage> {
        read(view).await?;
        let state = view.state.clone();
        page(&state, view.db(), self.before).await
    }
}

impl Answer for GetNote {
    async fn run(self, view: &mut View) -> Result<Note> {
        read(view).await?;
        let state = view.state.clone();
        let summary = load(&state, view.db(), std::slice::from_ref(&self.note))
            .await?
            .pop()
            .ok_or_else(Error::not_found)?;
        let body: String = sqlx::query_scalar("SELECT body FROM notes WHERE id = $1")
            .bind(self.note.as_str())
            .fetch_one(view.db())
            .await?;
        let body = content::open(&state, scope::NOTE_PAGE, &self.note, &body);
        Ok(Note {
            summary: NoteSummary {
                damaged: summary.damaged || body.is_none(),
                ..summary
            },
            body: body.unwrap_or_default(),
        })
    }
}

/// The start of the first line, without the sign of a heading, quote or list.
/// The rule and the lengths are those of 1.x.
pub(super) fn preview(body: &str) -> String {
    let line: String = body
        .trim_start()
        .chars()
        .take(120)
        .take_while(|c| !matches!(c, '\r' | '\n'))
        .collect();
    let rest = match line.trim_start_matches('#') {
        rest if (1..=6).contains(&(line.len() - rest.len())) => rest,
        _ => line.strip_prefix(['-', '*', '+', '>']).unwrap_or(&line),
    };
    let line = if rest.starts_with(char::is_whitespace) {
        rest
    } else {
        line.as_str()
    }
    .trim();
    if line.chars().count() > 96 {
        line.chars().take(95).chain(['…']).collect()
    } else {
        line.to_owned()
    }
}

/// Writes the texts, the folder and the tags of a note, and who did it.
async fn save(ctx: &mut Ctx, note: &Id, text: &NoteText, tags: &[String]) -> Result<()> {
    let (editor, now) = (ctx.user()?, ctx.now);
    let seal = |text: &str| content::seal(&ctx.state, scope::NOTE_PAGE, note, text);
    let (title, body) = (seal(&text.title)?, seal(&text.body)?);
    let preview = seal(&preview(&text.body))?;
    sqlx::query(
        "INSERT INTO notes AS n (id, folder_id, title, body, preview, tag_ids, creator, last_editor,
            created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $7, $8, $8)
         ON CONFLICT (id) DO UPDATE SET folder_id = $2, title = $3, body = $4, preview = $5,
            tag_ids = $6, last_editor = $7, updated_at = greatest(n.updated_at, $8),
            revision = n.revision + 1",
    )
    .bind(note.as_str())
    .bind(text.folder_id.as_ref().map(Id::as_str))
    .bind(title)
    .bind(body)
    .bind(preview)
    .bind(tags)
    .bind(editor.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    changed(ctx, "note", note);
    Ok(())
}

impl Handle for CreateNote {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        enter(ctx, Permission::CreateNotes).await?;
        let title = text(&self.title, "The title", MAX_TITLE, false)?;
        content::limit(&self.body, "A note", MAX_BODY)?;
        // Alone, so that two at once can't both take the last place.
        hold(ctx, true).await?;
        if let Some(folder) = &self.folder {
            folders::exists(ctx, folder).await?;
        }
        let tags = tags::check(ctx, self.tags).await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM notes")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_NOTES as i64 {
            return Err(full("notes, with the archived ones", MAX_NOTES));
        }
        let id = ctx.new_id();
        let after = NoteText {
            title,
            body: self.body,
            folder_id: self.folder,
            tag_ids: tags.iter().cloned().map(stored_id).collect::<Result<_>>()?,
        };
        save(ctx, &id, &after, &tags).await?;
        history::record(ctx, &id, 0, RevisionAction::Created, None, &after).await?;
        Ok(id)
    }
}

struct Current {
    text: NoteText,
    archived: bool,
    revision: i64,
}

type CurrentRow = (Option<String>, String, String, Vec<String>, bool, i64);

/// Reads a note for a change and holds it until the commit.
async fn current(ctx: &mut Ctx, note: &Id) -> Result<Current> {
    let row: Option<CurrentRow> = sqlx::query_as(
        "SELECT folder_id, title, body, tag_ids, archived, revision FROM notes WHERE id = $1
         FOR UPDATE",
    )
    .bind(note.as_str())
    .fetch_optional(ctx.db())
    .await?;
    let (folder, title, body, tags, archived, revision) = row.ok_or_else(Error::not_found)?;
    let open = |sealed: &str| {
        content::open(&ctx.state, scope::NOTE_PAGE, note, sealed).ok_or_else(content::unreadable)
    };
    Ok(Current {
        text: NoteText {
            title: open(&title)?,
            body: open(&body)?,
            folder_id: folder.map(stored_id).transpose()?,
            tag_ids: tags.into_iter().map(stored_id).collect::<Result<_>>()?,
        },
        archived,
        revision,
    })
}

/// The most exact name for a change, as in 1.x. `None` if nothing changed.
fn action(before: &NoteText, after: &NoteText) -> Option<RevisionAction> {
    let changes = [
        (before.title != after.title, RevisionAction::Renamed),
        (before.body != after.body, RevisionAction::Updated),
        (before.folder_id != after.folder_id, RevisionAction::Moved),
        (before.tag_ids != after.tag_ids, RevisionAction::Tagged),
    ];
    let mut made = changes
        .into_iter()
        .filter_map(|(changed, action)| changed.then_some(action));
    let first = made.next()?;
    Some(match made.next() {
        Some(_) => RevisionAction::Updated,
        None => first,
    })
}

impl Handle for UpdateNote {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        enter(ctx, Permission::EditNotes).await?;
        hold(ctx, false).await?;
        let Current {
            text: before,
            revision,
            ..
        } = current(ctx, &self.note).await?;
        if revision != self.revision {
            return Err(Error::conflict(
                "Someone else changed this note. Compare it with yours before you save.",
            ));
        }
        let mut after = before.clone();
        if let Some(title) = &self.title {
            after.title = text(title, "The title", MAX_TITLE, false)?;
        }
        if let Some(body) = self.body {
            content::limit(&body, "A note", MAX_BODY)?;
            after.body = body;
        }
        if let Some(folder) = self.folder {
            if let Some(folder) = &folder {
                folders::exists(ctx, folder).await?;
            }
            after.folder_id = folder;
        }
        let tags = match self.tags {
            Some(tags) => tags::check(ctx, tags).await?,
            None => after.tag_ids.iter().map(Id::to_string).collect(),
        };
        after.tag_ids = tags.iter().cloned().map(stored_id).collect::<Result<_>>()?;
        let Some(action) = action(&before, &after) else {
            return Ok(revision);
        };
        save(ctx, &self.note, &after, &tags).await?;
        let revision = revision + 1;
        history::record(ctx, &self.note, revision, action, Some(&before), &after).await?;
        Ok(revision)
    }
}

impl Handle for ArchiveNote {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let member = enter(ctx, Permission::EditNotes).await?;
        let note = current(ctx, &self.note).await?;
        if note.archived == self.archived {
            return Ok(());
        }
        let now = ctx.now;
        sqlx::query(
            "UPDATE notes SET archived = $2, last_editor = $3, revision = revision + 1,
                updated_at = greatest(updated_at, $4) WHERE id = $1",
        )
        .bind(self.note.as_str())
        .bind(self.archived)
        .bind(member.user().as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        changed(ctx, "note", &self.note);
        let action = if self.archived {
            RevisionAction::Archived
        } else {
            RevisionAction::Restored
        };
        let (number, text) = (note.revision + 1, &note.text);
        history::record(ctx, &self.note, number, action, Some(text), text).await
    }
}

impl Handle for DeleteNote {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        enter(ctx, Permission::DeleteNotes).await?;
        // Meetings first, as when one gets its note.
        crate::meetings::without_note(ctx, &self.note).await?;
        let find = "SELECT revision FROM notes WHERE id = $1 FOR UPDATE";
        let revision: Option<i64> = sqlx::query_scalar(find)
            .bind(self.note.as_str())
            .fetch_optional(ctx.db())
            .await?;
        content::as_seen(self.revision, revision.ok_or_else(Error::not_found)?)?;
        let gone = sqlx::query("DELETE FROM notes WHERE id = $1")
            .bind(self.note.as_str())
            .execute(ctx.db())
            .await?;
        if gone.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        let purge = PurgeNote {
            note: self.note.clone(),
        };
        let now = ctx.now;
        ctx.enqueue(&purge, Some(self.note.as_str()), now).await?;
        changed(ctx, "note", &self.note);
        audit(
            ctx,
            "workspaceNotes.deleteNote",
            Some(&self.note),
            json!({}),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_is_the_first_line_without_its_marks() {
        let rockets = "🚀".repeat(120);
        let short = format!("{}…", "🚀".repeat(95));
        for (body, expected) in [
            (
                "\n## Plan for Friday\nMore details below",
                "Plan for Friday",
            ),
            ("- milk\n- eggs", "milk"),
            ("> said\r\nmore", "said"),
            ("#hashtag", "#hashtag"),
            ("####### seven", "####### seven"),
            ("-5 degrees", "-5 degrees"),
            ("", ""),
            (" \n ", ""),
            (rockets.as_str(), short.as_str()),
        ] {
            assert_eq!(preview(body), expected, "{body}");
        }
    }

    #[test]
    fn one_change_is_named_and_several_are_an_update() {
        let id = |name: &str| Id::new(name).unwrap();
        let old = NoteText {
            title: "a".into(),
            body: "b".into(),
            folder_id: None,
            tag_ids: vec![],
        };
        let edit = |change: &dyn Fn(&mut NoteText)| {
            let mut new = old.clone();
            change(&mut new);
            action(&old, &new)
        };
        assert_eq!(edit(&|_| {}), None);
        for (found, expected) in [
            (edit(&|n| n.title = "c".into()), RevisionAction::Renamed),
            (edit(&|n| n.body = "c".into()), RevisionAction::Updated),
            (
                edit(&|n| n.folder_id = Some(id("f"))),
                RevisionAction::Moved,
            ),
            (edit(&|n| n.tag_ids.push(id("t"))), RevisionAction::Tagged),
            (
                edit(&|n| {
                    n.title = "c".into();
                    n.folder_id = Some(id("f"));
                }),
                RevisionAction::Updated,
            ),
        ] {
            assert_eq!(found, Some(expected));
        }
    }
}
