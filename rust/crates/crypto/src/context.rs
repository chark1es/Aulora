use std::borrow::Cow;

/// What a sealed value belongs to. Every part is authenticated, so a value
/// opens only under the context it was sealed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub(crate) scope: Cow<'static, str>,
    pub(crate) record: String,
    pub(crate) workspace: Cow<'static, str>,
}

impl Context {
    /// A context without a record, as 1.x used for channel names and similar.
    pub fn new(scope: impl Into<Cow<'static, str>>) -> Self {
        Self {
            scope: scope.into(),
            record: String::new(),
            workspace: Cow::Borrowed("default"),
        }
    }

    #[must_use]
    pub fn record(mut self, id: impl Into<String>) -> Self {
        self.record = id.into();
        self
    }

    /// Changes the key-derivation salt. 1.x always used `default`.
    #[must_use]
    pub fn workspace(mut self, id: impl Into<Cow<'static, str>>) -> Self {
        self.workspace = id.into();
        self
    }

    /// A message body. Bound to its original channel ID, not the message ID.
    pub fn message(channel: impl Into<String>) -> Self {
        Self::new(scope::MESSAGE).record(channel)
    }

    /// File bytes. Bound to the original upload ID (1.x `sealedStorageId`).
    pub fn file(upload: impl Into<String>) -> Self {
        Self::new(scope::FILE_BYTES).record(upload)
    }

    /// One member's private note about another. The length prefix keeps two
    /// pairs of IDs that contain `:` apart, and counts UTF-16 units as 1.x did.
    pub fn user_note(author: &str, target: &str) -> Self {
        let units = author.encode_utf16().count();
        Self::new(scope::USER_NOTE).record(format!("{units}:{author}:{target}"))
    }

    /// The thumbnail of an upload, bound to the upload ID plus `:thumb`.
    pub fn thumbnail(upload: &str) -> Self {
        Self::new(scope::FILE_BYTES).record(format!("{upload}:thumb"))
    }
}

/// Every scope that 1.x sealed under, with the ID it bound. A scope marked
/// "none" bound no record.
pub mod scope {
    /// Channel ID. Also used for webhook posts.
    pub const MESSAGE: &str = "message";
    /// Message ID.
    pub const REACTION: &str = "reaction";
    /// Original upload ID, or that ID plus `:thumb`.
    pub const FILE_BYTES: &str = "file.bytes";
    /// None.
    pub const FILE_NAME: &str = "file.name";
    /// None.
    pub const FILE_MIME: &str = "file.mime";
    /// None.
    pub const FILE_DIMENSIONS: &str = "file.dimensions";
    /// None.
    pub const FILE_BLURHASH: &str = "file.blurhash";
    /// None.
    pub const CHANNEL_NAME: &str = "channel.name";
    /// None.
    pub const CHANNEL_TOPIC: &str = "channel.topic";
    /// None.
    pub const MEMBER_BIO: &str = "member.bio";
    /// None.
    pub const PRESENCE_STATUS: &str = "presence.status";
    /// See [`super::Context::user_note`].
    pub const USER_NOTE: &str = "userNote";
    /// Note ID, for both title and body.
    pub const NOTE_PAGE: &str = "workspaceNote.page";
    /// Folder ID.
    pub const NOTE_FOLDER: &str = "workspaceNote.folder";
    /// Tag ID.
    pub const NOTE_TAG: &str = "workspaceNote.tag";
    /// Revision ID.
    pub const NOTE_REVISION: &str = "workspaceNote.revision";
    /// Board ID.
    pub const BOARD: &str = "kanban.board";
    /// Card ID.
    pub const BOARD_CARD: &str = "kanban.card";
    /// Comment ID.
    pub const BOARD_COMMENT: &str = "kanban.comment";
    /// Activity ID.
    pub const BOARD_ACTIVITY: &str = "kanban.activity";
    /// User ID.
    pub const BOARD_GITHUB_TOKEN: &str = "kanban.github";
    /// Scheduled call ID.
    pub const SCHEDULED_CALL: &str = "scheduledCall";
    /// Guest session ID.
    pub const GUEST_IDENTITY: &str = "callGuest.identity";
    /// Participant ID.
    pub const GUEST_PARTICIPANT: &str = "callGuest.participant";
    /// Segment ID.
    pub const TRANSCRIPT_SEGMENT: &str = "transcription.segment";
    /// Transcription session ID.
    pub const TRANSCRIPT_TITLE: &str = "transcription.title";
    /// Transcription session ID.
    pub const TRANSCRIPT_SUMMARY: &str = "transcription.summary";
    /// Configuration row ID.
    pub const TRANSCRIPT_CONFIG: &str = "transcription.config";
    /// Bot ID.
    pub const BOT_FILE: &str = "bot.file";
    /// Bot ID.
    pub const BOT_ENV: &str = "bot.env";
    /// Bot ID.
    pub const BOT_LOG: &str = "bot.log";
    /// `resend-api-key` or `smtp-password`.
    pub const EMAIL_SETTING: &str = "email-setting";
    /// License ID.
    pub const LICENSE_REPORT_KEY: &str = "license-report-key";
    /// Variable name.
    pub const ENV_OVERRIDE: &str = "env-override";
    /// Hash of the handoff code. Never imported.
    pub const NATIVE_HANDOFF: &str = "native-auth-handoff";
}
