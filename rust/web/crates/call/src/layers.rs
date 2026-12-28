//! In which sizes a picture is sent, and which of them right now.
use crate::signal::Layer;
use aulora_api::calls::VideoCodec;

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

/// A shared screen in one size, because it is there to be read. With a small one
/// beside it, a browser sends the large one only once it believes in enough room
/// for both, which took 20 seconds in Safari. The server drops pictures for
/// whoever has less room.
#[must_use]
pub fn share(width: u32, height: u32, rate: u32) -> Layer {
    let whole = bitrate(width, height);
    Layer {
        quality: 2,
        rid: "",
        scale: 1.0,
        width,
        height,
        // More pictures need more, but not in the same measure: most of them are alike.
        bitrate: match rate {
            0..=15 => whole,
            16..=30 => whole / 2 * 3,
            _ => whole * 2,
        },
        rate,
    }
}

/// The codec for a share, by what everyone in the call can show and what this browser
/// can send. In Chromium, VP9 was better than VP8 for small text and for a film. Firefox
/// sent small text blurrier in it, and Safari wasn't measured, so both send VP8. AV1 takes
/// more of the processor than a call can count on.
#[must_use]
pub fn codec(
    shown_by_all: &[VideoCodec],
    sent_here: &[VideoCodec],
    is_chromium: bool,
) -> VideoCodec {
    let sharp = VideoCodec::Vp9;
    if is_chromium && shown_by_all.contains(&sharp) && sent_here.contains(&sharp) {
        sharp
    } else {
        VideoCodec::Vp8
    }
}

/// Which layers to send, after what the server says that anybody wants. A size
/// that it doesn't name isn't wanted. Somebody who wants one that there isn't
/// gets the next smaller one, or else the smallest.
#[must_use]
pub fn wanted(layers: &[Layer], sizes: &[(u8, bool)]) -> Vec<bool> {
    let mut wanted = vec![false; layers.len()];
    for (quality, _) in sizes.iter().filter(|(_, on)| *on) {
        let smaller = layers.iter().rposition(|layer| layer.quality <= *quality);
        if let Some(layer) = wanted.get_mut(smaller.unwrap_or_default()) {
            *layer = true;
        }
    }
    wanted
}

/// The same without the largest size, for whoever has a poor connection. Whoever wants that
/// one gets the next smaller one. A picture with one size stays.
#[must_use]
pub fn without_largest(mut wanted: Vec<bool>) -> Vec<bool> {
    if let [.., smaller, largest] = wanted.as_mut_slice() {
        *smaller |= core::mem::take(largest);
    }
    wanted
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
    fn a_share_has_one_size_from_the_start() {
        let layer = share(1920, 1080, 15);
        assert_eq!((layer.width, layer.height, layer.rate), (1920, 1080, 15));
        assert_eq!(layer.bitrate, 3_000_000);
        assert_eq!(share(1920, 1080, 30).bitrate, 4_500_000);
        assert_eq!(share(1920, 1080, 60).bitrate, 6_000_000);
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
    fn a_picture_with_fewer_sizes_is_sent_for_whatever_is_wanted() {
        let one = [share(1920, 1080, 15)];
        for quality in 0..3 {
            assert_eq!(wanted(&one, &[(quality, true)]), [true]);
        }
        assert_eq!(wanted(&one, &[(0, false), (2, false)]), [false]);
        let two = camera(640, 360, 15);
        assert_eq!(wanted(&two, &[(0, true), (2, true)]), [true, true]);
        assert_eq!(wanted(&two, &[(2, true)]), [false, true]);
    }

    #[test]
    fn a_poor_connection_sends_no_largest_size() {
        let lowered = |wanted: &[bool]| without_largest(wanted.to_vec());
        assert_eq!(lowered(&[true, false, true]), [true, true, false]);
        assert_eq!(lowered(&[true, false, false]), [true, false, false]);
        assert_eq!(lowered(&[false, true]), [true, false]);
        assert_eq!(lowered(&[true]), [true]);
        assert!(lowered(&[]).is_empty());
    }

    #[test]
    fn a_share_is_in_vp9_only_if_everyone_can_show_it() {
        use VideoCodec::{Av1, Vp8, Vp9};
        let codec = |shown: &[VideoCodec], sent: &[VideoCodec]| codec(shown, sent, true);
        assert_eq!(codec(&[Vp8, Vp9, Av1], &[Vp8, Vp9]), Vp9);
        assert_eq!(
            codec(&[Vp8, Av1], &VideoCodec::USED),
            Vp8,
            "a phone is there"
        );
        assert_eq!(codec(&[Vp8, Vp9], &[Vp8]), Vp8, "this browser can't");
        assert_eq!(codec(&[], &VideoCodec::USED), Vp8);
    }

    #[test]
    fn only_chromium_sends_a_share_in_vp9() {
        let all = VideoCodec::USED;
        assert_eq!(codec(&all, &all, true), VideoCodec::Vp9);
        assert_eq!(codec(&all, &all, false), VideoCodec::Vp8);
    }

    #[test]
    fn sizes_are_asked_for_in_steps() {
        assert_eq!([0, 1, 32, 33].map(step), [0, 32, 32, 64]);
    }
}
