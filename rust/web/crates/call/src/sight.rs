//! Whether a camera that is on gives pictures. Some don't: the browser calls the
//! track live, and no picture ever comes, often after a change of cameras. Opening
//! the device again helps then. It knows no browser.

/// A camera may take this long for its first picture.
const FIRST: f64 = 4_000.0;
/// And this long for the next one.
const PAUSE: f64 = 2_000.0;
/// Whoever didn't look for so long, was asleep and doesn't know.
const GAP: f64 = 3_000.0;
/// Another try sooner than this wouldn't help more than the last one.
const ENOUGH: f64 = 30_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sight {
    /// Open the device again.
    Again,
    /// That didn't help either. Say so.
    Blind,
    /// There are pictures after all.
    Back,
}

/// Watches one device from when it was opened.
#[derive(Default)]
pub struct Eye {
    /// How many pictures there were at the last look.
    count: Option<f64>,
    /// When that number last changed.
    since: f64,
    looked: f64,
    flowed: bool,
    again_at: Option<f64>,
    blind: bool,
}

impl Eye {
    /// The device was opened again, because it had no pictures.
    #[must_use]
    pub fn opened_again(now: f64) -> Self {
        Self {
            again_at: Some(now),
            ..Self::default()
        }
    }

    /// Nobody can tell at the moment: it is muted, or nobody watches.
    pub fn rest(&mut self) {
        self.count = None;
    }

    /// It can't be opened again.
    pub fn give_up(&mut self) {
        self.blind = true;
    }

    /// Call it about once a second, with the pictures that there were so far.
    pub fn look(&mut self, count: f64, now: f64) -> Option<Sight> {
        let slept = now - self.looked >= GAP;
        self.looked = now;
        let Some(before) = self.count.replace(count).filter(|_| !slept) else {
            self.since = now;
            return None;
        };
        // Also a smaller number, which is that of a new connection. A single picture
        // is the last one, which some browsers send again every second.
        if (before - count).abs() > 1.5 {
            self.since = now;
            self.flowed = true;
            return core::mem::take(&mut self.blind).then_some(Sight::Back);
        }
        let patience = if self.flowed { PAUSE } else { FIRST };
        if self.blind || now - self.since < patience {
            return None;
        }
        if self.again_at.is_some_and(|at| now - at < ENOUGH) {
            self.blind = true;
            return Some(Sight::Blind);
        }
        self.again_at = Some(now);
        Some(Sight::Again)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks once a second, with this many new pictures each time.
    fn watch(eye: &mut Eye, count: &mut f64, now: &mut f64, new: f64, looks: u32) -> Vec<Sight> {
        (0..looks)
            .filter_map(|_| {
                *now += 1_000.0;
                *count += new;
                eye.look(*count, *now)
            })
            .collect()
    }

    #[test]
    fn a_camera_with_pictures_is_left_alone() {
        let (mut eye, mut count, mut now) = (Eye::default(), 0.0, 0.0);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 5.0, 60), []);
    }

    #[test]
    fn a_live_track_without_pictures_is_opened_once_more_and_then_named() {
        let (mut eye, mut count, mut now) = (Eye::default(), 0.0, 0.0);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 0.0, 4), []);
        assert_eq!(
            watch(&mut eye, &mut count, &mut now, 0.0, 1),
            [Sight::Again]
        );
        let mut eye = Eye::opened_again(now);
        assert_eq!(
            watch(&mut eye, &mut count, &mut now, 0.0, 60),
            [Sight::Blind]
        );
        // The cover comes off the lens.
        assert_eq!(watch(&mut eye, &mut count, &mut now, 5.0, 3), [Sight::Back]);
    }

    #[test]
    fn pictures_that_stop_are_noticed_after_two_seconds() {
        // The count goes on from the camera before, which says nothing.
        let (mut eye, mut count, mut now) = (Eye::default(), 900.0, 0.0);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 5.0, 5), []);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 0.0, 1), []);
        assert_eq!(
            watch(&mut eye, &mut count, &mut now, 0.0, 1),
            [Sight::Again]
        );
        // It helped, and a minute later it happens again.
        let mut eye = Eye::opened_again(now);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 5.0, 60), []);
        assert_eq!(
            watch(&mut eye, &mut count, &mut now, 0.0, 2),
            [Sight::Again]
        );
    }

    #[test]
    fn the_last_picture_again_every_second_is_no_new_one() {
        let (mut eye, mut count, mut now) = (Eye::default(), 0.0, 0.0);
        watch(&mut eye, &mut count, &mut now, 5.0, 5);
        assert_eq!(
            watch(&mut eye, &mut count, &mut now, 1.0, 2),
            [Sight::Again]
        );
    }

    #[test]
    fn one_that_cannot_be_opened_again_is_named_once() {
        let (mut eye, mut count, mut now) = (Eye::default(), 0.0, 0.0);
        assert_eq!(
            watch(&mut eye, &mut count, &mut now, 0.0, 5),
            [Sight::Again]
        );
        eye.give_up();
        assert_eq!(watch(&mut eye, &mut count, &mut now, 0.0, 60), []);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 5.0, 1), [Sight::Back]);
    }

    #[test]
    fn nobody_is_blamed_for_a_pause_that_has_a_reason() {
        let (mut eye, mut count, mut now) = (Eye::default(), 0.0, 0.0);
        watch(&mut eye, &mut count, &mut now, 5.0, 5);
        // Muted for a minute.
        for _ in 0..60 {
            now += 1_000.0;
            eye.rest();
        }
        assert_eq!(watch(&mut eye, &mut count, &mut now, 0.0, 2), []);
        assert_eq!(watch(&mut eye, &mut count, &mut now, 5.0, 2), []);
        // The computer slept.
        now += 3_600_000.0;
        assert_eq!(watch(&mut eye, &mut count, &mut now, 0.0, 2), []);
    }
}
