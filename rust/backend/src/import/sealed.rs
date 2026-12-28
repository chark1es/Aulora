//! Where 1.x kept sealed values and what each is bound to. The check before an
//! import uses it to prove every key on real data.
use aulora_crypto::{Context, scope};
use serde_json::Value;

/// What an envelope is bound to besides its scope.
enum Bound {
    Nothing,
    /// The value of another field of the row.
    To(&'static str),
    /// A fixed name.
    Name(&'static str),
    /// Author and target of a private note.
    Pair(&'static str, &'static str),
}
use Bound::{Name, Nothing, Pair, To};

/// The bridge seals the arguments of the jobs that it holds.
const HELD_JOB: &str = "bridge.heldJob";
const ID: Bound = To("_id");

static SEALED: &[(&str, &str, &str, Bound)] = &[
    ("messages", "ciphertext", scope::MESSAGE, To("channelId")),
    (
        "reactions",
        "emojiCiphertext",
        scope::REACTION,
        To("messageId"),
    ),
    ("channels", "nameCiphertext", scope::CHANNEL_NAME, Nothing),
    ("channels", "topicCiphertext", scope::CHANNEL_TOPIC, Nothing),
    ("members", "bioCiphertext", scope::MEMBER_BIO, Nothing),
    ("files", "nameCiphertext", scope::FILE_NAME, Nothing),
    ("files", "mimeCiphertext", scope::FILE_MIME, Nothing),
    (
        "files",
        "dimensionsCiphertext",
        scope::FILE_DIMENSIONS,
        Nothing,
    ),
    ("files", "blurhashCiphertext", scope::FILE_BLURHASH, Nothing),
    (
        "presence",
        "customStatusCiphertext",
        scope::PRESENCE_STATUS,
        Nothing,
    ),
    (
        "userNotes",
        "bodyCiphertext",
        scope::USER_NOTE,
        Pair("authorId", "targetUserId"),
    ),
    ("notePages", "titleCiphertext", scope::NOTE_PAGE, ID),
    ("notePages", "bodyCiphertext", scope::NOTE_PAGE, ID),
    ("noteFolders", "nameCiphertext", scope::NOTE_FOLDER, ID),
    ("noteTags", "nameCiphertext", scope::NOTE_TAG, ID),
    (
        "noteRevisions",
        "beforeCiphertext",
        scope::NOTE_REVISION,
        ID,
    ),
    ("noteRevisions", "afterCiphertext", scope::NOTE_REVISION, ID),
    ("kanbanBoards", "contentCiphertext", scope::BOARD, ID),
    ("kanbanCards", "contentCiphertext", scope::BOARD_CARD, ID),
    ("kanbanComments", "bodyCiphertext", scope::BOARD_COMMENT, ID),
    (
        "kanbanActivity",
        "bodyCiphertext",
        scope::BOARD_ACTIVITY,
        ID,
    ),
    (
        "kanbanGithub",
        "tokenCiphertext",
        scope::BOARD_GITHUB_TOKEN,
        To("userId"),
    ),
    (
        "scheduledCalls",
        "titleCiphertext",
        scope::SCHEDULED_CALL,
        ID,
    ),
    (
        "scheduledCalls",
        "descriptionCiphertext",
        scope::SCHEDULED_CALL,
        ID,
    ),
    (
        "callGuestSessions",
        "displayNameCiphertext",
        scope::GUEST_IDENTITY,
        ID,
    ),
    (
        "callGuestSessions",
        "affiliationCiphertext",
        scope::GUEST_IDENTITY,
        ID,
    ),
    (
        "callParticipants",
        "guestNameCiphertext",
        scope::GUEST_PARTICIPANT,
        ID,
    ),
    (
        "transcriptSegments",
        "textCiphertext",
        scope::TRANSCRIPT_SEGMENT,
        ID,
    ),
    (
        "transcriptSegments",
        "speakerNameCiphertext",
        scope::TRANSCRIPT_SEGMENT,
        ID,
    ),
    (
        "transcriptionSessions",
        "titleCiphertext",
        scope::TRANSCRIPT_TITLE,
        ID,
    ),
    (
        "transcriptionSessions",
        "summaryCiphertext",
        scope::TRANSCRIPT_SUMMARY,
        ID,
    ),
    (
        "transcriptionConfig",
        "apiKeyCiphertext",
        scope::TRANSCRIPT_CONFIG,
        ID,
    ),
    (
        "botFiles",
        "contentCiphertext",
        scope::BOT_FILE,
        To("botId"),
    ),
    ("bots", "envCiphertext", scope::BOT_ENV, ID),
    ("botLogs", "textCiphertext", scope::BOT_LOG, To("botId")),
    (
        "botEvents",
        "emojiCiphertext",
        scope::REACTION,
        To("messageId"),
    ),
    (
        "emailSettings",
        "resendApiKeyCiphertext",
        scope::EMAIL_SETTING,
        Name("resend-api-key"),
    ),
    (
        "emailSettings",
        "smtpPasswordCiphertext",
        scope::EMAIL_SETTING,
        Name("smtp-password"),
    ),
    (
        "envOverrides",
        "valueCiphertext",
        scope::ENV_OVERRIDE,
        To("key"),
    ),
    (
        "licenseReportKeys",
        "ciphertext",
        scope::LICENSE_REPORT_KEY,
        To("licenseId"),
    ),
    ("bridgeHeldJobs", "argsCiphertext", HELD_JOB, To("jobId")),
];

fn context(scope: &'static str, bound: &Bound, row: &Value) -> Option<Context> {
    let field = |name: &str| row[name].as_str();
    let context = Context::new(scope);
    Some(match bound {
        Nothing => context,
        To(name) => context.record(field(name)?),
        Name(name) => context.record(*name),
        Pair(one, two) => Context::user_note(field(one)?, field(two)?),
    })
}

/// The sealed values of a row, with what each is bound to.
pub(super) fn sealed<'a>(
    table: &'a str,
    row: &'a Value,
) -> impl Iterator<Item = (Context, &'a str)> {
    SEALED
        .iter()
        .filter(move |(name, ..)| *name == table)
        .filter_map(move |(_, column, scope, bound)| {
            Some((context(scope, bound, row)?, row[*column].as_str()?))
        })
}

/// The key version that an envelope names.
pub(super) fn version(sealed: &str) -> Option<&str> {
    sealed.strip_prefix("aulora-sse-v1.")?.split('.').next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A new sealed column in 1.x must be listed, or its key can't be proven.
    #[test]
    fn every_sealed_column_of_the_1x_schema_is_known() {
        let schema = [
            include_str!("../../../../packages/convex/convex/schema.ts"),
            include_str!("../../../../packages/convex/convex/botSchema.ts"),
        ]
        .concat();
        let (mut table, mut found) = ("", 0);
        for line in schema.lines().map(str::trim) {
            if let Some((name, _)) = line.split_once(": defineTable(") {
                table = name;
            }
            let Some((column, _)) = line.split_once(": v.") else {
                continue;
            };
            // The one-time sign-in codes are left behind and long expired.
            let sealed = column.to_lowercase().ends_with("ciphertext");
            if sealed && table != "nativeAuthHandoffs" {
                found += 1;
                let known = SEALED.iter().any(|(t, c, ..)| (*t, *c) == (table, column));
                assert!(known, "{table}.{column}");
            }
        }
        assert!(found > 35, "{found}");
    }

    #[test]
    fn values_come_with_what_they_are_bound_to() {
        let row = json!({"_id": "m1", "channelId": "c1", "ciphertext": "aulora-sse-v1.2.a.b"});
        let found: Vec<_> = sealed("messages", &row).collect();
        assert_eq!(found, [(Context::message("c1"), "aulora-sse-v1.2.a.b")]);
        assert_eq!(version(found[0].1), Some("2"));
        assert_eq!(version("plain"), None);
        // Without the field that it's bound to, nothing could open it.
        assert_eq!(sealed("messages", &json!({"ciphertext": "x"})).count(), 0);
    }
}
