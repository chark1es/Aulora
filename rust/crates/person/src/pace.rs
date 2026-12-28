//! How often a computer can look for the person. The first two limits are those of 1.x.

/// Slower than this on average, in milliseconds, and only every other picture gets a mask
/// of its own. The one between keeps the last.
const SLOW: f32 = 36.0;
/// Faster than this, and each gets one again.
const FAST: f32 = 18.0;
/// Slower than this with every other one left out already, and it is no use.
const TOO_SLOW: f32 = 100.0;
/// The first pictures say little: a browser still compiles while they are worked out.
const FIRST: u32 = 30;

/// Tell it for each picture how long all of its work took, with the drawing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pace {
    average: f32,
    pictures: u32,
    halved: bool,
    given_up: bool,
}

impl Pace {
    /// Whether the next picture gets a mask of its own.
    #[must_use]
    pub fn is_due(&self) -> bool {
        !self.halved || self.pictures.is_multiple_of(2)
    }

    /// `milliseconds` for the picture that `is_due` was asked about.
    pub fn took(&mut self, milliseconds: f32) {
        self.average = if self.pictures == 0 {
            milliseconds
        } else {
            self.average * 0.9 + milliseconds * 0.1
        };
        self.pictures = self.pictures.saturating_add(1);
        if self.average > SLOW {
            self.halved = true;
        } else if self.average < FAST {
            self.halved = false;
        }
        self.given_up |= self.pictures > FIRST && self.average > TOO_SLOW;
    }

    /// This computer can't keep up, and that stays so. Turn the camera off and say why.
    /// Never send the room without its cover instead.
    #[must_use]
    pub fn is_too_slow(&self) -> bool {
        self.given_up
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether each picture was due, with what the work takes with a mask and without.
    fn run(pace: &mut Pace, pictures: usize, with: f32, without: f32) -> Vec<bool> {
        let look = |_| {
            let due = pace.is_due();
            pace.took(if due { with } else { without });
            due
        };
        (0..pictures).map(look).collect()
    }

    #[test]
    fn a_fast_computer_looks_at_every_picture() {
        let mut pace = Pace::default();
        assert!(run(&mut pace, 200, 12.0, 2.0).iter().all(|due| *due));
        assert!(!pace.is_too_slow());
    }

    #[test]
    fn a_slow_one_leaves_out_every_other_until_it_is_faster() {
        let mut pace = Pace::default();
        let due = run(&mut pace, 200, 50.0, 4.0);
        assert_eq!(due[180..].iter().filter(|due| **due).count(), 10);
        assert!(!pace.is_too_slow());
        assert!(run(&mut pace, 200, 8.0, 2.0)[100..].iter().all(|due| *due));
    }

    #[test]
    fn one_that_cannot_keep_up_is_given_up_on_for_good() {
        let mut pace = Pace::default();
        run(&mut pace, 200, 400.0, 10.0);
        assert!(pace.is_too_slow());
        run(&mut pace, 200, 5.0, 5.0);
        assert!(pace.is_too_slow());
    }

    #[test]
    fn a_slow_start_says_nothing() {
        let mut pace = Pace::default();
        run(&mut pace, 5, 900.0, 900.0);
        run(&mut pace, 60, 10.0, 2.0);
        assert!(!pace.is_too_slow());
    }
}
