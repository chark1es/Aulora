//! In which sizes a picture is sent, and which of them right now.
use crate::signal::Layer;

/// A sensible rate for VP8, by the shorter side.
fn bitrate(width: u32, height: u32) -> u32 {
    match width.min(height) {
        0..=180 => 160_000,
        181..=360 => 450_000,
        361..=540 => 800_000,
        541..=720 => 1_700_000,
        721..=1080 => 3_000_000,
        _ => 5_000_000,
    }
}

const RIDS: [&str; 3] = ["q", "h", "f"];

fn ladder(width: u32, height: u32, steps: &[(f64, u32)], whole: u32) -> Vec<Layer> {
    steps
        .iter()
        .zip(RIDS)
        .zip(0..)
        .map(|((&(scale, rate), rid), quality)| {
            let at = |side: u32| (f64::from(side) / scale) as u32;
            let (width, height) = (at(width), at(height));
            let bitrate = if scale > 1.0 {
                bitrate(width, height).min(whole / 2)
            } else {
                whole
            };
            Layer {
                quality,
                rid,
                scale,
                width,
                height,
                bitrate,
                rate,
            }
        })
        .collect()
}

/// A camera in up to three sizes. They follow from what was asked for and not
/// from what the camera gives, because they stay when a better one is chosen.
#[must_use]
pub fn camera(width: u32, height: u32, rate: u32) -> Vec<Layer> {
    let steps: &[(f64, u32)] = match width.max(height) {
        0..=479 => &[(1.0, rate)],
        480..=959 => &[(2.0, rate.min(20)), (1.0, rate)],
        _ => &[(4.0, rate.min(20)), (2.0, rate.min(25)), (1.0, rate)],
    };
    ladder(width, height, steps, bitrate(width, height))
}

/// A shared screen in two sizes. Text has to stay readable, so the small one
/// loses pictures before it loses much of its size. It also has to be cheap: a
/// browser sends the large one only once there is room for the small one at its
/// limit, and behind a slow connection that moment may never come.
#[must_use]
pub fn share(width: u32, height: u32, rate: u32) -> Vec<Layer> {
    let whole = bitrate(width, height);
    let whole = if rate > 15 { whole / 2 * 3 } else { whole };
    let mut layers = ladder(width, height, &[(2.0, rate.min(5)), (1.0, rate)], whole);
    layers[0].bitrate = (whole / 12).max(150_000);
    layers
}

/// Which layers to send, after what the server says that anybody wants. A size
/// that it doesn't name isn't wanted.
#[must_use]
pub fn wanted(layers: &[Layer], sizes: &[(u8, bool)]) -> Vec<bool> {
    layers
        .iter()
        .map(|layer| sizes.contains(&(layer.quality, true)))
        .collect()
}

/// Rounds up, so that a window that is dragged wider doesn't ask at every step.
#[must_use]
pub fn step(side: u32) -> u32 {
    side.div_ceil(32) * 32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_camera_has_three_sizes_from_small_to_whole() {
        let layers = camera(1280, 720, 30);
        let sizes: Vec<_> = layers
            .iter()
            .map(|l| (l.rid, l.quality, l.width, l.height))
            .collect();
        assert_eq!(
            sizes,
            [("q", 0, 320, 180), ("h", 1, 640, 360), ("f", 2, 1280, 720)]
        );
        assert!(
            layers
                .windows(2)
                .all(|pair| pair[0].bitrate < pair[1].bitrate)
        );
        assert_eq!(layers[0].rate, 20);
        assert_eq!(layers[2].rate, 30);
    }

    #[test]
    fn small_cameras_are_not_cut_into_useless_pieces() {
        assert_eq!(camera(320, 180, 15).len(), 1);
        assert_eq!(camera(640, 360, 15).len(), 2);
        assert_eq!(camera(720, 1280, 30).len(), 3, "a phone held upright");
    }

    #[test]
    fn a_share_keeps_its_whole_size_and_a_quiet_small_one() {
        let layers = share(1920, 1080, 15);
        assert_eq!(layers.len(), 2);
        assert_eq!((layers[1].width, layers[1].rate), (1920, 15));
        assert_eq!((layers[0].width, layers[0].rate), (960, 5));
        assert!(share(1920, 1080, 30)[1].bitrate > layers[1].bitrate);
        assert_eq!((layers[0].bitrate, layers[1].bitrate), (250_000, 3_000_000));
    }

    #[test]
    fn only_wanted_sizes_are_sent() {
        let layers = camera(1280, 720, 30);
        assert_eq!(
            wanted(&layers, &[(0, true), (1, false), (2, false)]),
            [true, false, false]
        );
        assert_eq!(wanted(&layers, &[(0, true)]), [true, false, false]);
        assert_eq!(wanted(&layers, &[]), [false; 3]);
    }

    #[test]
    fn sizes_are_asked_for_in_steps() {
        assert_eq!([0, 1, 32, 33].map(step), [0, 32, 32, 64]);
    }
}
