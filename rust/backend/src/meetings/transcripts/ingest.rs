//! What the transcriber heard. It numbers the lines of each voice, and starts
//! again at 1 when it restarts, so a line is new because of its time and not only
//! because of its number.
use super::{
    session::{self, GRACE_MS, Row},
    settings,
};
use crate::{Ctx, Error, Result, State, meetings::guests, stored_id};
use aulora_api::{
    Id,
    transcripts::{MAX_LINE, TranscriptStatus},
};
use aulora_crypto::{Context, scope};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;

const MAX_BATCH: usize = 50;
/// What a request may hold. More than [`MAX_LINE`] is cut.
const MAX_TEXT: usize = 8_000;
const MAX_LINES: i64 = 20_000;
const MAX_SPAN_MS: i64 = 120_000;
/// Two clocks don't agree exactly about when someone stopped.
const TOLERANCE_MS: i64 = 5_000;
/// Times beyond this aren't times.
const MAX_TIME: f64 = 1e12;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Batch {
    session_id: String,
    speaker_key: String,
    segments: Vec<Segment>,
}

/// Numbers can come with a fraction.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Segment {
    seq: f64,
    start_ms: f64,
    end_ms: f64,
    text: String,
    confidence: Option<f64>,
    language: Option<String>,
}

impl Batch {
    pub fn is_well_formed(&self) -> bool {
        let named = |text: &str, max: usize| (1..=max).contains(&text.len());
        let whole = |segment: &Segment| {
            segment.text.chars().count() <= MAX_TEXT
                && segment
                    .language
                    .as_ref()
                    .is_none_or(|language| language.len() <= 20)
        };
        named(&self.session_id, 64)
            && named(&self.speaker_key, 80)
            && (1..=MAX_BATCH).contains(&self.segments.len())
            && self.segments.iter().all(whole)
    }
}

/// A checked segment, in whole numbers.
struct Heard {
    seq: i64,
    start_ms: i64,
    end_ms: i64,
    text: String,
    confidence: Option<f64>,
    language: Option<String>,
}

/// In the order of their numbers, and with possible times.
fn check(segments: Vec<Segment>) -> Option<Vec<Heard>> {
    let mut heard: Vec<Heard> = Vec::with_capacity(segments.len());
    for segment in segments {
        let Segment {
            seq,
            start_ms,
            end_ms,
            ..
        } = segment;
        let times = [seq, start_ms, end_ms];
        if !times.iter().all(|time| (0.0..=MAX_TIME).contains(time)) {
            return None;
        }
        let next = Heard {
            seq: seq as i64,
            start_ms: start_ms as i64,
            end_ms: end_ms as i64,
            text: segment.text.trim().chars().take(MAX_LINE).collect(),
            confidence: segment.confidence,
            language: segment.language.filter(|language| !language.is_empty()),
        };
        let follows = heard.last().is_none_or(|last| last.seq < next.seq);
        let span = next.end_ms - next.start_ms;
        if !follows || !(0..=MAX_SPAN_MS).contains(&span) {
            return None;
        }
        heard.push(next);
    }
    Some(heard)
}

struct Speaker {
    last_seq: i64,
    last_start_ms: i64,
    left_at: Option<i64>,
    blocked: bool,
    /// When they kept their voice out, and until when.
    silences: Vec<(i64, Option<i64>)>,
}

async fn lock_speaker(
    db: &mut PgConnection,
    transcript: &Id,
    speaker: &str,
) -> Result<Option<Speaker>> {
    let found = sqlx::query_as::<_, (i64, i64, Option<i64>, bool)>(
        "SELECT last_seq, last_start_ms, left_at, blocked FROM transcript_speakers
         WHERE transcript_id = $1 AND speaker = $2 FOR UPDATE",
    )
    .bind(transcript.as_str())
    .bind(speaker)
    .fetch_optional(&mut *db)
    .await?;
    let Some((last_seq, last_start_ms, left_at, blocked)) = found else {
        return Ok(None);
    };
    let silences = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT from_at, until_at FROM transcript_silences
         WHERE transcript_id = $1 AND speaker = $2",
    )
    .bind(transcript.as_str())
    .bind(speaker)
    .fetch_all(db)
    .await?;
    Ok(Some(Speaker {
        last_seq,
        last_start_ms,
        left_at,
        blocked,
        silences,
    }))
}

/// How a batch relates to what is stored of the same voice.
#[derive(Debug, PartialEq, Eq)]
enum News {
    New,
    /// Stored already, and only the answer was lost.
    Repeated,
    /// It says again, or differently, what is stored.
    Conflict,
}

async fn compare(
    db: &mut PgConnection,
    transcript: &Id,
    speaking: &str,
    speaker: &Speaker,
    heard: &[Heard],
) -> Result<News> {
    let Some(first) = heard.first() else {
        return Ok(News::Conflict);
    };
    if first.seq > speaker.last_seq {
        return Ok(News::New);
    }
    let from = heard.iter().map(|line| line.start_ms).min().unwrap_or(0);
    let until = heard.iter().map(|line| line.end_ms).max().unwrap_or(0);
    // Where one ends and the next begins, nothing overlaps.
    let overlaps: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM transcript_lines WHERE transcript_id = $1 AND speaker = $2
            AND start_ms >= $3 - $5 AND start_ms < $4 AND end_ms > $3)",
    )
    .bind(transcript.as_str())
    .bind(speaking)
    .bind(from)
    .bind(until)
    .bind(MAX_SPAN_MS)
    .fetch_one(&mut *db)
    .await?;
    // The transcriber has restarted, and time has gone on.
    if first.start_ms > speaker.last_start_ms && !overlaps {
        return Ok(News::New);
    }
    let said: Vec<&Heard> = heard.iter().filter(|line| !line.text.is_empty()).collect();
    let column = |pick: fn(&Heard) -> i64| said.iter().map(|line| pick(line)).collect::<Vec<_>>();
    let seqs: Vec<i64> = heard.iter().map(|line| line.seq).collect();
    let (known, same): (bool, i64) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM transcript_lines WHERE transcript_id = $1 AND speaker = $2
                AND seq = ANY($3)),
            (SELECT count(*) FROM unnest($4::bigint[], $5::bigint[], $6::bigint[])
                AS b (seq, start_ms, end_ms) WHERE EXISTS (SELECT 1 FROM transcript_lines l
                WHERE l.transcript_id = $1 AND l.speaker = $2 AND l.seq = b.seq
                AND l.start_ms = b.start_ms AND l.end_ms = b.end_ms))",
    )
    .bind(transcript.as_str())
    .bind(speaking)
    .bind(seqs)
    .bind(column(|line| line.seq))
    .bind(column(|line| line.start_ms))
    .bind(column(|line| line.end_ms))
    .fetch_one(db)
    .await?;
    Ok(if !known && !overlaps {
        // Late, for example from a socket that another one has replaced.
        News::New
    } else if !said.is_empty() && same == said.len() as i64 {
        News::Repeated
    } else {
        News::Conflict
    })
}

/// The name that a voice gets in the transcript. It stays, whatever happens to
/// the account.
async fn name(state: &State, db: &mut PgConnection, speaking: &str) -> Result<String> {
    if let Some(guest) = speaking.strip_prefix("guest:") {
        let name = guests::name(state, db, &stored_id(guest.to_owned())?).await?;
        return Ok(name.unwrap_or_else(|| "Guest".into()));
    }
    let name: Option<String> = sqlx::query_scalar(
        "SELECT coalesce(nullif(trim(m.nickname), ''), nullif(trim(a.name), ''), 'Participant')
         FROM accounts a LEFT JOIN members m ON m.user_id = a.user_id WHERE a.user_id = $1",
    )
    .bind(speaking.strip_prefix("user:"))
    .fetch_optional(db)
    .await?;
    Ok(name.unwrap_or_else(|| "Participant".into()))
}

pub(super) fn context(line: &Id) -> Context {
    Context::new(scope::TRANSCRIPT_SEGMENT).record(line.as_str())
}

/// Whether this voice may still add something, and until when. `None` refuses.
async fn may_add(
    db: &mut PgConnection,
    transcript: &Row,
    speaking: &str,
    speaker: &Speaker,
    now: i64,
) -> Result<Option<Option<i64>>> {
    if speaker.blocked {
        return Ok(None);
    }
    match transcript.status {
        TranscriptStatus::Active => {
            if session::is_seated(db, &transcript.call, speaking).await? {
                return Ok(Some(None));
            }
            // Without a seat, only what they said before they left.
            let left = speaker.left_at.filter(|at| now <= at + GRACE_MS);
            Ok(left.map(Some))
        }
        TranscriptStatus::Ending => {
            if transcript.ends_at.is_none_or(|at| now > at) {
                return Ok(None);
            }
            let ended = transcript.ended_at.unwrap_or(now);
            Ok(Some(Some(
                speaker.left_at.map_or(ended, |at| at.min(ended)),
            )))
        }
        TranscriptStatus::Ended => Ok(None),
    }
}

/// Stores a batch and returns how many lines it had. `None` refuses it for good:
/// the same batch would be refused again.
pub(super) async fn store(state: &State, batch: Batch) -> Result<Option<usize>> {
    let Batch {
        session_id,
        speaker_key: speaking,
        segments,
    } = batch;
    let (Some(id), Some(mut heard)) = (Id::new(session_id), check(segments)) else {
        return Ok(None);
    };
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    if !settings::is_on(ctx.db()).await? {
        return Ok(None);
    }
    let Some(transcript) = session::lock(ctx.db(), &id).await? else {
        return Ok(None);
    };
    let Some(speaker) = lock_speaker(ctx.db(), &id, &speaking).await? else {
        return Ok(None);
    };
    let until = may_add(ctx.db(), &transcript, &speaking, &speaker, now).await?;
    let Some(until) = until else {
        return Ok(None);
    };
    let since = |at: i64| (at - transcript.started_at).max(0);
    if let Some(until) = until
        && heard
            .iter()
            .any(|line| line.start_ms > since(until) + TOLERANCE_MS)
    {
        return Ok(None);
    }
    // Whoever keeps their voice out must not be written down, even if their client goes on
    // sending. This comes before anything is compared, so that the same batch gets the same
    // answer when it comes again.
    heard.retain(|line| {
        !speaker.silences.iter().any(|(from, until)| {
            line.end_ms > since(*from) && until.is_none_or(|until| line.start_ms < since(until))
        })
    });
    if heard.is_empty() {
        return Ok(Some(0));
    }
    let said = heard.iter().filter(|line| !line.text.is_empty()).count();
    match compare(ctx.db(), &id, &speaking, &speaker, &heard).await? {
        News::New => {}
        News::Repeated => return Ok(Some(said)),
        News::Conflict => return Ok(None),
    }
    let last_seq = heard.iter().map(|line| line.seq).max().unwrap_or(0);
    let last_start = heard.iter().map(|line| line.start_ms).max().unwrap_or(0);
    let kept: Vec<Heard> = heard
        .into_iter()
        .filter(|line| !line.text.is_empty())
        .collect();
    let added = kept.len() as i64;
    if transcript.lines + added > MAX_LINES {
        return Ok(None);
    }
    let name = name(state, ctx.db(), &speaking).await?;
    let stream = format!("transcript:{id}");
    for line in kept {
        let place = ctx.new_id();
        let seal = |text: &str| {
            let sealed = state.keys().seal_string(&context(&place), text);
            sealed.map_err(anyhow::Error::from)
        };
        sqlx::query(
            "INSERT INTO transcript_lines (id, transcript_id, seq, speaker, name, text, start_ms,
                end_ms, confidence, language) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(place.as_str())
        .bind(id.as_str())
        .bind(line.seq)
        .bind(&speaking)
        .bind(seal(&name)?)
        .bind(seal(&line.text)?)
        .bind(line.start_ms)
        .bind(line.end_ms)
        .bind(line.confidence)
        .bind(line.language)
        .execute(ctx.db())
        .await?;
        ctx.emit(stream.as_str(), "line", json!({"id": place}));
    }
    sqlx::query(
        "UPDATE transcript_speakers SET last_seq = greatest(last_seq, $3),
            last_start_ms = greatest(last_start_ms, $4), lines = lines + $5
         WHERE transcript_id = $1 AND speaker = $2",
    )
    .bind(id.as_str())
    .bind(&speaking)
    .bind(last_seq)
    .bind(last_start)
    .bind(added)
    .execute(ctx.db())
    .await?;
    sqlx::query("UPDATE transcripts SET lines = lines + $2 WHERE id = $1")
        .bind(id.as_str())
        .bind(added)
        .execute(ctx.db())
        .await?;
    ctx.commit().await?;
    Ok(Some(added as usize))
}

/// What is wrong with a stored line that can't be opened is logged once, and the
/// others stay readable.
pub(super) fn open(state: &State, line: &Id, sealed: &str) -> String {
    match state.keys().open_string(&context(line), sealed) {
        Ok(text) => text,
        Err(e) => {
            let e =
                Error::Internal(anyhow::Error::from(e).context("a stored line can't be opened"));
            drop(e.into_failure());
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Option<Batch> {
        serde_json::from_str(json).ok()
    }

    fn segments(lines: &[(i64, i64, i64)]) -> Vec<Segment> {
        let segment = |&(seq, start, end): &(i64, i64, i64)| Segment {
            seq: seq as f64,
            start_ms: start as f64,
            end_ms: end as f64,
            text: " hello ".into(),
            confidence: None,
            language: None,
        };
        lines.iter().map(segment).collect()
    }

    #[test]
    fn a_request_of_1x_is_read_with_and_without_its_optional_fields() {
        let full = r#"{"sessionId":"s","speakerKey":"user:a","segments":[
            {"seq":1,"startMs":0,"endMs":1500.5,"text":"a","confidence":0.5,"language":"en"},
            {"seq":2,"startMs":2000,"endMs":2500,"text":"b","confidence":null,"language":null},
            {"seq":3,"startMs":3000,"endMs":3500,"text":"c"}]}"#;
        assert!(parse(full).unwrap().is_well_formed());
        for bad in [
            r#"{"sessionId":"s","speakerKey":"user:a","segments":[]}"#,
            r#"{"sessionId":"","speakerKey":"user:a","segments":[{"seq":1,"startMs":0,"endMs":1,"text":"a"}]}"#,
            r#"{"sessionId":"s","speakerKey":"","segments":[{"seq":1,"startMs":0,"endMs":1,"text":"a"}]}"#,
        ] {
            assert!(!parse(bad).unwrap().is_well_formed(), "{bad}");
        }
        for bad in [
            r#"{"sessionId":"s","speakerKey":"user:a"}"#,
            r#"{"sessionId":"s","speakerKey":"user:a","segments":[{"seq":"1","startMs":0,"endMs":1,"text":"a"}]}"#,
            r#"{"sessionId":"s","speakerKey":"user:a","segments":[{"seq":1,"startMs":0,"endMs":1}]}"#,
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn numbers_go_up_and_times_are_possible() {
        let heard = check(segments(&[(1, 0, 10), (3, 10, 20)])).unwrap();
        assert_eq!(heard[1].text, "hello");
        for bad in [
            &[(1, 0, 10), (1, 10, 20)][..],
            &[(2, 0, 10), (1, 10, 20)],
            &[(1, 10, 9)],
            &[(1, -1, 9)],
            &[(1, 0, MAX_SPAN_MS + 1)],
        ] {
            assert!(check(segments(bad)).is_none(), "{bad:?}");
        }
    }
}
