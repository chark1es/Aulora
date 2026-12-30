//! Meetings, guests and transcripts: what is planned about a call, who may come
//! without an account, and what is written down. The README has the rules and what
//! other features can use.
mod door;
mod gate;
mod guests;
mod import;
mod plan;
mod store;
mod stream;
mod transcripts;
mod turn;
mod watch;

pub(crate) use guests::end_guests_of;
pub(crate) use plan::{copies_ended, without_note};
pub(crate) use stream::seen;
pub use transcripts::{TranscriberHealth, transcriber_health};
pub(crate) use transcripts::{ask_transcriber, summary_problem};
pub(crate) use watch::WatchEntry;
pub use watch::{MeetingCopy, MeetingInfo, MeetingMoment, MeetingWatch};

use crate::{Cleanup, Ctx, Module, Result, stored_id};
use aulora_api::{Id, meetings as api};
use aulora_crypto::scope;
use serde_json::json;

/// The stream of every meeting, and of who waits.
const STREAM: &str = "meetings";

pub fn module() -> Module {
    let module = Module::new()
        .migration(
            800,
            "meetings",
            include_str!("../../migrations/0800_meetings.sql"),
        )
        .migration(
            801,
            "transcripts",
            include_str!("../../migrations/0801_transcripts.sql"),
        )
        .migration(
            802,
            "guest codecs",
            include_str!("../../migrations/0802_guest_codecs.sql"),
        )
        .migration(
            803,
            "transcript silences",
            include_str!("../../migrations/0803_transcript_silences.sql"),
        )
        .migration(
            804,
            "guests put out",
            include_str!("../../migrations/0804_guests_put_out.sql"),
        )
        .migration(
            1010,
            "meeting notes",
            include_str!("../../migrations/1010_meeting_notes.sql"),
        )
        .sealed("meetings", "title", scope::SCHEDULED_CALL, "id")
        .sealed("meetings", "description", scope::SCHEDULED_CALL, "id")
        .sealed("guests", "name", scope::GUEST_IDENTITY, "id")
        .sealed("guests", "affiliation", scope::GUEST_IDENTITY, "id")
        .sealed("transcripts", "title", scope::TRANSCRIPT_TITLE, "id")
        .sealed("transcripts", "summary", scope::TRANSCRIPT_SUMMARY, "id")
        .sealed("transcript_lines", "name", scope::TRANSCRIPT_SEGMENT, "id")
        .sealed("transcript_lines", "text", scope::TRANSCRIPT_SEGMENT, "id")
        .sealed("transcription", "api_key", scope::TRANSCRIPT_CONFIG, "id")
        .watch_calls::<gate::Gate>()
        .cleanup::<Endings>()
        .stream::<stream::Feed>()
        .job::<turn::Turn>()
        .job::<turn::Copies>()
        .job::<turn::Sweep>()
        .command::<api::CreateMeeting>()
        .command::<api::UpdateMeeting>()
        .command::<api::LockMeeting>()
        .command::<api::CancelMeeting>()
        .command::<api::CopyMeeting>()
        .command::<api::NoteOfMeeting>()
        .command::<api::JoinMeeting>()
        .command::<api::AskToJoin>()
        .command::<api::StopAsking>()
        .command::<api::AdmitWaiting>()
        .command::<api::DeclineWaiting>()
        .command::<api::AdmitEarly>()
        .query::<api::ListMeetings>()
        .query::<api::GetMeeting>()
        .routes(guests::routes())
        .routes(transcripts::routes());
    import::importers(transcripts::add(guests::add(module)))
}

/// Text from outside on one line, without characters that change how the text
/// around it looks.
fn one_line(text: &str) -> String {
    let shown = |c: char| match c {
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
        '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}' => Some(' '),
        c if c.is_control() => Some(' '),
        c => Some(c),
    };
    let text: String = text.chars().filter_map(shown).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Joiners alone show nothing.
    match text
        .chars()
        .all(|c| matches!(c, ' ' | '\u{200c}' | '\u{200d}'))
    {
        true => String::new(),
        false => text,
    }
}

struct Endings;

impl Cleanup for Endings {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        let copies: Vec<String> = sqlx::query_scalar(
            "DELETE FROM meeting_copies WHERE user_id = $1 RETURNING meeting_id",
        )
        .bind(user.as_str())
        .fetch_all(ctx.db())
        .await?;
        for meeting in copies {
            watch::take_copy(ctx, &stored_id(meeting)?, Some(user)).await?;
        }
        let waited: Vec<String> = sqlx::query_scalar(
            "DELETE FROM meeting_waiting WHERE user_id = $1 RETURNING meeting_id",
        )
        .bind(user.as_str())
        .fetch_all(ctx.db())
        .await?;
        for meeting in waited {
            ctx.emit(STREAM, "waiting", json!({"meeting": meeting}));
        }
        let invited: Vec<String> = sqlx::query_scalar(
            "DELETE FROM meeting_people WHERE user_id = $1 RETURNING meeting_id",
        )
        .bind(user.as_str())
        .fetch_all(ctx.db())
        .await?;
        for meeting in invited {
            plan::changed(ctx, &stored_id(meeting)?);
        }
        Ok(())
    }

    /// Links that they made for guests. Nobody would answer for them, and they could wait at the
    /// door themselves.
    async fn left(ctx: &mut Ctx, user: &Id) -> Result<()> {
        let now = ctx.now;
        sqlx::query(
            "UPDATE guest_links SET revoked_at = $2 WHERE created_by = $1 AND revoked_at IS NULL",
        )
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        Ok(())
    }

    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        if user.is_none() {
            transcripts::check_addon(ctx).await?;
        }
        let live: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM meetings WHERE status IN ('scheduled', 'open'))",
        )
        .fetch_one(ctx.db())
        .await?;
        if live {
            // People may now see meetings that they didn't see before, and the
            // reverse.
            ctx.emit(STREAM, "meetings", json!({"user": user}));
            turn::Copies::check(ctx).await?;
        }
        guests::put_out_with(ctx, user, None).await?;
        guests::tell_again(ctx, user, None).await
    }
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn text_from_outside_stays_on_one_line_and_in_its_place() {
        assert_eq!(one_line("  Sam \n\t Smith  "), "Sam Smith");
        assert_eq!(one_line("a\u{202e}b\u{2066}c"), "abc");
        assert_eq!(one_line("a\u{200b}b"), "a b");
        assert_eq!(one_line("\u{feff}\u{0}"), "");
        assert_eq!(one_line("\u{200d}"), "");
        // Joined letters and emoji need this character.
        assert_eq!(one_line("a\u{200d}b"), "a\u{200d}b");
        assert_eq!(one_line("Zoë 山田"), "Zoë 山田");
    }
}
