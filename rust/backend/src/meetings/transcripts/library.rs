//! Reading, searching, correcting, exporting and deleting transcripts.
use super::{
    Reader, changed, ingest, reader,
    session::{self, ROW, Row, row},
    settings, summary, writer,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, State, View, access, limit, meetings::one_line,
    seen::check_text, stored_id,
};
use aulora_api::{
    Id,
    transcripts::{
        DeleteTranscript, EditLine, Export, ExportTranscript, GetTranscript, Hit, Hits, Line,
        LineCursor, Lines, ListLines, ListTranscripts, MAX_LINE, MAX_TITLE, RenameTranscript,
        SearchCursor, SearchTranscripts, Summary, Transcript, TranscriptDetail, TranscriptStatus,
    },
};
use aulora_crypto::{Context, scope};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};
use std::time::{Duration, SystemTime};

/// Transcripts in one answer, and lines.
pub(super) const PAGE: i64 = 50;
const LINES: i64 = 100;
const EXPORTED: i64 = 500;
/// Lines that one search opens before it answers.
const SEARCHED: i64 = 2_000;
const MAX_HITS: usize = 50;
const MAX_SEARCH: usize = 100;
/// Transcripts that one run deletes, each with all its lines.
const PURGED: i64 = 20;

fn title_context(transcript: &Id) -> Context {
    Context::new(scope::TRANSCRIPT_TITLE).record(transcript.as_str())
}

pub(super) fn seal_title(state: &State, transcript: &Id, title: &str) -> Result<String> {
    let sealed = state.keys().seal_string(&title_context(transcript), title);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// The transcript is still there without its title.
fn title(state: &State, row: &Row) -> Option<String> {
    let opened = state
        .keys()
        .open_string(&title_context(&row.id), row.title.as_deref()?);
    opened.ok()
}

/// What a member sees of a transcript.
pub(super) fn show(state: &State, reader: Reader, user: &Id, row: &Row) -> Transcript {
    Transcript {
        id: row.id.clone(),
        call: row.call.clone(),
        channel: row.channel.clone(),
        meeting: row.meeting.clone(),
        started_by: row.started_by.clone(),
        started_at: row.started_at,
        ended_at: row.ended_at,
        status: row.status,
        title: title(state, row),
        lines: row.lines,
        summary: row.summary_status,
        expires_at: row.expires_at,
        can_edit: reader.edits(user, &row.started_by),
    }
}

/// The newest first, after a place in the list.
pub(super) async fn newest(
    db: &mut PgConnection,
    before: Option<(i64, &Id)>,
    limit: i64,
) -> Result<Vec<Row>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "{ROW} WHERE $1::bigint IS NULL OR (t.started_at, t.id) < ($1, $2)
         ORDER BY t.started_at DESC, t.id DESC LIMIT $3"
    )))
    .bind(before.map(|(at, _)| at))
    .bind(before.map(|(_, id)| id.as_str()))
    .bind(limit)
    .fetch_all(db)
    .await?;
    rows.iter().map(row).collect()
}

pub(super) async fn named(db: &mut PgConnection, ids: &[Id]) -> Result<Vec<Row>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let rows = sqlx::query(AssertSqlSafe(format!("{ROW} WHERE t.id = ANY($1)")))
        .bind(ids)
        .fetch_all(db)
        .await?;
    rows.iter().map(row).collect()
}

/// An opened line and its place.
pub(super) struct Stored {
    pub line: Line,
    pub cursor: LineCursor,
}

const LINE: &str = "SELECT l.id, l.speaker, l.name, l.text, l.start_ms, l.end_ms, l.confidence,
    l.language, l.edited_at IS NOT NULL AS edited, l.place FROM transcript_lines l";

fn line(state: &State, raw: &PgRow) -> Result<Stored> {
    let id = stored_id(raw.try_get("id")?)?;
    let start_ms = raw.try_get("start_ms")?;
    Ok(Stored {
        cursor: LineCursor {
            start_ms,
            place: raw.try_get("place")?,
        },
        line: Line {
            speaker: raw.try_get("speaker")?,
            name: ingest::open(state, &id, raw.try_get("name")?),
            text: ingest::open(state, &id, raw.try_get("text")?),
            start_ms,
            end_ms: raw.try_get("end_ms")?,
            confidence: raw.try_get("confidence")?,
            language: raw.try_get("language")?,
            edited: raw.try_get("edited")?,
            id,
        },
    })
}

/// Lines in the order in which they were said.
pub(super) async fn lines(
    state: &State,
    db: &mut PgConnection,
    transcript: &Id,
    after: Option<LineCursor>,
    limit: i64,
) -> Result<Vec<Stored>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "{LINE} WHERE l.transcript_id = $1
         AND ($2::bigint IS NULL OR (l.start_ms, l.place) > ($2, $3))
         ORDER BY l.start_ms, l.place LIMIT $4"
    )))
    .bind(transcript.as_str())
    .bind(after.map(|after| after.start_ms))
    .bind(after.map(|after| after.place))
    .bind(limit)
    .fetch_all(db)
    .await?;
    rows.iter().map(|raw| line(state, raw)).collect()
}

/// The last lines, in order.
pub(super) async fn last_lines(
    state: &State,
    db: &mut PgConnection,
    transcript: &Id,
    limit: i64,
) -> Result<Vec<Line>> {
    let rows = sqlx::query(AssertSqlSafe(format!(
        "{LINE} WHERE l.transcript_id = $1 ORDER BY l.start_ms DESC, l.place DESC LIMIT $2"
    )))
    .bind(transcript.as_str())
    .bind(limit)
    .fetch_all(db)
    .await?;
    let lines = rows.iter().rev().map(|raw| Ok(line(state, raw)?.line));
    lines.collect()
}

pub(super) async fn named_lines(
    state: &State,
    db: &mut PgConnection,
    ids: &[Id],
) -> Result<Vec<Line>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    let rows = sqlx::query(AssertSqlSafe(format!("{LINE} WHERE l.id = ANY($1)")))
        .bind(ids)
        .fetch_all(db)
        .await?;
    let lines = rows.iter().map(|raw| Ok(line(state, raw)?.line));
    lines.collect()
}

/// The place after a full page. A shorter one was the last.
fn next(page: &[Stored], limit: i64) -> Option<LineCursor> {
    page.last()
        .filter(|_| page.len() as i64 == limit)
        .map(|last| last.cursor)
}

impl Answer for ListTranscripts {
    async fn run(self, view: &mut View) -> Result<Vec<Transcript>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let before = self.before.as_ref();
        let before = before.map(|cursor| (cursor.started_at, &cursor.transcript));
        let rows = newest(db, before, PAGE).await?;
        Ok(rows
            .iter()
            .map(|row| show(&state, reader, &user, row))
            .collect())
    }
}

impl Answer for GetTranscript {
    async fn run(self, view: &mut View) -> Result<TranscriptDetail> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let found = session::find(db, &self.transcript).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let raw = sqlx::query(
            "SELECT summary_model, summary_at, summary_edited_at, summary_error FROM transcripts
             WHERE id = $1",
        )
        .bind(found.id.as_str())
        .fetch_one(&mut *db)
        .await?;
        let config = settings::load(db).await?;
        let goes_to = super::endpoint::host(&config.base_url).filter(|_| config.has_key());
        Ok(TranscriptDetail {
            transcript: show(&state, reader, &user, &found),
            summary: summary::load(&state, db, &found.id).await?,
            summary_model: raw.try_get("summary_model")?,
            summary_at: raw.try_get("summary_at")?,
            summary_edited_at: raw.try_get("summary_edited_at")?,
            summary_error: raw.try_get("summary_error")?,
            summaries_go_to: goes_to,
        })
    }
}

impl Answer for ListLines {
    async fn run(self, view: &mut View) -> Result<Lines> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        reader(db, &user, now).await?;
        let found = session::find(db, &self.transcript).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let page = lines(&state, db, &found.id, self.after, LINES).await?;
        Ok(Lines {
            next: next(&page, LINES),
            lines: page.into_iter().map(|stored| stored.line).collect(),
        })
    }
}

impl Answer for SearchTranscripts {
    async fn run(self, view: &mut View) -> Result<Hits> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let wanted = self.text.trim().to_lowercase();
        if wanted.is_empty() || wanted.chars().count() > MAX_SEARCH {
            return Err(Error::invalid(format!(
                "Search for 1 to {MAX_SEARCH} characters."
            )));
        }
        let mut hits = Vec::new();
        let mut budget = SEARCHED;
        let mut place = self.after;
        loop {
            // The rest of the transcript that the last answer stopped in, or else
            // the next older one.
            let inside = place.as_ref().and_then(|place| place.after);
            let current = match (&place, inside) {
                (Some(place), Some(_)) => session::find(db, &place.transcript).await?,
                _ => None,
            };
            let (row, mut after) = match current {
                Some(row) => (row, inside),
                None => {
                    let before = place
                        .as_ref()
                        .map(|place| (place.started_at, &place.transcript));
                    match newest(db, before, 1).await?.pop() {
                        Some(row) => (row, None),
                        None => return Ok(Hits { hits, next: None }),
                    }
                }
            };
            let at = |after| SearchCursor {
                started_at: row.started_at,
                transcript: row.id.clone(),
                after,
            };
            // Opening an empty one isn't free either.
            budget -= 10;
            loop {
                let limit = budget.clamp(1, EXPORTED);
                let page = lines(&state, db, &row.id, after, limit).await?;
                budget -= page.len() as i64;
                let more = next(&page, limit);
                for Stored { line, cursor } in page {
                    if !line.text.to_lowercase().contains(&wanted) {
                        continue;
                    }
                    let transcript = show(&state, reader, &user, &row);
                    hits.push(Hit { transcript, line });
                    if hits.len() == MAX_HITS {
                        let next = Some(at(Some(cursor)));
                        return Ok(Hits { hits, next });
                    }
                }
                after = more;
                if more.is_none() || budget <= 0 {
                    break;
                }
            }
            if budget <= 0 {
                let next = Some(at(after));
                return Ok(Hits { hits, next });
            }
            place = Some(at(None));
        }
    }
}

/// Text that Markdown shows as it is.
fn plain(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in one_line(text).chars() {
        if "\\`*_[]<>#|~!".contains(c) {
            result.push('\\');
        }
        result.push(c);
    }
    result
}

fn head(transcript: &Transcript, summary: Option<&Summary>) -> String {
    let title = transcript.title.as_deref().unwrap_or("Transcript");
    let millis = u64::try_from(transcript.started_at).unwrap_or_default();
    let started = SystemTime::UNIX_EPOCH + Duration::from_millis(millis);
    let mut text = format!(
        "# {}\n\n{}\n",
        plain(title),
        httpdate::fmt_http_date(started)
    );
    if let Some(summary) = summary {
        if !summary.overview.is_empty() {
            let overview: Vec<String> = summary.overview.lines().map(plain).collect();
            text += &format!("\n## Summary\n\n{}\n", overview.join("\n"));
        }
        let actions = summary.action_items.iter().map(|item| match &item.owner {
            Some(owner) => format!("{owner}: {}", item.text),
            None => item.text.clone(),
        });
        let highlights = summary.speaker_highlights.iter();
        let highlights = highlights.map(|item| format!("{}: {}", item.speaker, item.text));
        for (name, items) in [
            ("Key points", summary.key_points.clone()),
            ("Decisions", summary.decisions.clone()),
            ("Action items", actions.collect()),
            ("Highlights", highlights.collect()),
        ] {
            if !items.is_empty() {
                text += &format!("\n## {name}\n\n");
                for item in items {
                    text += &format!("- {}\n", plain(&item));
                }
            }
        }
    }
    text + "\n## Transcript\n\n"
}

impl Answer for ExportTranscript {
    async fn run(self, view: &mut View) -> Result<Export> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let reader = reader(db, &user, now).await?;
        let found = session::find(db, &self.transcript).await?;
        let found = found.ok_or_else(Error::not_found)?;
        let mut text = String::new();
        if self.after.is_none() {
            let summary = summary::load(&state, db, &found.id).await?;
            text = head(&show(&state, reader, &user, &found), summary.as_ref());
        }
        let page = lines(&state, db, &found.id, self.after, EXPORTED).await?;
        for Stored { line, .. } in &page {
            let (at, name) = (summary::clock(line.start_ms), plain(&line.name));
            text += &format!("**{at} {name}:** {}\n\n", plain(&line.text));
        }
        let next = next(&page, EXPORTED);
        Ok(Export { text, next })
    }
}

/// A transcript that the caller may correct, locked.
pub(super) async fn editable(ctx: &mut Ctx, transcript: &Id) -> Result<Row> {
    let reader = writer(ctx).await?;
    let (user, now) = (ctx.user()?, ctx.now);
    let found = session::lock(ctx.db(), transcript).await?;
    let found = found.ok_or_else(Error::not_found)?;
    if !reader.edits(&user, &found.started_by) {
        return Err(Error::denied());
    }
    limit::take(ctx.db(), now, &format!("transcripts.edit:{user}"), 60, 60).await?;
    Ok(found)
}

impl Handle for RenameTranscript {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let found = editable(ctx, &self.transcript).await?;
        let title = one_line(&self.title);
        if title.chars().count() > MAX_TITLE {
            return Err(Error::invalid(format!(
                "The title can have at most {MAX_TITLE} characters."
            )));
        }
        let now = self::title(&ctx.state, &found).unwrap_or_default();
        check_text(self.before.as_deref(), &now, &title)?;
        let sealed = match title.is_empty() {
            true => None,
            false => Some(seal_title(&ctx.state, &found.id, &title)?),
        };
        sqlx::query(
            "UPDATE transcripts SET title = $2,
                title_by = CASE WHEN $2::text IS NOT NULL THEN 'user' END WHERE id = $1",
        )
        .bind(found.id.as_str())
        .bind(sealed)
        .execute(ctx.db())
        .await?;
        changed(ctx, &found.id);
        access::audit(ctx, "transcription.rename", Some(&found.id), json!({})).await
    }
}

impl Handle for EditLine {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        // Before anything is said about the line.
        writer(ctx).await?;
        let transcript: Option<String> =
            sqlx::query_scalar("SELECT transcript_id FROM transcript_lines WHERE id = $1")
                .bind(self.line.as_str())
                .fetch_optional(ctx.db())
                .await?;
        let transcript = stored_id(transcript.ok_or_else(Error::not_found)?)?;
        let found = editable(ctx, &transcript).await?;
        let (user, now) = (ctx.user()?, ctx.now);
        let text = self.text.trim();
        if text.is_empty() || text.chars().count() > MAX_LINE {
            return Err(Error::invalid(format!(
                "A line has 1 to {MAX_LINE} characters."
            )));
        }
        if let Some(before) = &self.before {
            // The transcript is locked, so nobody else corrects it meanwhile.
            let sealed: Option<String> =
                sqlx::query_scalar("SELECT text FROM transcript_lines WHERE id = $1")
                    .bind(self.line.as_str())
                    .fetch_optional(ctx.db())
                    .await?;
            let sealed = sealed.ok_or_else(Error::not_found)?;
            let now = ingest::open(&ctx.state, &self.line, &sealed);
            check_text(Some(before), &now, text)?;
        }
        let context = ingest::context(&self.line);
        let sealed = ctx.state.keys().seal_string(&context, text);
        sqlx::query(
            "UPDATE transcript_lines SET text = $2, edited_at = $3, edited_by = $4 WHERE id = $1",
        )
        .bind(self.line.as_str())
        .bind(sealed.map_err(anyhow::Error::from)?)
        .bind(now)
        .bind(user.as_str())
        .execute(ctx.db())
        .await?;
        ctx.emit(
            format!("transcript:{}", found.id),
            "line",
            json!({"id": self.line}),
        );
        let about = json!({"transcript": found.id});
        access::audit(ctx, "transcription.editSegment", Some(&self.line), about).await
    }
}

async fn delete(ctx: &mut Ctx, transcript: &Id) -> Result<()> {
    // With its speakers and lines.
    sqlx::query("DELETE FROM transcripts WHERE id = $1")
        .bind(transcript.as_str())
        .execute(ctx.db())
        .await?;
    changed(ctx, transcript);
    Ok(())
}

impl Handle for DeleteTranscript {
    /// Works with the addon switched off too, so that nothing has to stay.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        settings::manage(ctx).await?;
        let Some(found) = session::lock(ctx.db(), &self.transcript).await? else {
            return Ok(());
        };
        if found.status == TranscriptStatus::Active {
            return Err(Error::conflict("Stop the transcript first."));
        }
        delete(ctx, &found.id).await?;
        access::audit(ctx, "transcription.delete", Some(&found.id), json!({})).await
    }
}

/// Deletes what has been kept for long enough. What is left waits for the next run.
pub(super) async fn purge(state: &State) -> Result<()> {
    let due: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM transcripts WHERE expires_at <= $1 AND status = 'ended'
         ORDER BY expires_at LIMIT $2",
    )
    .bind(state.now())
    .bind(PURGED)
    .fetch_all(state.pool())
    .await?;
    for id in due {
        let mut ctx = Ctx::begin(state, None).await?;
        delete(&mut ctx, &stored_id(id)?).await?;
        ctx.commit().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_said_is_not_markup() {
        assert_eq!(plain("# a\n[b](c) <d>"), "\\# a \\[b\\](c) \\<d\\>");
        assert_eq!(plain("2 * 3 = 6"), "2 \\* 3 = 6");
    }
}
