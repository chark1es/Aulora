//! What was sent to Google and what came of it. Google knows no operation of ours, so a
//! row is written before each request: whoever finds one without an answer has to look at
//! the document before anything is sent again.
use super::super::from_log;
use crate::{Error, Result, State};
use aulora_api::{Id, files::EditedGoogle};
use aulora_crypto::Context;

pub(in crate::files) const ANSWER: &str = "file.google.edit";

/// One edit of one document.
pub(super) struct Edit<'a> {
    pub state: &'a State,
    pub google: &'a Id,
    pub save: &'a Id,
    /// Of everything that was asked.
    pub digest: Vec<u8>,
}

/// How many edits back a name is still looked for. Mostly it is the last one's.
const MARKS: i64 = 1_000;

pub(super) enum Known {
    /// Nothing of it was ever sent.
    New,
    Done(EditedGoogle),
    /// Sent, over this revision and at this time, and nobody knows what came of it.
    Sent {
        base: String,
        at: i64,
    },
}

impl Edit<'_> {
    fn context(&self) -> Context {
        Context::new(ANSWER).record(format!("{}:{}", self.google, self.save))
    }

    pub async fn known(&self) -> Result<Known> {
        type Row = (Vec<u8>, String, i64, Option<String>);
        let row: Option<Row> = sqlx::query_as(
            "SELECT digest, base, sent_at, answer FROM google_edits
             WHERE google_id = $1 AND save_id = $2",
        )
        .bind(self.google.as_str())
        .bind(self.save.as_str())
        .fetch_optional(self.state.pool())
        .await?;
        let Some((digest, base, at, answer)) = row else {
            return Ok(Known::New);
        };
        if digest != self.digest {
            return Err(from_log(aulora_files::Error::Reused));
        }
        let Some(answer) = answer else {
            return Ok(Known::Sent { base, at });
        };
        let answer = self.state.keys().open_string(&self.context(), &answer);
        let answer = serde_json::from_str(&answer.map_err(anyhow::Error::from)?)?;
        Ok(Known::Done(answer))
    }

    /// Notes that it is about to be sent. `before` is the time of the last try. False if
    /// somebody else is at it, and then it must not be sent.
    pub async fn send(&self, base: &str, before: Option<i64>, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "INSERT INTO google_edits (google_id, save_id, digest, base, sent_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (google_id, save_id) DO UPDATE SET base = $4, sent_at = $5
                WHERE google_edits.answer IS NULL AND google_edits.sent_at = $6",
        )
        .bind(self.google.as_str())
        .bind(self.save.as_str())
        .bind(&self.digest)
        .bind(base)
        .bind(now)
        .bind(before)
        .execute(self.state.pool())
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// The names that this document's last edits left, as far as it is known what came of them. Only
    /// these are nobody's any more. While an answer is missing, the name is all that can still tell.
    pub async fn done_marks(&self) -> Result<Vec<String>> {
        let saves: Vec<String> = sqlx::query_scalar(
            "SELECT save_id FROM google_edits WHERE google_id = $1 AND answer IS NOT NULL
             ORDER BY sent_at DESC LIMIT $2",
        )
        .bind(self.google.as_str())
        .bind(MARKS)
        .fetch_all(self.state.pool())
        .await?;
        let digests = super::super::log(self.state).await?.digests();
        let names = saves
            .iter()
            .map(|save| super::mark(digests, self.google, save));
        Ok(names.collect())
    }

    /// Google refused it for certain, so nothing of it was done.
    pub async fn forget(&self) -> Result<()> {
        sqlx::query(
            "DELETE FROM google_edits WHERE google_id = $1 AND save_id = $2 AND answer IS NULL",
        )
        .bind(self.google.as_str())
        .bind(self.save.as_str())
        .execute(self.state.pool())
        .await?;
        Ok(())
    }

    /// Keeps the answer for every repeat. It can quote the document, so it is sealed.
    pub async fn done(&self, answer: EditedGoogle) -> Result<EditedGoogle> {
        let text = serde_json::to_string(&answer)?;
        let sealed = self.state.keys().seal_string(&self.context(), &text);
        let kept = sqlx::query(
            "UPDATE google_edits SET answer = $3 WHERE google_id = $1 AND save_id = $2",
        )
        .bind(self.google.as_str())
        .bind(self.save.as_str())
        .bind(sealed.map_err(anyhow::Error::from)?)
        .execute(self.state.pool())
        .await?;
        if kept.rows_affected() == 0 {
            // The document left the list meanwhile, and its edits with it.
            return Err(Error::not_found());
        }
        Ok(answer)
    }
}
