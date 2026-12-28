//! What a camera does while its own connection is poor: first it sends a smaller picture,
//! then none, and the sound goes on. It never goes back up by itself, because that would
//! make it poor again, over and over. The person can undo it, and then it stays as it is
//! for the rest of the call.

/// How long it has to be poor without a pause before each step.
const PATIENCE_MS: u64 = 9_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Without the largest picture.
    Lower,
    Off,
}

impl Step {
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Lower => {
                "Your connection is poor, so your camera sends a smaller picture. That keeps the call clear."
            }
            Self::Off => {
                "Your connection is poor, so your camera was turned off. The sound goes on."
            }
        }
    }
}

/// One call.
#[derive(Clone, Copy, Debug, Default)]
pub struct Network {
    poor_since: Option<u64>,
    done: Option<Step>,
    /// The person wants it as it is.
    left_alone: bool,
}

impl Network {
    /// About once a second. Returns what is to be done now.
    pub fn look(&mut self, is_poor: bool, films: bool, now: u64) -> Option<Step> {
        // They turned it on again themselves, which says the same as undoing it.
        self.left_alone |= films && self.done == Some(Step::Off);
        if self.left_alone || !films || !is_poor {
            self.poor_since = None;
            return None;
        }
        let since = *self.poor_since.get_or_insert(now);
        if now.saturating_sub(since) < PATIENCE_MS {
            return None;
        }
        self.poor_since = Some(now);
        self.done = Some(match self.done {
            None => Step::Lower,
            Some(_) => Step::Off,
        });
        self.done
    }

    /// Whether the camera of a new connection starts without its largest picture.
    #[must_use]
    pub fn is_lowered(&self) -> bool {
        self.done.is_some() && !self.left_alone
    }

    /// Returns what there is to undo.
    pub fn undo(&mut self) -> Option<Step> {
        self.left_alone = true;
        self.poor_since = None;
        self.done.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks every second, and says when something was done.
    fn run(network: &mut Network, seconds: core::ops::Range<u64>, films: bool) -> Vec<(u64, Step)> {
        seconds
            .filter_map(|at| Some((at, network.look(true, films, at * 1_000)?)))
            .collect()
    }

    #[test]
    fn a_camera_gets_smaller_and_then_goes_off() {
        let mut network = Network::default();
        assert!(!network.is_lowered());
        let steps = run(&mut network, 100..119, true);
        assert_eq!(steps, [(109, Step::Lower), (118, Step::Off)]);
        assert!(network.is_lowered());
        assert_eq!(run(&mut network, 119..200, false), []);
    }

    #[test]
    fn a_moment_that_is_poor_changes_nothing() {
        let mut network = Network::default();
        assert_eq!(run(&mut network, 0..9, true), []);
        assert_eq!(network.look(false, true, 9_000), None);
        assert_eq!(run(&mut network, 10..19, true), []);
        // Without a camera there is nothing to lower.
        assert_eq!(run(&mut network, 19..60, false), []);
    }

    #[test]
    fn what_somebody_undid_is_not_done_again() {
        let mut network = Network::default();
        run(&mut network, 0..10, true);
        assert_eq!(network.undo(), Some(Step::Lower));
        assert_eq!(network.undo(), None);
        assert!(!network.is_lowered());
        assert_eq!(run(&mut network, 10..100, true), []);

        // Turning the camera on again by hand is the same.
        let mut network = Network::default();
        run(&mut network, 0..19, true);
        assert_eq!(run(&mut network, 19..100, true), []);
        assert!(!network.is_lowered());
    }
}
