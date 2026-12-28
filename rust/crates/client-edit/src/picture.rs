//! Turning a picture and keeping a part of it. The picture on screen changes at once, and one
//! save makes one version of all of it.

use aulora_api::documents::{Edits, PictureEdit};

/// Say it before somebody saves. What was cut away isn't gone.
pub const EARLIER: &str = "Earlier versions stay in the history. Whoever can open this file can still open them, and \
                           see what you cut away.";
/// Also say this if the picture is one of those that lose a little with each save.
pub const LOSSY: &str = "Saving costs a little quality.";

/// A part of a picture, in pixels from the top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// How somebody wants to have a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Framing {
    /// Of the picture that was opened.
    size: (u32, u32),
    /// The part to keep, of the picture that was opened.
    part: Area,
    /// Quarter turns clockwise, 0 to 3.
    turns: u8,
}

fn whole((width, height): (u32, u32)) -> Area {
    Area {
        left: 0,
        top: 0,
        width,
        height,
    }
}

/// The same part after the picture around it was turned clockwise once.
fn turned(area: Area, (_, high): (u32, u32)) -> Area {
    Area {
        left: high - area.top - area.height,
        top: area.left,
        width: area.height,
        height: area.width,
    }
}

impl Framing {
    /// `size` is that of the picture as it is shown, from `documents::Picture`. Nothing for one
    /// without pixels.
    pub fn new(size: (u32, u32)) -> Option<Self> {
        (size.0 > 0 && size.1 > 0).then_some(Self {
            size,
            part: whole(size),
            turns: 0,
        })
    }

    pub fn turn_right(&mut self) {
        self.turns = (self.turns + 1) % 4;
    }

    pub fn turn_left(&mut self) {
        self.turns = (self.turns + 3) % 4;
    }

    /// Quarter turns clockwise, for drawing the picture that was opened.
    pub fn turns(&self) -> u8 {
        self.turns
    }

    /// Of the whole picture as it is turned now.
    pub fn size(&self) -> (u32, u32) {
        match self.turns % 2 {
            0 => self.size,
            _ => (self.size.1, self.size.0),
        }
    }

    /// The part to keep, of the picture as it is turned now.
    pub fn part(&self) -> Area {
        let (mut area, mut size) = (self.part, self.size);
        for _ in 0..self.turns {
            area = turned(area, size);
            size = (size.1, size.0);
        }
        area
    }

    /// Keeps this part of the picture as it is turned now. What lies outside of the picture is
    /// left out, and at least one pixel stays.
    pub fn keep(&mut self, area: Area) {
        let (mut size, mut area) = (self.size(), area);
        area.left = area.left.min(size.0 - 1);
        area.top = area.top.min(size.1 - 1);
        area.width = area.width.clamp(1, size.0 - area.left);
        area.height = area.height.clamp(1, size.1 - area.top);
        // On around until it is as it was opened.
        for _ in 0..(4 - self.turns) % 4 {
            area = turned(area, size);
            size = (size.1, size.0);
        }
        self.part = area;
    }

    /// Keeps what lies between two corners, each from 0 to 1 of the picture as it is turned now.
    pub fn keep_between(&mut self, one: (f32, f32), other: (f32, f32)) {
        let size = self.size();
        let at =
            |part: f32, all: u32| (f64::from(part.clamp(0., 1.)) * f64::from(all)).round() as u32;
        let (x, y) = (
            (at(one.0, size.0), at(other.0, size.0)),
            (at(one.1, size.1), at(other.1, size.1)),
        );
        self.keep(Area {
            left: x.0.min(x.1),
            top: y.0.min(y.1),
            width: x.0.abs_diff(x.1),
            height: y.0.abs_diff(y.1),
        });
    }

    /// Moves the part, by hundredths of the picture. It stops at the edges and keeps its size.
    pub fn shift(&mut self, right: i32, down: i32) {
        let (size, part) = (self.size(), self.part());
        let moved = |from: u32, own: u32, all: u32, by: i32| {
            let to = i64::from(from) + step(all) * i64::from(by);
            to.clamp(0, i64::from(all - own)) as u32
        };
        self.keep(Area {
            left: moved(part.left, part.width, size.0, right),
            top: moved(part.top, part.height, size.1, down),
            ..part
        });
    }

    /// Moves its right and its lower edge, by hundredths of the picture.
    pub fn stretch(&mut self, right: i32, down: i32) {
        let (size, part) = (self.size(), self.part());
        let longer = |own: u32, from: u32, all: u32, by: i32| {
            let to = i64::from(own) + step(all) * i64::from(by);
            to.clamp(1, i64::from(all - from)) as u32
        };
        self.keep(Area {
            width: longer(part.width, part.left, size.0, right),
            height: longer(part.height, part.top, size.1, down),
            ..part
        });
    }

    pub fn is_cut(&self) -> bool {
        self.part != whole(self.size)
    }

    /// Takes the whole picture again, turned as it is.
    pub fn uncut(&mut self) {
        self.part = whole(self.size);
    }

    /// The steps for the server, or nothing if the picture is as it was.
    pub fn edits(&self) -> Option<Edits> {
        let Area {
            left,
            top,
            width,
            height,
        } = self.part;
        let cut = self.is_cut().then_some(PictureEdit::Crop {
            left,
            top,
            width,
            height,
        });
        let turns = match self.turns {
            3 => vec![PictureEdit::RotateLeft],
            turns => vec![PictureEdit::RotateRight; usize::from(turns)],
        };
        let steps: Vec<_> = cut.into_iter().chain(turns).collect();
        (!steps.is_empty()).then_some(Edits::Picture(steps))
    }

    /// What is kept, for whoever doesn't see it.
    pub fn words(&self) -> String {
        let (part, size) = (self.part(), self.size());
        if !self.is_cut() {
            return format!("All of the picture, {} by {} pixels", size.0, size.1);
        }
        format!(
            "Keeps {} by {} pixels, {} from the left and {} from the top, of {} by {}",
            part.width, part.height, part.left, part.top, size.0, size.1,
        )
    }
}

/// A hundredth of a side, and at least a pixel.
fn step(all: u32) -> i64 {
    i64::from((all / 100).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(left: u32, top: u32, width: u32, height: u32) -> Area {
        Area {
            left,
            top,
            width,
            height,
        }
    }

    /// Does the steps to a picture whose pixels are all different, as the server does.
    fn done(size: (u32, u32), edits: Option<Edits>) -> Vec<Vec<(u32, u32)>> {
        let row = |y| (0..size.0).map(|x| (x, y)).collect();
        let mut picture: Vec<Vec<(u32, u32)>> = (0..size.1).map(row).collect();
        let Some(Edits::Picture(steps)) = edits else {
            return picture;
        };
        let right = |picture: &[Vec<(u32, u32)>]| -> Vec<Vec<(u32, u32)>> {
            let column = |x: usize| picture.iter().rev().map(|row| row[x]).collect();
            (0..picture[0].len()).map(column).collect()
        };
        for step in steps {
            picture = match step {
                PictureEdit::RotateRight => right(&picture),
                PictureEdit::RotateLeft => right(&right(&right(&picture))),
                PictureEdit::Crop {
                    left,
                    top,
                    width,
                    height,
                } => {
                    let columns = left as usize..(left + width) as usize;
                    let rows = &picture[top as usize..(top + height) as usize];
                    rows.iter()
                        .map(|row| row[columns.clone()].to_vec())
                        .collect()
                }
            };
        }
        picture
    }

    /// The part of the turned picture that somebody sees inside the frame.
    fn seen(framing: &Framing) -> Vec<Vec<(u32, u32)>> {
        let mut only_turned = *framing;
        only_turned.uncut();
        let all = done(framing.size, only_turned.edits());
        let part = framing.part();
        let columns = part.left as usize..(part.left + part.width) as usize;
        let rows = &all[part.top as usize..(part.top + part.height) as usize];
        rows.iter()
            .map(|row| row[columns.clone()].to_vec())
            .collect()
    }

    #[test]
    fn what_is_saved_is_what_the_frame_showed() {
        for turns in 0..4 {
            let mut framing = Framing::new((5, 3)).unwrap();
            for _ in 0..turns {
                framing.turn_right();
            }
            framing.keep(area(1, 1, 2, 1));
            assert_eq!(framing.part(), area(1, 1, 2, 1), "{turns}");
            assert_eq!(done((5, 3), framing.edits()), seen(&framing), "{turns}");
            // The frame goes along when the picture is turned once more.
            framing.turn_left();
            assert_eq!(done((5, 3), framing.edits()), seen(&framing), "{turns}");
        }
    }

    #[test]
    fn a_picture_that_is_as_it_was_makes_no_version() {
        let mut framing = Framing::new((5, 3)).unwrap();
        assert_eq!(framing.edits(), None);
        for _ in 0..4 {
            framing.turn_right();
        }
        framing.turn_left();
        assert_eq!(framing.size(), (3, 5));
        let left = Edits::Picture(vec![PictureEdit::RotateLeft]);
        assert_eq!(framing.edits(), Some(left));
        framing.turn_right();
        framing.keep(area(0, 0, 9, 9));
        assert_eq!(framing.edits(), None);
        assert_eq!(Framing::new((0, 3)), None);
    }

    #[test]
    fn the_frame_never_leaves_the_picture() {
        let mut framing = Framing::new((200, 100)).unwrap();
        framing.keep_between((0.75, 0.9), (0.25, -3.));
        assert_eq!(framing.part(), area(50, 0, 100, 90));
        framing.shift(100, 100);
        assert_eq!(framing.part(), area(100, 10, 100, 90));
        framing.shift(-1, 0);
        framing.stretch(5, 5);
        assert_eq!(framing.part(), area(98, 10, 102, 90));
        framing.stretch(-1_000, -1_000);
        assert_eq!(framing.part(), area(98, 10, 1, 1));
        framing.keep(area(500, 500, 0, 0));
        assert_eq!(framing.part(), area(199, 99, 1, 1));
        assert!(framing.words().starts_with("Keeps 1 by 1 pixels"));
        // A click without a way to go keeps one point, and not nothing.
        framing.keep_between((0.5, 0.5), (0.5, 0.5));
        assert_eq!(framing.part(), area(100, 50, 1, 1));
    }
}
