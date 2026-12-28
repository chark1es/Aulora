//! What a failure means for something that has to get there in the end.
use aulora_api::{Code, Failure};
use serde::{Deserialize, Serialize};

/// The longest pause between two tries.
const LONGEST_MS: u64 = 60_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trouble {
    /// No answer, or a server that can't right now. The same request again, not before so
    /// many milliseconds if the server said how long.
    Later(Option<u64>),
    /// The person has to sign in first. Then the same request again.
    SignIn,
    /// Its epoch has ended, and nothing was done. The same request again in a new epoch.
    Epoch,
    /// The file or the upload is gone, or they may not use it any more.
    Gone,
    /// Somebody else was faster. What it was about has to be looked at again.
    Moved(String),
    /// It can't be done like this, and why. Sending it again doesn't help.
    Refused(String),
}

impl Trouble {
    /// `None` is a request that nobody answered.
    pub fn of(failure: Option<&Failure>) -> Self {
        let Some(failure) = failure else {
            return Self::Later(None);
        };
        let why = failure.message.clone();
        match failure.code {
            Code::Unavailable | Code::RateLimited => Self::Later(failure.retry_after_ms),
            Code::SignInRequired => Self::SignIn,
            Code::Expired => Self::Epoch,
            Code::NotFound => Self::Gone,
            Code::Conflict => Self::Moved(why),
            Code::Invalid | Code::Denied | Code::ConfirmRequired => Self::Refused(why),
        }
    }
}

/// When to try again after so many tries that failed, one after another.
pub fn again(tries: u32, said: Option<u64>, now: u64) -> u64 {
    let own = 1000u64.saturating_mul(1 << tries.saturating_sub(1).min(6));
    now + own.min(LONGEST_MS).max(said.unwrap_or(0))
}

#[cfg(test)]
pub(crate) fn failure(code: Code) -> Failure {
    Failure {
        code,
        message: "why".into(),
        retry_after_ms: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_grow_and_the_server_can_ask_for_more() {
        let pauses: Vec<u64> = (1..9).map(|tries| again(tries, None, 0)).collect();
        assert_eq!(
            pauses,
            [1000, 2000, 4000, 8000, 16_000, 32_000, 60_000, 60_000]
        );
        assert_eq!(again(1, Some(90_000), 5), 90_005);
        assert_eq!(again(3, Some(10), 5), 4005);
    }

    #[test]
    fn only_what_can_still_work_is_sent_again() {
        assert_eq!(Trouble::of(None), Trouble::Later(None));
        let of = |code| Trouble::of(Some(&failure(code)));
        assert_eq!(of(Code::Unavailable), Trouble::Later(None));
        assert_eq!(of(Code::NotFound), Trouble::Gone);
        assert_eq!(of(Code::Expired), Trouble::Epoch);
        assert_eq!(of(Code::Conflict), Trouble::Moved("why".into()));
        assert_eq!(of(Code::Denied), Trouble::Refused("why".into()));
    }
}
