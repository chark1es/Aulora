//! What someone chooses for an invite, a timeout or a ban.

use aulora_api::access::normalize_code;

const MINUTE: i64 = 60 * 1000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// How long somebody can't take part, in milliseconds.
pub const TIMEOUTS: [(&str, i64); 8] = [
    ("A minute", MINUTE),
    ("5 minutes", 5 * MINUTE),
    ("15 minutes", 15 * MINUTE),
    ("An hour", HOUR),
    ("12 hours", 12 * HOUR),
    ("A day", DAY),
    ("A week", 7 * DAY),
    ("4 weeks", 28 * DAY),
];

/// The same for a ban. Nothing is for good.
pub const BANS: [(&str, Option<i64>); 8] = [
    ("For good", None),
    ("A minute", Some(MINUTE)),
    ("An hour", Some(HOUR)),
    ("A day", Some(DAY)),
    ("A week", Some(7 * DAY)),
    ("30 days", Some(30 * DAY)),
    ("90 days", Some(90 * DAY)),
    ("A year", Some(365 * DAY)),
];

/// In characters of JavaScript, as the server counts them.
pub const LONGEST_NOTE: usize = 80;
pub const MOST_USES: i32 = 100_000;

/// Why nobody can join with this code. It is one that someone thought up.
pub fn bad_code(code: &str) -> Option<&'static str> {
    let code = code.trim();
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let normal = normalize_code(code);
    if !code.bytes().all(allowed) || !normal.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return Some("Use only letters, digits, dashes and underscores in a code.");
    }
    let short = !(6..=32).contains(&normal.len());
    short.then_some("A code has 6 to 32 characters, not counting dashes.")
}

/// How many times an invite works, as someone types it. Nothing typed leaves it to the server:
/// once for a code, and as often as wanted for a link.
///
/// # Errors
///
/// Words for the person.
pub fn uses(text: &str) -> Result<Option<i32>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let count = text.parse().ok();
    let count = count.filter(|count| (0..=MOST_USES).contains(count));
    count
        .map(Some)
        .ok_or("Enter a number up to 100000, or 0 for no limit.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_checked_as_the_server_does() {
        for good in ["summer-26", " TRAIL_CREW ", "abcdef"] {
            assert_eq!(bad_code(good), None, "{good}");
        }
        for bad in ["", "abc", "a-b-c-d-e", "with space", "zoë-zoë", "------"] {
            assert!(bad_code(bad).is_some(), "{bad}");
        }
        assert!(bad_code(&"a".repeat(33)).is_some());
    }

    #[test]
    fn an_invite_works_as_often_as_someone_says() {
        assert_eq!(uses("  "), Ok(None));
        assert_eq!(uses("0"), Ok(Some(0)));
        assert_eq!(uses(" 25 "), Ok(Some(25)));
        for bad in ["-1", "100001", "some", "2.5"] {
            assert!(uses(bad).is_err(), "{bad}");
        }
    }
}
