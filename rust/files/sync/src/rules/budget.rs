//! Retry budgets. A push draws 5 provider errors, 2 of them kept for what
//! follows the commit (R6). Every other job draws 5.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Everything before the final chunk.
    Before,
    /// Status queries and post-commit traversals.
    After,
    /// A job that is not a push.
    Job,
}

impl Phase {
    pub fn limit(self) -> i32 {
        match self {
            Self::Before => 3,
            Self::After => 2,
            Self::Job => 5,
        }
    }
}

/// Exponential from 1 s to 16 s with full jitter.
pub fn backoff_ms(used: i32, random: u128) -> i64 {
    let ceiling = 1000_i64 << used.clamp(0, 4);
    (random % (ceiling as u128 + 1)) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_never_draws_more_than_five() {
        assert_eq!(Phase::Before.limit() + Phase::After.limit(), 5);
    }

    #[test]
    fn backoff_is_jittered_and_capped() {
        for used in 0..8 {
            for random in [0, 1, u128::MAX, 15_999] {
                assert!((0..=16_000).contains(&backoff_ms(used, random)));
            }
        }
        assert_eq!(backoff_ms(0, 1000), 1000);
        assert_eq!(backoff_ms(9, 16_000), 16_000);
    }
}
