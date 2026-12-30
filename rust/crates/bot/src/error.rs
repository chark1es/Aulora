use aulora_api::{Code, Failure};
use std::{fmt, time::Duration};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// How often something is tried again before its error is returned.
const TRIES: u32 = 3;
/// Whoever has to wait longer should decide that for themselves.
const LONGEST_WAIT: u64 = 30_000;

/// None of these contains the API token.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// A setting is missing or wrong.
    Config(String),
    /// The server doesn't take the API token. `invalid_token` means that it is
    /// wrong or was replaced, and `bot_disabled` that the bot is switched off.
    Token(String),
    /// The server says no, for example because of a missing permission.
    Refused(Failure),
    /// No answer, also after a few more tries.
    Unreachable(String),
    /// An answer that this version doesn't understand.
    Unexpected(String),
    /// Something of the program itself, see [`Error::other`].
    Other(String),
}

impl Error {
    /// For a handler that fails for a reason of its own.
    pub fn other(why: impl fmt::Display) -> Self {
        Self::Other(why.to_string())
    }

    /// Why the server said no, if it did.
    pub fn code(&self) -> Option<Code> {
        match self {
            Self::Refused(failure) => Some(failure.code),
            _ => None,
        }
    }

    /// Whether trying again is useless until somebody changes the settings.
    pub fn is_final(&self) -> bool {
        match self {
            Self::Config(_) => true,
            Self::Token(name) => name == "invalid_token",
            _ => false,
        }
    }

    pub(crate) fn refused(code: Code, message: &str) -> Self {
        Self::Refused(Failure {
            code,
            message: message.into(),
            retry_after_ms: None,
        })
    }

    /// How long to wait before the same request is sent again, or `None` if that
    /// can't help.
    fn pause(&self, tries: u32) -> Option<Duration> {
        if tries >= TRIES {
            return None;
        }
        // Not all bots of a server that comes back should ask at once.
        let growing = 250 * 2_u64.pow(tries) + rand::random_range(0..100);
        let wait = match self {
            Self::Unreachable(_) => growing,
            Self::Refused(failure) => match failure.code {
                Code::Unavailable => growing,
                Code::RateLimited => failure.retry_after_ms.unwrap_or(1_000).max(growing),
                _ => return None,
            },
            _ => return None,
        };
        (wait <= LONGEST_WAIT).then(|| Duration::from_millis(wait))
    }

    /// Waits before another try, or returns the error if there is none.
    pub(crate) async fn wait(self, tries: &mut u32) -> Result<()> {
        let Some(pause) = self.pause(*tries) else {
            return Err(self);
        };
        *tries += 1;
        tokio::time::sleep(pause).await;
        Ok(())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(what) | Self::Other(what) => f.write_str(what),
            Self::Token(name) => match name.as_str() {
                "invalid_token" => f.write_str("the API token is wrong or was replaced"),
                "bot_disabled" => f.write_str("the bot is switched off"),
                other => write!(f, "the server doesn't take the API token: {other}"),
            },
            Self::Refused(failure) => f.write_str(&failure.message),
            Self::Unreachable(why) => write!(f, "the server can't be reached: {why}"),
            Self::Unexpected(what) => write!(f, "the server's answer is unexpected: {what}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    /// With every cause: the error alone only says "error sending request".
    fn from(e: reqwest::Error) -> Self {
        let e = e.without_url();
        let mut why = e.to_string();
        let mut next = std::error::Error::source(&e);
        while let Some(cause) = next {
            why = format!("{why}: {cause}");
            next = cause.source();
        }
        Self::Unreachable(why)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Unexpected(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_get_better_is_tried_again() {
        let limited = |retry_after_ms| {
            Error::Refused(Failure {
                code: Code::RateLimited,
                message: String::new(),
                retry_after_ms,
            })
        };
        assert!(limited(None).pause(0) >= Some(Duration::from_secs(1)));
        assert!(limited(Some(5_000)).pause(0) >= Some(Duration::from_secs(5)));
        assert_eq!(limited(Some(60_000)).pause(0), None);
        let down = Error::Unreachable(String::new());
        assert!(down.pause(0).is_some() && down.pause(2) > down.pause(0));
        assert_eq!(down.pause(3), None);
        for error in [
            Error::refused(Code::Denied, ""),
            Error::refused(Code::Invalid, ""),
            Error::Token("invalid_token".into()),
            Error::Unexpected(String::new()),
        ] {
            assert_eq!(error.pause(0), None, "{error:?}");
        }
    }
}
