//! Transcripts of calls: writing them, reading them, and their summaries.
//!
//! The server never gets the sound. Each client sends its own microphone to the
//! transcriber, which returns text. The stream `transcripts` has the newest
//! transcripts and how the service is. `transcript:<id>` has the newest lines of
//! one, also while the call goes on. Both need `ViewTranscripts`.
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Clients show the notice for this long before they send any sound to the transcriber,
/// so that people can opt out first. Whoever joins a call that is being transcribed
/// already isn't heard in the call either until then.
pub const NOTICE_MS: i64 = 3_000;
/// Where clients reach the transcriber, on the site's own address.
pub const SOCKET: &str = "/transcribe/ws";
/// The speech models that a server may ask for.
pub const MODELS: &[&str] = &["parakeet-tdt-0.6b-v3"];
pub const MAX_LINE: usize = 4_000;
pub const MAX_TITLE: usize = 120;
/// Items in each list of a summary, and their length.
pub const MAX_ITEMS: usize = 30;
pub const MAX_ITEM: usize = 600;
pub const MAX_OVERVIEW: usize = 2_400;
pub const DEFAULT_RETENTION_DAYS: i64 = 30;
pub const MAX_RETENTION_DAYS: i64 = 3_650;

pub mod path {
    /// [`ChangeTranscription`](super::ChangeTranscription) to nothing. Not a
    /// command, because the server keeps traces of those.
    pub const SETTINGS: &str = "/v2/transcription/settings";
    /// [`TestSummaries`](super::TestSummaries) to nothing, or why it fails.
    pub const TEST: &str = "/v2/transcription/test";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscriptStatus {
    Active,
    /// Stopped. The last words may still arrive.
    Ending,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SummaryStatus {
    None,
    Pending,
    Ready,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    pub id: Id,
    pub call: Id,
    pub channel: Option<Id>,
    pub meeting: Option<Id>,
    pub started_by: Id,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub status: TranscriptStatus,
    pub title: Option<String>,
    pub lines: i64,
    pub summary: SummaryStatus,
    /// When it is deleted. `None` keeps it.
    pub expires_at: Option<i64>,
    /// Whether the viewer may correct it.
    pub can_edit: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Summary {
    pub title: String,
    pub overview: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<ActionItem>,
    pub speaker_highlights: Vec<Highlight>,
    pub language: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionItem {
    pub text: String,
    #[serde(default)]
    pub owner: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    pub speaker: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptDetail {
    pub transcript: Transcript,
    /// Text of a machine about what people said. Show it as plain text.
    pub summary: Option<Summary>,
    pub summary_model: Option<String>,
    pub summary_at: Option<i64>,
    pub summary_edited_at: Option<i64>,
    pub summary_error: Option<String>,
    /// Whoever asks for a summary sends the transcript to this host. `None` if
    /// summaries aren't set up.
    pub summaries_go_to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub id: Id,
    /// `user:<id>` or `guest:<id>`.
    pub speaker: String,
    /// Their name when they said it.
    pub name: String,
    pub text: String,
    /// Since the start of the transcript.
    pub start_ms: i64,
    pub end_ms: i64,
    pub confidence: Option<f64>,
    pub language: Option<String>,
    pub edited: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineCursor {
    pub start_ms: i64,
    pub place: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lines {
    pub lines: Vec<Line>,
    pub next: Option<LineCursor>,
}

/// The snapshot of `transcript:<id>`. Its events are `line` ([`Line`]), which adds
/// or replaces one, and `transcript` ([`Transcript`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTranscript {
    pub transcript: Transcript,
    /// The newest ones, in order.
    pub lines: Vec<Line>,
}

/// The snapshot of `transcripts`. Its events are `transcript`
/// ([`TranscriptChange`]) and `service` ([`Service`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub transcripts: Vec<Transcript>,
    pub service: Service,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptChange {
    pub id: Id,
    pub transcript: Option<Transcript>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelStatus {
    NotInstalled,
    Downloading,
    Ready,
    Failed,
}

/// Whether transcripts can be made now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    /// The transcriber has reported in the last minutes.
    pub installed: bool,
    /// It has a model loaded.
    pub ready: bool,
    pub model: String,
    pub model_status: ModelStatus,
    /// In percent. `None` if nobody knows.
    pub progress: Option<i32>,
    pub error: Option<String>,
}

/// Opens the caller's own stream to the transcriber, once, within a minute. The
/// frames on [`SOCKET`] are those of 1.x.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTicket {
    pub token: String,
    pub expires_at: i64,
}

impl fmt::Debug for AudioTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioTicket")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub transcript: Transcript,
    pub line: Line,
}

/// Text is sealed, so the server opens and reads it for each search. One answer
/// covers a part of the library. Go on with `next` while there is one, also if
/// there were no hits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hits {
    pub hits: Vec<Hit>,
    pub next: Option<SearchCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchCursor {
    pub started_at: i64,
    pub transcript: Id,
    /// The place inside of that transcript.
    pub after: Option<LineCursor>,
}

/// A part of a Markdown file. Put the parts together until `next` is `None`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub text: String,
    pub next: Option<LineCursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Openrouter,
    /// Any service with the same requests.
    OpenaiCompatible,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionSettings {
    pub provider: Provider,
    pub base_url: String,
    /// Empty uses the provider's default.
    pub model: String,
    pub language: Option<String>,
    pub style: Option<String>,
    /// Zero keeps transcripts until someone deletes them.
    pub retention_days: i64,
    /// Why no summary can be sent to `base_url`. Show it beside the address.
    pub address_problem: Option<String>,
    /// The key itself never leaves the server again.
    pub has_key: bool,
    pub service: Service,
}

/// Needs `ManageTranscription`. Fields left out stay as they are.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ChangeTranscription {
    pub provider: Option<Provider>,
    pub base_url: Option<String>,
    /// Empty removes the key.
    pub key: Option<String>,
    pub model: Option<String>,
    pub language: Option<String>,
    pub style: Option<String>,
    pub retention_days: Option<i64>,
}

impl fmt::Debug for ChangeTranscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChangeTranscription")
    }
}

/// Tries the form before it is saved. What is left out comes from the settings.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct TestSummaries {
    pub provider: Option<Provider>,
    pub base_url: Option<String>,
    pub key: Option<String>,
    pub model: Option<String>,
}

impl fmt::Debug for TestSummaries {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TestSummaries")
    }
}

macro_rules! requests {
    ($kind:ident: $($(#[$note:meta])* $name:ident($wire:literal) -> $output:ty {
        $($(#[$field_note:meta])* $field:ident: $type:ty,)*
    })*) => {$(
        $(#[$note])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $($(#[$field_note])* pub $field: $type,)*
        }
        impl $kind for $name {
            const NAME: &'static str = $wire;
            type Output = $output;
        }
    )*};
}

requests! { Command:
    /// Needs `StartTranscription` and a seat in the call. Everyone in it is told.
    StartTranscript("transcripts.start") -> Id {
        call: Id,
    }
    /// For whoever started it, those with `ManageTranscription`, and those in the
    /// call with `StartTranscription`.
    StopTranscript("transcripts.stop") -> () {
        transcript: Id,
    }
    /// Keeps the caller's own voice out of it from now on, or lets it in again.
    OptOut("transcripts.opt_out") -> () {
        transcript: Id,
        out: bool,
    }
    /// An empty title lets the next summary choose one.
    RenameTranscript("transcripts.rename") -> () {
        transcript: Id,
        title: String,
        /// What it was called when the person changed that, or nothing. If somebody else has called
        /// it something else since, it is a [`Conflict`](crate::Code::Conflict).
        #[serde(default)]
        before: Option<String>,
    }
    /// `before` is the text that the person corrects. If somebody else has made another one of it
    /// since, it is a [`Conflict`](crate::Code::Conflict).
    EditLine("transcripts.edit_line") -> () {
        line: Id,
        text: String,
        #[serde(default)]
        before: Option<String>,
    }
    /// Keeps the title and the language of the summary that was there.
    EditSummary("transcripts.edit_summary") -> () {
        transcript: Id,
        summary: Summary,
        /// The one that the person corrected, as it came. If there is another one by now, it is a
        /// [`Conflict`](crate::Code::Conflict).
        #[serde(default)]
        before: Option<Summary>,
    }
    /// Sends the text to [`TranscriptDetail::summaries_go_to`]. The new summary takes the place of
    /// the one that is there.
    Summarize("transcripts.summarize") -> () {
        transcript: Id,
        /// [`TranscriptDetail::summary_edited_at`] of what the person saw when they decided. If
        /// somebody has corrected the summary since, it is a [`Conflict`](crate::Code::Conflict),
        /// so that nobody's correction is lost unseen.
        #[serde(default)]
        edited_at: Option<i64>,
    }
    /// Needs `ManageTranscription`.
    DeleteTranscript("transcripts.delete") -> () {
        transcript: Id,
    }
    /// Asks the transcriber to download one of [`MODELS`].
    InstallModel("transcripts.install_model") -> () {
        model: String,
    }
}

requests! { Query:
    /// Newest first. Continue after the last one.
    ListTranscripts("transcripts.list") -> Vec<Transcript> {
        #[serde(default)]
        before: Option<SearchCursor>,
    }
    GetTranscript("transcripts.get") -> TranscriptDetail {
        transcript: Id,
    }
    ListLines("transcripts.lines") -> Lines {
        transcript: Id,
        #[serde(default)]
        after: Option<LineCursor>,
    }
    /// Finds lines, whatever the case of their letters.
    SearchTranscripts("transcripts.search") -> Hits {
        text: String,
        #[serde(default)]
        after: Option<SearchCursor>,
    }
    ExportTranscript("transcripts.export") -> Export {
        transcript: Id,
        #[serde(default)]
        after: Option<LineCursor>,
    }
    /// For the caller's own voice. A query, because the server keeps the answers of
    /// commands.
    GetAudioTicket("transcripts.ticket") -> AudioTicket {
        transcript: Id,
    }
    /// For anyone who may start one.
    GetService("transcripts.service") -> Service {}
    /// Needs `ManageTranscription`.
    GetTranscriptionSettings("transcripts.settings") -> TranscriptionSettings {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_of_1x_can_be_read() {
        // Written by 1.x, which left fields out in its first releases.
        let old = r#"{"overview":"We met.","keyPoints":["a"],"decisions":[],
            "actionItems":[{"text":"b","owner":null}],"speakerHighlights":[],"language":"en"}"#;
        let summary: Summary = serde_json::from_str(old).unwrap();
        assert_eq!((summary.title.as_str(), summary.key_points.len()), ("", 1));
        assert_eq!(summary.action_items[0].owner, None);
    }

    #[test]
    fn nothing_secret_is_printed() {
        let ticket = AudioTicket {
            token: "hidden".into(),
            expires_at: 1,
        };
        let change = ChangeTranscription {
            key: Some("hidden".into()),
            ..ChangeTranscription::default()
        };
        let test = TestSummaries {
            key: Some("hidden".into()),
            ..TestSummaries::default()
        };
        let printed = format!("{ticket:?} {change:?} {test:?}");
        assert!(!printed.contains("hidden"));
    }
}
