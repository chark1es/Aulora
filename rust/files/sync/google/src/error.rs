//! What Drive's errors mean to the engine ([Resolve errors][err]).
//!
//! [err]: https://developers.google.com/workspace/drive/api/guides/handle-errors

use aulora_drive_sync::DriveError;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
struct Body {
    #[serde(default)]
    error: Detail,
}

#[derive(Debug, Default, Deserialize)]
struct Detail {
    #[serde(default)]
    errors: Vec<Item>,
}

#[derive(Debug, Default, Deserialize)]
struct Item {
    #[serde(default)]
    reason: String,
    #[serde(default)]
    location: String,
}

/// Limits that pass by themselves (fact V, and the sharing limit beside them).
const LIMITS: [&str; 4] = [
    "userRateLimitExceeded",
    "rateLimitExceeded",
    "sharingRateLimitExceeded",
    "dailyLimitExceeded",
];

/// The grant does not reach the file at all, whatever is asked of it.
const NO_ACCESS: [&str; 4] = [
    "appNotAuthorizedToFile",
    "authError",
    "insufficientPermissions",
    "domainPolicy",
];

/// A status that is no success, with whatever body came with it. A 403 with no
/// reason that says otherwise is a refusal of this request, not lost access: the
/// engine asks for the file itself before it stops a link.
pub(crate) fn of(status: u16, body: &[u8], paged: bool) -> DriveError {
    let body: Body = serde_json::from_slice(body).unwrap_or_default();
    let has = |of: &[&str]| {
        body.error
            .errors
            .iter()
            .any(|e| of.contains(&e.reason.as_str()))
    };
    let token = |e: &Item| e.location == "pageToken";
    match status {
        400 if paged && body.error.errors.iter().any(token) => DriveError::PageExpired,
        401 => DriveError::Denied,
        403 if has(&LIMITS) => DriveError::RateLimited,
        403 if has(&NO_ACCESS) => DriveError::Denied,
        404 => DriveError::NotFound,
        408 => DriveError::Timeout,
        409 => DriveError::Exists,
        410 if paged => DriveError::PageExpired,
        410 => DriveError::NotFound,
        429 => DriveError::RateLimited,
        500..=599 => DriveError::Server,
        other => DriveError::Refused(other),
    }
}

/// A request that got no answer.
pub(crate) fn failed(error: &reqwest::Error) -> DriveError {
    if error.is_timeout() {
        DriveError::Timeout
    } else {
        DriveError::Transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(reason: &str) -> Vec<u8> {
        format!(
            r#"{{"error":{{"code":403,"message":"m","errors":[{{"domain":"global","reason":"{reason}","message":"m"}}]}}}}"#
        )
        .into_bytes()
    }

    #[test]
    fn a_limit_is_told_from_a_refusal_by_its_reason() {
        for reason in ["userRateLimitExceeded", "rateLimitExceeded"] {
            assert_eq!(of(403, &body(reason), false), DriveError::RateLimited);
        }
        assert_eq!(of(429, b"", false), DriveError::RateLimited);
        let refused = of(403, &body("downloadRestrictedForRevision"), false);
        assert_eq!(refused, DriveError::Refused(403));
        assert_eq!(of(403, b"<html>", false), DriveError::Refused(403));
        assert_eq!(
            of(403, &body("appNotAuthorizedToFile"), false),
            DriveError::Denied
        );
    }

    #[test]
    fn only_a_page_token_can_expire() {
        let expired = br#"{"error":{"errors":[{"reason":"invalid","location":"pageToken"}]}}"#;
        assert_eq!(of(400, expired, true), DriveError::PageExpired);
        assert_eq!(of(400, expired, false), DriveError::Refused(400));
        assert_eq!(of(400, &body("badRequest"), true), DriveError::Refused(400));
    }

    #[test]
    fn what_may_pass_is_retryable_and_nothing_else_is() {
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(of(status, b"", false).retryable(), "{status}");
        }
        for status in [400, 401, 403, 404, 409, 412, 416] {
            assert!(!of(status, b"", false).retryable(), "{status}");
        }
    }
}
