//! Brings meetings, guest links and transcripts over from 1.x. By then every call
//! has ended, so nobody is at a door or in a lobby.
use super::transcripts::check_address;
use crate::{
    Module, Result,
    import::{Import, Ms, Old, Reference, Target, Whole},
};
use aulora_api::{
    access::EVERYONE,
    transcripts::{MAX_RETENTION_DAYS, MODELS},
};
use aulora_crypto::{Context, scope};
use serde::Deserialize;
use sqlx::PgConnection;
use std::collections::BTreeSet;

const FEATURE: &str = "meetings";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

pub(super) fn importers(module: Module) -> Module {
    module
        .import::<Meetings>()
        .import::<Links>()
        .import::<Settings>()
        .import::<Transcripts>()
        .import::<Lines>()
}

/// A digest as 1.x wrote it, in hexadecimal.
fn digest(text: &str) -> Option<Vec<u8>> {
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    let plain = text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
    plain.then(|| text.as_bytes().chunks(2).map(byte).collect())?
}

struct Meetings;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetingRow {
    title_ciphertext: String,
    description_ciphertext: Option<String>,
    starts_at: Ms,
    duration_minutes: Option<Whole>,
    open_lead_minutes: Whole,
    channel_id: Option<String>,
    #[serde(default)]
    invitee_user_ids: Vec<String>,
    #[serde(default)]
    invitee_role_ids: Vec<String>,
    invite_only: Option<bool>,
    created_by: String,
    status: String,
    call_id: Option<String>,
    created_at: Ms,
    updated_at: Ms,
    cancelled_at: Option<Ms>,
    ended_at: Option<Ms>,
}

/// What a meeting is, beside its texts and its list.
type StoredMeeting = (
    i64,
    Option<i64>,
    i64,
    Option<String>,
    bool,
    String,
    String,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
);

impl MeetingRow {
    fn stored(&self) -> StoredMeeting {
        (
            self.starts_at.0,
            self.duration_minutes
                .map(|minutes| i64::from(minutes.0))
                .filter(|minutes| *minutes > 0),
            i64::from(self.open_lead_minutes.0.max(0)),
            self.channel_id.clone(),
            // A room of its own was always for invited people only.
            self.channel_id.is_none() || self.invite_only == Some(true),
            self.created_by.clone(),
            self.status.clone(),
            self.created_at.0,
            self.updated_at.0,
            self.cancelled_at.map(|at| at.0),
            self.ended_at.map(|at| at.0),
        )
    }

    /// Whom it invites that still exists: people, and roles by their 2.0 names.
    async fn invited(&self, to: &mut Target) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
        if !self.stored().4 {
            return Ok(Default::default());
        }
        let people = to.people(&self.invitee_user_ids).await?;
        let names: Vec<&str> = self
            .invitee_role_ids
            .iter()
            .map(|name| match name.as_str() {
                "@everyone" => EVERYONE,
                name => name,
            })
            .collect();
        let roles: Vec<String> = sqlx::query_scalar("SELECT id FROM roles WHERE id = ANY($1)")
            .bind(names)
            .fetch_all(to.db())
            .await?;
        Ok((people.into_iter().collect(), roles.into_iter().collect()))
    }
}

fn meeting_context(id: &str) -> Context {
    Context::new(scope::SCHEDULED_CALL).record(id)
}

impl Import for Meetings {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "scheduledCalls";
    const AFTER: &'static [(&'static str, &'static str)] = &[("access", "roles")];
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("channelId", "access", "channels"),
        Reference::person("createdBy"),
    ];
    type Row = MeetingRow;

    async fn store(to: &mut Target, rows: Vec<Old<MeetingRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let context = meeting_context(&id);
            let title = to.sealed(&id, "the title", &context, row.title_ciphertext.clone())?;
            let description = match row.description_ciphertext.clone() {
                Some(text) => Some(to.sealed(&id, "the description", &context, text)?),
                None => None,
            };
            let (
                starts,
                duration,
                lead,
                channel,
                only,
                by,
                status,
                made,
                changed,
                cancelled,
                ended,
            ) = row.stored();
            // The call is over. Its ID still says which transcripts belong here.
            sqlx::query(
                "INSERT INTO meetings (id, title, description, starts_at, duration_minutes,
                    lead_minutes, channel_id, invite_only, created_by, status, created_at,
                    updated_at, cancelled_at, ended_at, call_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14,
                    (SELECT $15 WHERE NOT EXISTS (SELECT 1 FROM meetings WHERE call_id = $15)))",
            )
            .bind(&id)
            .bind(title)
            .bind(description)
            .bind(starts)
            .bind(duration)
            .bind(lead)
            .bind(channel)
            .bind(only)
            .bind(by)
            .bind(status)
            .bind(made)
            .bind(changed)
            .bind(cancelled)
            .bind(ended)
            .bind(&row.call_id)
            .execute(to.db())
            .await?;
            let (people, roles) = row.invited(to).await?;
            let named: BTreeSet<&String> = row.invitee_user_ids.iter().collect();
            if row.stored().4 && people.len() < named.len() {
                to.unresolved(&id, "someone who was invited is gone");
            }
            for (sql, ids) in [
                (
                    "INSERT INTO meeting_people SELECT $1, unnest($2::text[])",
                    people,
                ),
                (
                    "INSERT INTO meeting_roles SELECT $1, unnest($2::text[])",
                    roles,
                ),
            ] {
                sqlx::query(sql)
                    .bind(&id)
                    .bind(ids.into_iter().collect::<Vec<_>>())
                    .execute(to.db())
                    .await?;
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MeetingRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<StoredMeeting> = sqlx::query_as(
                "SELECT starts_at, duration_minutes, lead_minutes, channel_id, invite_only,
                    created_by, status, created_at, updated_at, cancelled_at, ended_at
                 FROM meetings WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            if stored != Some(row.stored()) {
                to.differs(&id, "the meeting isn't the same");
                continue;
            }
            let (title, description): (String, Option<String>) =
                sqlx::query_as("SELECT title, description FROM meetings WHERE id = $1")
                    .bind(&id)
                    .fetch_one(to.db())
                    .await?;
            let context = meeting_context(&id);
            let old = row.description_ciphertext.as_deref();
            if !to.same_sealed(&context, Some(&row.title_ciphertext), Some(&title))
                || !to.same_sealed(&context, old, description.as_deref())
            {
                to.differs(&id, "the meeting says something else");
            }
            let (people, roles) = row.invited(to).await?;
            let list = "SELECT user_id FROM meeting_people WHERE meeting_id = $1";
            let stored_people = names(to.db(), list, &id).await?;
            let list = "SELECT role_id FROM meeting_roles WHERE meeting_id = $1";
            let stored_roles = names(to.db(), list, &id).await?;
            if (stored_people, stored_roles) != (people, roles) {
                to.differs(&id, "others are invited");
            }
        }
        Ok(())
    }
}

async fn names(db: &mut PgConnection, sql: &'static str, id: &str) -> Result<BTreeSet<String>> {
    let names: Vec<String> = sqlx::query_scalar(sql).bind(id).fetch_all(db).await?;
    Ok(names.into_iter().collect())
}

/// Links that people have sent go on working, because 2.0 hashes their codes in
/// the same way.
struct Links;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinkRow {
    token_hash: String,
    channel_id: Option<String>,
    scheduled_call_id: Option<String>,
    created_by: String,
    created_at: Ms,
    expires_at: Ms,
    max_uses: Whole,
    uses: Whole,
    revoked_at: Option<Ms>,
    label: Option<String>,
    #[serde(default)]
    blocked_client_hashes: Vec<String>,
}

type StoredLink = (
    Vec<u8>,
    Option<String>,
    Option<String>,
    String,
    i64,
    i64,
    i32,
    i32,
    Option<i64>,
    Option<String>,
);

impl LinkRow {
    /// `None` without a digest or a place.
    fn stored(&self) -> Option<StoredLink> {
        let meeting = self.scheduled_call_id.clone();
        // A link to a meeting is only that, whatever channel it is in.
        let channel = match meeting {
            Some(_) => None,
            None => Some(self.channel_id.clone()?),
        };
        Some((
            digest(&self.token_hash)?,
            channel,
            meeting,
            self.created_by.clone(),
            self.created_at.0,
            self.expires_at.0,
            self.max_uses.0.max(1),
            self.uses.0.max(0),
            self.revoked_at.map(|at| at.0),
            self.label.clone(),
        ))
    }

    fn blocked(&self) -> BTreeSet<Vec<u8>> {
        let hashes = self.blocked_client_hashes.iter();
        hashes.filter_map(|hash| digest(hash)).collect()
    }
}

impl Import for Links {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "callGuestLinks";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("channelId", "access", "channels"),
        Reference::needs("scheduledCallId", FEATURE, "scheduledCalls"),
        Reference::person("createdBy"),
    ];
    type Row = LinkRow;

    async fn store(to: &mut Target, rows: Vec<Old<LinkRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let Some(link) = row.stored() else {
                to.reject(&id, "it has no digest, or leads nowhere");
                continue;
            };
            let (hash, channel, meeting, by, made, expires, max_uses, uses, revoked, label) = link;
            sqlx::query(
                "INSERT INTO guest_links (id, code_hash, channel_id, meeting_id, created_by,
                    created_at, expires_at, max_uses, uses, revoked_at, label)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
            )
            .bind(&id)
            .bind(hash)
            .bind(channel)
            .bind(meeting)
            .bind(by)
            .bind(made)
            .bind(expires)
            .bind(max_uses)
            .bind(uses)
            .bind(revoked)
            .bind(label)
            .execute(to.db())
            .await?;
            for client in row.blocked() {
                sqlx::query("INSERT INTO guest_blocks (link_id, client_hash) VALUES ($1, $2)")
                    .bind(&id)
                    .bind(client)
                    .execute(to.db())
                    .await?;
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<LinkRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<StoredLink> = sqlx::query_as(
                "SELECT code_hash, channel_id, meeting_id, created_by, created_at, expires_at,
                    max_uses, uses, revoked_at, label FROM guest_links WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            if stored.is_none() || stored != row.stored() {
                to.differs(&id, "the guest link isn't the same");
            }
            let blocked: Vec<Vec<u8>> =
                sqlx::query_scalar("SELECT client_hash FROM guest_blocks WHERE link_id = $1")
                    .bind(&id)
                    .fetch_all(to.db())
                    .await?;
            if blocked.into_iter().collect::<BTreeSet<_>>() != row.blocked() {
                to.differs(&id, "someone who was removed could come back");
            }
        }
        Ok(())
    }
}

struct Settings;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsRow {
    model_id: String,
    provider: String,
    base_url: String,
    api_key_ciphertext: Option<String>,
    model: String,
    summary_language: Option<String>,
    summary_style: Option<String>,
    retention_days: Whole,
    allow_private_endpoint: bool,
}

type StoredSettings = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
    String,
);

impl SettingsRow {
    fn stored(&self) -> StoredSettings {
        let some = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
        let known = MODELS.contains(&self.model_id.as_str());
        (
            self.provider.clone(),
            self.base_url.clone(),
            self.model.clone(),
            some(&self.summary_language),
            some(&self.summary_style),
            i64::from(self.retention_days.0).clamp(0, MAX_RETENTION_DAYS),
            match known {
                true => self.model_id.clone(),
                false => MODELS[0].into(),
            },
        )
    }
}

fn key_context(id: &str) -> Context {
    Context::new(scope::TRANSCRIPT_CONFIG).record(id)
}

impl Import for Settings {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "transcriptionConfig";
    type Row = SettingsRow;

    /// Whether the model is there has to be found out again: the transcriber of
    /// 2.0 says so when it starts.
    async fn store(to: &mut Target, rows: Vec<Old<SettingsRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let key = match row.api_key_ciphertext.clone() {
                Some(key) => Some(to.sealed(&id, "the key", &key_context(&id), key)?),
                None => None,
            };
            let (provider, url, model, language, style, days, speech) = row.stored();
            let done = sqlx::query(
                "UPDATE transcription SET id = $1, provider = $2, base_url = $3, api_key = $4,
                    model = $5, language = $6, style = $7, retention_days = $8,
                    speech_model = $9 WHERE id = 'transcription'",
            )
            .bind(&id)
            .bind(provider)
            .bind(url)
            .bind(key)
            .bind(model)
            .bind(language)
            .bind(style)
            .bind(days)
            .bind(speech)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "1.x used only the first settings");
            } else if row.api_key_ciphertext.is_some() {
                // A setting in the app was enough in 1.x to send summaries into the
                // own network. It isn't any more, and nobody should learn that from
                // summaries that fail.
                match check_address(&to.env(), &row.base_url) {
                    Err(problem) => {
                        to.noted(&id, format!("no summaries will be written: {problem}"))
                    }
                    Ok(route) if row.allow_private_endpoint && !route.is_listed() => to.noted(
                        &id,
                        "summaries were allowed to go into the own network. If the name of the \
                         service leads there, add it to SUMMARY_ALLOWED_HOSTS",
                    ),
                    Ok(_) => {}
                }
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<SettingsRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<StoredSettings> = sqlx::query_as(
                "SELECT provider, base_url, model, language, style, retention_days,
                    speech_model FROM transcription WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let key: Option<Option<String>> =
                sqlx::query_scalar("SELECT api_key FROM transcription WHERE id = $1")
                    .bind(&id)
                    .fetch_optional(to.db())
                    .await?;
            let (context, old) = (key_context(&id), row.api_key_ciphertext.as_deref());
            if stored != Some(row.stored())
                || !to.same_sealed(&context, old, key.flatten().as_deref())
            {
                to.differs(&id, "the settings of transcripts aren't the same");
            }
        }
        Ok(())
    }
}

struct Transcripts;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscriptRow {
    call_id: String,
    channel_id: Option<String>,
    started_by: String,
    started_at: Ms,
    ended_at: Option<Ms>,
    summary_status: String,
    summary_ciphertext: Option<String>,
    title_ciphertext: Option<String>,
    title_source: Option<String>,
    summary_edited_at: Option<Ms>,
    summary_edited_by: Option<String>,
    summary_model: Option<String>,
    summary_at: Option<Ms>,
    summary_error: Option<String>,
    retention_expires_at: Option<Ms>,
}

type StoredTranscript = (
    String,
    Option<String>,
    String,
    i64,
    i64,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<i64>,
);

impl TranscriptRow {
    /// One that was still running ended with the freeze, and is kept for as long
    /// as any other. A summary that was being written is asked for again.
    fn stored(&self, frozen_at: i64, days: i64) -> StoredTranscript {
        let ended_at = self.ended_at.map_or(frozen_at, |at| at.0);
        let expires_at = match (self.retention_expires_at, self.ended_at) {
            (Some(at), _) => Some(at.0),
            (None, None) if days > 0 => Some(ended_at + days * DAY_MS),
            (None, _) => None,
        };
        let summary = match (self.summary_status.as_str(), &self.summary_ciphertext) {
            ("error", _) => "failed",
            (_, Some(_)) => "ready",
            (_, None) => "none",
        };
        let title_by = self.title_ciphertext.as_ref().map(|_| {
            let by = self.title_source.as_deref();
            by.filter(|by| *by == "user")
                .unwrap_or("summary")
                .to_owned()
        });
        (
            self.call_id.clone(),
            self.channel_id.clone(),
            self.started_by.clone(),
            self.started_at.0,
            ended_at,
            summary.into(),
            title_by,
            self.summary_edited_at.map(|at| at.0),
            self.summary_model.clone().filter(|model| !model.is_empty()),
            self.summary_at.map(|at| at.0),
            self.summary_error.clone(),
            expires_at,
        )
    }
}

async fn retention_days(to: &mut Target) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT retention_days FROM transcription")
            .fetch_one(to.db())
            .await?,
    )
}

fn contexts(id: &str) -> (Context, Context) {
    (
        Context::new(scope::TRANSCRIPT_TITLE).record(id),
        Context::new(scope::TRANSCRIPT_SUMMARY).record(id),
    )
}

impl Import for Transcripts {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "transcriptionSessions";
    const AFTER: &'static [(&'static str, &'static str)] = &[
        (FEATURE, "scheduledCalls"),
        (FEATURE, "transcriptionConfig"),
    ];
    // Not the channel: a transcript outlives it, as in 1.x.
    const REFERENCES: &'static [Reference] = &[Reference::person("startedBy")];
    type Row = TranscriptRow;

    async fn store(to: &mut Target, rows: Vec<Old<TranscriptRow>>) -> Result<()> {
        let (frozen_at, days) = (to.manifest().freeze.frozen_at, retention_days(to).await?);
        for Old { id, row, .. } in rows {
            let (title_context, summary_context) = contexts(&id);
            let title = match row.title_ciphertext.clone() {
                Some(title) => Some(to.sealed(&id, "the title", &title_context, title)?),
                None => None,
            };
            let summary = match row.summary_ciphertext.clone() {
                Some(text) => Some(to.sealed(&id, "the summary", &summary_context, text)?),
                None => None,
            };
            let stored = row.stored(frozen_at, days);
            sqlx::query(
                "INSERT INTO transcripts (id, call_id, channel_id, started_by, started_at,
                    ended_at, summary_status, title_by, summary_edited_at, summary_model,
                    summary_at, summary_error, expires_at, summary_edited_by, title, summary,
                    status, meeting_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                    'ended', (SELECT id FROM meetings WHERE call_id = $2))",
            )
            .bind(&id)
            .bind(stored.0)
            .bind(stored.1)
            .bind(stored.2)
            .bind(stored.3)
            .bind(stored.4)
            .bind(stored.5)
            .bind(stored.6)
            .bind(stored.7)
            .bind(stored.8)
            .bind(stored.9)
            .bind(stored.10)
            .bind(stored.11)
            .bind(&row.summary_edited_by)
            .bind(title)
            .bind(summary)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<TranscriptRow>>) -> Result<()> {
        let (frozen_at, days) = (to.manifest().freeze.frozen_at, retention_days(to).await?);
        for Old { id, row, .. } in rows {
            let stored: Option<StoredTranscript> = sqlx::query_as(
                "SELECT call_id, channel_id, started_by, started_at, ended_at, summary_status,
                    title_by, summary_edited_at, summary_model, summary_at, summary_error,
                    expires_at FROM transcripts WHERE id = $1 AND status = 'ended'",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            if stored != Some(row.stored(frozen_at, days)) {
                to.differs(&id, "the transcript isn't the same");
                continue;
            }
            let (title, summary, by): (Option<String>, Option<String>, Option<String>) =
                sqlx::query_as(
                    "SELECT title, summary, summary_edited_by FROM transcripts WHERE id = $1",
                )
                .bind(&id)
                .fetch_one(to.db())
                .await?;
            let (title_context, summary_context) = contexts(&id);
            let (old_title, old_summary) = (
                row.title_ciphertext.as_deref(),
                row.summary_ciphertext.as_deref(),
            );
            if by != row.summary_edited_by
                || !to.same_sealed(&title_context, old_title, title.as_deref())
                || !to.same_sealed(&summary_context, old_summary, summary.as_deref())
            {
                to.differs(&id, "the transcript has another title or summary");
            }
        }
        Ok(())
    }
}

struct Lines;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LineRow {
    session_id: String,
    seq: Ms,
    speaker_key: String,
    speaker_name_ciphertext: String,
    text_ciphertext: String,
    start_ms: Ms,
    end_ms: Ms,
    confidence: Option<f64>,
    language: Option<String>,
    edited_at: Option<Ms>,
    edited_by: Option<String>,
}

type StoredLine = (
    String,
    i64,
    i64,
    String,
    i64,
    i64,
    Option<f64>,
    Option<String>,
    Option<i64>,
    Option<String>,
);

/// Lines that start together stand in the order in which 1.x stored them. Two of
/// the same millisecond need different places too, so the ID decides then, and a
/// second try of the import gives the same answer.
fn place(id: &str, created_at: i64) -> i64 {
    let mixed = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    created_at * 4096 + i64::from(mixed >> 20)
}

impl LineRow {
    fn stored(&self, id: &str, created_at: i64) -> StoredLine {
        let start_ms = self.start_ms.0.max(0);
        (
            self.session_id.clone(),
            place(id, created_at),
            self.seq.0,
            self.speaker_key.clone(),
            start_ms,
            self.end_ms.0.max(start_ms),
            self.confidence,
            self.language.clone(),
            self.edited_at.map(|at| at.0),
            self.edited_by.clone(),
        )
    }
}

fn line_context(id: &str) -> Context {
    Context::new(scope::TRANSCRIPT_SEGMENT).record(id)
}

impl Import for Lines {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "transcriptSegments";
    const REFERENCES: &'static [Reference] = &[Reference::needs(
        "sessionId",
        FEATURE,
        "transcriptionSessions",
    )];
    type Row = LineRow;

    async fn store(to: &mut Target, rows: Vec<Old<LineRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let context = line_context(&id);
            let stored = row.stored(&id, created_at);
            let name = row.speaker_name_ciphertext;
            let name = to.sealed(&id, "the speaker's name", &context, name)?;
            let text = to.sealed(&id, "the text", &context, row.text_ciphertext)?;
            sqlx::query(
                "INSERT INTO transcript_lines (id, transcript_id, place, seq, speaker, start_ms,
                    end_ms, confidence, language, edited_at, edited_by, name, text)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
            )
            .bind(&id)
            .bind(stored.0)
            .bind(stored.1)
            .bind(stored.2)
            .bind(stored.3)
            .bind(stored.4)
            .bind(stored.5)
            .bind(stored.6)
            .bind(stored.7)
            .bind(stored.8)
            .bind(stored.9)
            .bind(name)
            .bind(text)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    /// 1.x counted only now and then.
    async fn finish(to: &mut Target) -> Result<()> {
        sqlx::query(
            "UPDATE transcripts t SET lines = l.count FROM (SELECT transcript_id, count(*)
                FROM transcript_lines GROUP BY transcript_id) l WHERE l.transcript_id = t.id",
        )
        .execute(to.db())
        .await?;
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<LineRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<StoredLine> = sqlx::query_as(
                "SELECT transcript_id, place, seq, speaker, start_ms, end_ms, confidence, language,
                    edited_at, edited_by FROM transcript_lines WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            if stored != Some(row.stored(&id, created_at)) {
                to.differs(&id, "the line isn't the same");
                continue;
            }
            let (name, text): (String, String) =
                sqlx::query_as("SELECT name, text FROM transcript_lines WHERE id = $1")
                    .bind(&id)
                    .fetch_one(to.db())
                    .await?;
            let context = line_context(&id);
            if !to.same_sealed(&context, Some(&row.speaker_name_ciphertext), Some(&name))
                || !to.same_sealed(&context, Some(&row.text_ciphertext), Some(&text))
            {
                to.differs(&id, "the line says something else");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_is_64_hexadecimal_digits() {
        assert_eq!(digest(&"0f".repeat(32)), Some(vec![15; 32]));
        for bad in [
            "",
            "0f",
            &"0g".repeat(32),
            &"+f".repeat(32),
            &"é".repeat(32),
        ] {
            assert_eq!(digest(bad), None, "{bad}");
        }
    }

    #[test]
    fn places_follow_the_time_and_fit_into_a_float() {
        let now = 1_900_000_000_000;
        assert!(place("a", now) < place("b", now + 1));
        assert_ne!(place("a", now), place("b", now));
        assert!(place("z", now) < 1 << 53);
    }
}
