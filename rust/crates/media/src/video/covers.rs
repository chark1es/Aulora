//! What goes behind the person: the pictures of 1.x, drawn from three colours each, and the
//! model that finds the person.

use std::{
    sync::{Arc, OnceLock, RwLock},
    time::Duration,
};

use aulora_person::Finder;

use super::{
    I420Frame,
    blur::{MASK_SIZE, Segmenter},
};
use crate::camera::EffectProvider;

/// A picture that is always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cover {
    /// Its name in [`crate::settings::Settings::background_image`].
    pub id: &'static str,
    pub name: &'static str,
    /// Red, green and blue, from the top left corner to the bottom right one.
    pub stops: [[u8; 3]; 3],
}

pub const COVERS: [Cover; 4] = [
    Cover {
        id: "dusk",
        name: "Dusk",
        stops: [[0x1e, 0x1b, 0x4b], [0x7c, 0x3a, 0xed], [0xf4, 0x72, 0xb6]],
    },
    Cover {
        id: "aurora",
        name: "Aurora",
        stops: [[0x02, 0x2c, 0x22], [0x0f, 0x76, 0x6e], [0x38, 0xbd, 0xf8]],
    },
    Cover {
        id: "slate",
        name: "Slate",
        stops: [[0x0f, 0x17, 0x2a], [0x33, 0x41, 0x55], [0x64, 0x74, 0x8b]],
    },
    Cover {
        id: "sand",
        name: "Sand",
        stops: [[0xfe, 0xf3, 0xc7], [0xfd, 0xba, 0x74], [0xfb, 0x71, 0x85]],
    },
];

/// They have no edges, so a small one looks the same behind a large camera.
const SIZE: (u32, u32) = (640, 360);

impl Cover {
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (width, height) = (SIZE.0 as f32, SIZE.1 as f32);
        let along = (x * width + y * height) / (width * width + height * height) * 2.0;
        let (from, to) = if along < 1.0 { (0, 1) } else { (1, 2) };
        let along = (along - from as f32).clamp(0.0, 1.0);
        // A soft light from one corner, so that it reads as a room and not as a flat wall.
        let away = (x - width * 0.75).hypot(y - height * 0.2) / (width * 0.6);
        let light = 0.22 * (1.0 - away).max(0.0);
        let (from, to) = (self.stops[from], self.stops[to]);
        std::array::from_fn(|colour| {
            let (from, to) = (f32::from(from[colour]), f32::from(to[colour]));
            let value = from + (to - from) * along;
            value + (255.0 - value) * light
        })
    }

    #[must_use]
    pub fn draw(&self) -> I420Frame {
        let mut frame = I420Frame::new(SIZE.0, SIZE.1);
        let (width, half) = (SIZE.0 as usize, frame.chroma_width());
        for (index, luma) in frame.y.iter_mut().enumerate() {
            let [r, g, b] = self.at((index % width) as f32 + 0.5, (index / width) as f32 + 0.5);
            *luma = (16.0 + 0.2568 * r + 0.5041 * g + 0.0979 * b).round() as u8;
        }
        let colours = frame.u.iter_mut().zip(frame.v.iter_mut());
        for (index, (u, v)) in colours.enumerate() {
            let (x, y) = (index % half * 2 + 1, index / half * 2 + 1);
            let [r, g, b] = self.at(x as f32, y as f32);
            *u = (128.0 - 0.1482 * r - 0.2910 * g + 0.4392 * b).round() as u8;
            *v = (128.0 + 0.4392 * r - 0.3678 * g - 0.0714 * b).round() as u8;
        }
        frame
    }
}

/// Finds people with [`aulora_person`].
struct Person;

/// Its weights are read once, by the thread of the first camera.
static FINDER: OnceLock<Finder> = OnceLock::new();

impl Segmenter for Person {
    fn segment(&mut self, rgb: &[u8], _: Duration, mask: &mut [u8; MASK_SIZE]) -> bool {
        FINDER.get_or_init(Finder::default).find(rgb, mask)
    }
}

/// What [`crate::settings::Settings::background_image`] says for a person's own picture.
pub const OWN: &str = "custom";

/// A person's own picture, which stays on this computer. All of these are the same one. After
/// a change, send the settings again, so that a camera that is on takes it.
#[derive(Clone, Default)]
pub struct Own(Arc<RwLock<Option<I420Frame>>>);

impl Own {
    pub fn set(&self, picture: Option<I420Frame>) {
        *self.0.write().unwrap_or_else(|error| error.into_inner()) = picture;
    }

    #[must_use]
    pub fn get(&self) -> Option<I420Frame> {
        let kept = self.0.read().unwrap_or_else(|error| error.into_inner());
        kept.clone()
    }

    #[must_use]
    pub fn is_there(&self) -> bool {
        let kept = self.0.read().unwrap_or_else(|error| error.into_inner());
        kept.is_some()
    }
}

/// Everything that background effects need, on any computer. If a picture isn't there, the
/// room is blurred instead.
#[derive(Default)]
pub struct Covers(pub Own);

impl EffectProvider for Covers {
    fn segmenter(&self) -> Option<Box<dyn Segmenter>> {
        Some(Box::new(Person))
    }
    fn image(&self, id: &str) -> Option<I420Frame> {
        if id == OWN {
            return self.0.get();
        }
        COVERS.iter().find(|cover| cover.id == id).map(Cover::draw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::{BgraFrame, blur};

    #[test]
    fn a_cover_goes_from_its_first_colour_to_its_last() {
        for cover in COVERS {
            let mut drawn = BgraFrame::default();
            cover.draw().write_bgra(&mut drawn, false);
            let pixel = |at: usize| {
                let bgra = &drawn.data[at * 4..][..3];
                [bgra[2], bgra[1], bgra[0]]
            };
            let near = |found: [u8; 3], wanted: [u8; 3]| {
                let mut pairs = found.iter().zip(wanted);
                assert!(
                    pairs.all(|(found, wanted)| found.abs_diff(wanted) <= 6),
                    "{}: {found:?} for {wanted:?}",
                    cover.id
                );
            };
            // The light reaches neither of these two corners.
            near(pixel(0), cover.stops[0]);
            let last = (SIZE.0 * SIZE.1) as usize - 1;
            near(pixel(last), cover.stops[2]);
        }
    }

    #[test]
    fn the_model_fits_what_the_effect_asks_for() {
        assert_eq!(
            (aulora_person::WIDTH, aulora_person::HEIGHT),
            (blur::MASK_WIDTH, blur::MASK_HEIGHT)
        );
        let mut mask = [255; MASK_SIZE];
        let mut finder = Covers::default().segmenter().unwrap();
        // Nobody is in an empty room, so nothing of it may pass as a person.
        assert!(finder.segment(&vec![90; MASK_SIZE * 3], Duration::ZERO, &mut mask));
        let sure = mask.iter().filter(|value| **value > 127).count();
        assert!(sure < MASK_SIZE / 50, "{sure}");
    }

    #[test]
    fn a_picture_that_is_not_here_has_no_cover() {
        let covers = Covers::default();
        assert!(covers.image("dusk").is_some());
        assert!(covers.image("later").is_none() && covers.image(OWN).is_none());
        let own = I420Frame::new(8, 4);
        // Whoever has a copy changes the one that the engine has.
        covers.0.clone().set(Some(own.clone()));
        assert_eq!(covers.image(OWN), Some(own));
        covers.0.set(None);
        assert!(!covers.0.is_there() && covers.image(OWN).is_none());
    }
}
