//! Profiles, private notes and chosen statuses from 1.x.
use super::{
    presence::{choice_name, shown, status_name, text_context},
    profiles::bio_context,
};
use crate::{
    Result,
    import::{Import, Ms, Old, Reference, Target},
};
use aulora_api::people::Choice;
use aulora_crypto::Context;
use serde::Deserialize;

const FEATURE: &str = "people";

/// The personal part of a membership.
pub(super) struct Profiles;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProfileRow {
    user_id: String,
    bio_ciphertext: Option<String>,
    avatar_storage_id: Option<String>,
}

impl Import for Profiles {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "members";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs_person("userId"),
        Reference::may("avatarStorageId", "files", "_storage"),
    ];
    type Row = ProfileRow;

    async fn store(to: &mut Target, rows: Vec<Old<ProfileRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if row.bio_ciphertext.is_none() && row.avatar_storage_id.is_none() {
                to.pass(&id);
                continue;
            }
            let bio = row
                .bio_ciphertext
                .map(|bio| to.sealed(&id, "the bio", &bio_context(), bio))
                .transpose()?;
            let done = sqlx::query(
                // The name of a bot may be there already.
                "INSERT INTO profiles (user_id, bio, avatar) VALUES ($1, $2, $3)
                 ON CONFLICT (user_id) DO UPDATE SET bio = excluded.bio, avatar = excluded.avatar
                 WHERE profiles.bio IS NULL AND profiles.avatar IS NULL",
            )
            .bind(&row.user_id)
            .bind(bio)
            .bind(row.avatar_storage_id)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, format!("{} has two profiles", row.user_id));
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ProfileRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(Option<String>, Option<String>)> =
                sqlx::query_as("SELECT bio, avatar FROM profiles WHERE user_id = $1")
                    .bind(&row.user_id)
                    .fetch_optional(to.db())
                    .await?;
            let old = row.bio_ciphertext.as_deref();
            let same = stored.is_some_and(|(bio, avatar)| {
                to.same_sealed(&bio_context(), old, bio.as_deref())
                    && avatar == row.avatar_storage_id
            });
            if !same {
                to.differs(&id, "the profile isn't the same");
            }
        }
        Ok(())
    }
}

/// What someone wrote about others for themselves.
pub(super) struct Notes;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NoteRow {
    author_id: String,
    target_user_id: String,
    body_ciphertext: String,
    updated_at: Ms,
}

impl NoteRow {
    fn context(&self) -> Context {
        Context::user_note(&self.author_id, &self.target_user_id)
    }
}

impl Import for Notes {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "userNotes";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs_person("authorId"),
        Reference::needs_person("targetUserId"),
    ];
    type Row = NoteRow;

    async fn store(to: &mut Target, rows: Vec<Old<NoteRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let body = to.sealed(&id, "the note", &row.context(), row.body_ciphertext.clone())?;
            let done = sqlx::query(
                "INSERT INTO member_notes (id, author_id, about_id, body, updated_at)
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT (author_id, about_id) DO NOTHING",
            )
            .bind(&id)
            .bind(&row.author_id)
            .bind(&row.target_user_id)
            .bind(body)
            .bind(row.updated_at.0)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, "the same person has another note about the same one");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<NoteRow>>) -> Result<()> {
        type Stored = (String, String, String, i64);
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT author_id, about_id, body, updated_at FROM member_notes WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let same = stored.is_some_and(|(author, about, body, updated_at)| {
                author == row.author_id
                    && about == row.target_user_id
                    && updated_at == row.updated_at.0
                    && to.same_sealed(&row.context(), Some(&row.body_ciphertext), Some(&body))
            });
            if !same {
                to.differs(&id, "the note isn't the same");
            }
        }
        Ok(())
    }
}

/// Statuses that people chose and what they wrote beside them. When someone was
/// last there isn't kept.
pub(super) struct Statuses;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StatusRow {
    user_id: String,
    status: String,
    manual: Option<bool>,
    custom_status_ciphertext: Option<String>,
}

impl StatusRow {
    /// `None` for a status that 1.x didn't have.
    fn choice(&self) -> Option<Choice> {
        Some(match (self.manual, self.status.as_str()) {
            (Some(true), "idle") => Choice::Idle,
            (Some(true), "dnd") => Choice::Dnd,
            // Whoever chose to look offline.
            (Some(true), "offline") => Choice::Invisible,
            (_, "online" | "idle" | "dnd" | "offline") => Choice::Automatic,
            _ => return None,
        })
    }
}

impl Import for Statuses {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "presence";
    const REFERENCES: &'static [Reference] = &[Reference::needs_person("userId")];
    type Row = StatusRow;

    async fn store(to: &mut Target, rows: Vec<Old<StatusRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let Some(choice) = row.choice() else {
                to.reject(&id, "its status is unknown");
                continue;
            };
            if choice == Choice::Automatic && row.custom_status_ciphertext.is_none() {
                to.leave(
                    &id,
                    "the status was automatic and starts again when they connect",
                );
                continue;
            }
            let text = row
                .custom_status_ciphertext
                .map(|text| to.sealed(&id, "the status text", &text_context(), text))
                .transpose()?;
            // 1.x had no end for a text, so there is none to bring along.
            let done = sqlx::query(
                "INSERT INTO presence (user_id, choice, status, text) VALUES ($1, $2, $3, $4)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&row.user_id)
            .bind(choice_name(choice))
            .bind(status_name(shown(choice, false, false)))
            .bind(text)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(&id, format!("{} has two statuses", row.user_id));
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<StatusRow>>) -> Result<()> {
        type Stored = (String, String, Option<String>, Option<i64>);
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT choice, status, text, text_until FROM presence WHERE user_id = $1",
            )
            .bind(&row.user_id)
            .fetch_optional(to.db())
            .await?;
            let expected = row.choice();
            let old = row.custom_status_ciphertext.as_deref();
            let same =
                stored
                    .zip(expected)
                    .is_some_and(|((choice, status, text, until), expected)| {
                        choice == choice_name(expected)
                            && status == status_name(shown(expected, false, false))
                            && until.is_none()
                            && to.same_sealed(&text_context(), old, text.as_deref())
                    });
            if !same {
                to.differs(&id, "the status isn't the same");
            }
        }
        Ok(())
    }
}
