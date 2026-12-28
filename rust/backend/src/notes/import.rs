//! Folders, tags, notes and revisions of 1.x. `docs/rust-redesign/import.md`
//! describes the framework.
//!
//! Sealed values move as they are: the scopes and the IDs are the same.
use super::pages;
use crate::{
    Result,
    import::{Import, Ms, Old, Reference, Target, Whole},
};
use aulora_crypto::{Context, scope};
use serde::Deserialize;

const FEATURE: &str = "notes";

fn context(scope: &'static str, id: &str) -> Context {
    Context::new(scope).record(id)
}

pub(super) struct Folders;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FolderRow {
    name_ciphertext: String,
    parent_id: Option<String>,
    position: Whole,
    creator_id: String,
    created_at: Ms,
    updated_at: Ms,
}

impl Import for Folders {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "noteFolders";
    const REFERENCES: &'static [Reference] = &[Reference::person("creatorId")];
    type Row = FolderRow;

    async fn store(to: &mut Target, rows: Vec<Old<FolderRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let sealed = context(scope::NOTE_FOLDER, &id);
            let name = to.sealed(&id, "the name", &sealed, row.name_ciphertext)?;
            sqlx::query(
                "INSERT INTO note_folders (id, name, position, creator, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(&id)
            .bind(name)
            .bind(row.position.0)
            .bind(row.creator_id)
            .bind(row.created_at.0)
            .bind(row.updated_at.0)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    /// A folder can come before the one that it is in. There are at most 500.
    async fn finish(to: &mut Target) -> Result<()> {
        for Old { id, row, .. } in to.table::<FolderRow>(Self::TABLE).await? {
            let Some(parent) = row.parent_id.filter(|parent| *parent != id) else {
                continue;
            };
            let done = sqlx::query(
                "UPDATE note_folders SET parent_id = $2 WHERE id = $1
                 AND EXISTS (SELECT 1 FROM note_folders WHERE id = $2)",
            )
            .bind(&id)
            .bind(&parent)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                let what = format!("the folder {parent} around it is gone, so it is at the top");
                to.unresolved(&id, what);
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<FolderRow>>) -> Result<()> {
        type Stored = (String, Option<String>, i32, String, i64, i64);
        let parents: Vec<&String> = rows
            .iter()
            .filter_map(|old| old.row.parent_id.as_ref())
            .collect();
        let known = to.stored(FEATURE, Self::TABLE, &parents).await?;
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT name, parent_id, position, creator, created_at, updated_at
                 FROM note_folders WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let expected = row
                .parent_id
                .filter(|parent| *parent != id && known.contains(parent));
            let sealed = context(scope::NOTE_FOLDER, &id);
            let same = stored.is_some_and(|(name, parent, position, creator, created, updated)| {
                to.same_sealed(&sealed, Some(&row.name_ciphertext), Some(&name))
                    && parent == expected
                    && position == row.position.0
                    && creator == row.creator_id
                    && (created, updated) == (row.created_at.0, row.updated_at.0)
            });
            if !same {
                to.differs(&id, "the folder isn't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct Tags;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TagRow {
    name_ciphertext: String,
    color: String,
    creator_id: String,
    created_at: Ms,
}

impl Import for Tags {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "noteTags";
    const REFERENCES: &'static [Reference] = &[Reference::person("creatorId")];
    type Row = TagRow;

    async fn store(to: &mut Target, rows: Vec<Old<TagRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let sealed = context(scope::NOTE_TAG, &id);
            let name = to.sealed(&id, "the name", &sealed, row.name_ciphertext)?;
            sqlx::query(
                "INSERT INTO note_tags (id, name, color, creator, created_at)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&id)
            .bind(name)
            .bind(row.color)
            .bind(row.creator_id)
            .bind(row.created_at.0)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<TagRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(String, String, String, i64)> = sqlx::query_as(
                "SELECT name, color, creator, created_at FROM note_tags WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let sealed = context(scope::NOTE_TAG, &id);
            let same = stored.is_some_and(|(name, color, creator, created)| {
                to.same_sealed(&sealed, Some(&row.name_ciphertext), Some(&name))
                    && (color, creator) == (row.color, row.creator_id)
                    && created == row.created_at.0
            });
            if !same {
                to.differs(&id, "the tag isn't the same");
            }
        }
        Ok(())
    }
}

pub(super) struct Pages;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PageRow {
    folder_id: Option<String>,
    title_ciphertext: String,
    body_ciphertext: String,
    tag_ids: Vec<String>,
    creator_id: String,
    last_editor_id: String,
    archived: bool,
    created_at: Ms,
    updated_at: Ms,
    revision: Whole,
}

impl Import for Pages {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "notePages";
    const REFERENCES: &'static [Reference] = &[
        Reference::may("folderId", FEATURE, "noteFolders"),
        Reference::may("tagIds", FEATURE, "noteTags"),
        Reference::person("creatorId"),
        Reference::person("lastEditorId"),
    ];
    type Row = PageRow;

    async fn store(to: &mut Target, rows: Vec<Old<PageRow>>) -> Result<()> {
        let keys = to.keys();
        for Old { id, row, .. } in rows {
            let sealed = context(scope::NOTE_PAGE, &id);
            let title = to.sealed(&id, "the title", &sealed, row.title_ciphertext)?;
            let body = to.sealed(&id, "the text", &sealed, row.body_ciphertext)?;
            // New in 2.0. A text that can't be opened has none.
            let text = keys.open_string(&sealed, &body).unwrap_or_default();
            let preview = keys
                .seal_string(&sealed, &pages::preview(&text))
                .map_err(anyhow::Error::from)?;
            sqlx::query(
                "INSERT INTO notes (id, folder_id, title, body, preview, tag_ids, creator,
                    last_editor, archived, created_at, updated_at, revision)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
            )
            .bind(&id)
            .bind(row.folder_id)
            .bind(title)
            .bind(body)
            .bind(preview)
            .bind(row.tag_ids)
            .bind(row.creator_id)
            .bind(row.last_editor_id)
            .bind(row.archived)
            .bind(row.created_at.0)
            .bind(row.updated_at.0)
            .bind(i64::from(row.revision.0))
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<PageRow>>) -> Result<()> {
        type Stored = (
            Option<String>,
            String,
            String,
            String,
            Vec<String>,
            String,
            String,
            bool,
            i64,
            i64,
            i64,
        );
        let notes: Vec<String> = rows.iter().map(|old| old.id.clone()).collect();
        let keys = to.keys();
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT folder_id, title, body, preview, tag_ids, creator, last_editor, archived,
                    created_at, updated_at, revision FROM notes WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let Some((
                folder,
                title,
                body,
                preview,
                tags,
                creator,
                editor,
                archived,
                created,
                updated,
                revision,
            )) = stored
            else {
                to.differs(&id, "the note is missing");
                continue;
            };
            let sealed = context(scope::NOTE_PAGE, &id);
            let text = keys.open_string(&sealed, &body).unwrap_or_default();
            let shown = keys.open_string(&sealed, &preview);
            let same = to.same_sealed(&sealed, Some(&row.title_ciphertext), Some(&title))
                && to.same_sealed(&sealed, Some(&row.body_ciphertext), Some(&body))
                && shown.is_ok_and(|shown| shown == pages::preview(&text))
                && folder == row.folder_id
                && tags == row.tag_ids
                && (creator, editor) == (row.creator_id, row.last_editor_id)
                && archived == row.archived
                && (created, updated) == (row.created_at.0, row.updated_at.0)
                && revision == i64::from(row.revision.0);
            if !same {
                to.differs(&id, "the note isn't the same");
            }
        }
        // The numbers of a note follow each other up to its own. Looked at here, because
        // each note comes once: its revisions can be in very many batches.
        let gaps: Vec<String> = sqlx::query_scalar(
            "SELECT n.id FROM notes n JOIN note_revisions r ON r.note_id = n.id
             WHERE n.id = ANY($1) GROUP BY n.id, n.revision
             HAVING max(r.number) <> n.revision OR max(r.number) - min(r.number) + 1 <> count(*)",
        )
        .bind(notes)
        .fetch_all(to.db())
        .await?;
        for note in gaps {
            to.differs(&note, "the revisions of the note don't have its numbers");
        }
        Ok(())
    }
}

pub(super) struct Revisions;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RevisionRow {
    note_id: String,
    actor_id: String,
    action: String,
    before_ciphertext: Option<String>,
    after_ciphertext: Option<String>,
    at: Ms,
}

/// Until all revisions of a note are here, they have numbers far below zero, in
/// the order in which 1.x made them. No real number comes near.
const WAITING: i64 = -4_000_000_000_000_000_000;

impl Import for Revisions {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "noteRevisions";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("noteId", FEATURE, "notePages"),
        Reference::person("actorId"),
    ];
    type Row = RevisionRow;

    async fn store(to: &mut Target, rows: Vec<Old<RevisionRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let sealed = context(scope::NOTE_REVISION, &id);
            let mut seal = |value: Option<String>, what: &str| {
                value
                    .map(|value| to.sealed(&id, what, &sealed, value))
                    .transpose()
            };
            let before = seal(row.before_ciphertext, "the text before the change")?;
            let after = seal(row.after_ciphertext, "the text after the change")?;
            // Room for a thousand in one millisecond.
            let first = WAITING + created_at * 1000;
            sqlx::query(
                "INSERT INTO note_revisions (id, note_id, number, actor, action, before, after, at)
                 SELECT $1, $2, coalesce(max(number) + 1, $3), $4, $5, $6, $7, $8
                 FROM note_revisions WHERE note_id = $2 AND number >= $3 AND number < $3 + 1000",
            )
            .bind(&id)
            .bind(row.note_id)
            .bind(first)
            .bind(row.actor_id)
            .bind(row.action)
            .bind(before)
            .bind(after)
            .bind(row.at.0)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    /// 1.x had no numbers. Each change made the note's revision one higher and
    /// left one row, so the newest row has the number of the note.
    async fn finish(to: &mut Target) -> Result<()> {
        sqlx::query(
            "UPDATE note_revisions r SET number = o.number FROM (
                SELECT r.id, n.revision + 1
                    - row_number() OVER (PARTITION BY r.note_id ORDER BY r.number DESC) AS number
                FROM note_revisions r JOIN notes n ON n.id = r.note_id
             ) o WHERE r.id = o.id",
        )
        .execute(to.db())
        .await?;
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<RevisionRow>>) -> Result<()> {
        type Stored = (
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            i64,
            bool,
        );
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT r.note_id, r.actor, r.action, r.before, r.after, r.at,
                    r.number <= n.revision AND r.number > $2
                 FROM note_revisions r JOIN notes n ON n.id = r.note_id WHERE r.id = $1",
            )
            .bind(&id)
            .bind(WAITING / 2)
            .fetch_optional(to.db())
            .await?;
            let sealed = context(scope::NOTE_REVISION, &id);
            let (old_before, old_after) = (
                row.before_ciphertext.as_deref(),
                row.after_ciphertext.as_deref(),
            );
            let same = stored.is_some_and(|(note, actor, action, before, after, at, numbered)| {
                to.same_sealed(&sealed, old_before, before.as_deref())
                    && to.same_sealed(&sealed, old_after, after.as_deref())
                    && note == row.note_id
                    && (&actor, &action) == (&row.actor_id, &row.action)
                    && at == row.at.0
                    && numbered
            });
            if !same {
                to.differs(&id, "the revision isn't the same");
            }
        }
        Ok(())
    }
}
