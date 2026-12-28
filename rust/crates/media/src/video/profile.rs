//! Sizes, frame rates and bitrates, from 1.x's tables.

use crate::{
    control::VideoCodec,
    quality::Stage,
    settings::{CameraResolution, ShareCodec, ShareResolution},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
    pub bitrate: u64,
}

/// What the camera captures and sends. The lower layers let the server give
/// each viewer what their tile and connection can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraEncoding {
    pub capture: Layer,
    pub lower: Vec<Layer>,
}

const fn layer(width: u32, height: u32, frame_rate: u32, bitrate: u64) -> Layer {
    Layer {
        width,
        height,
        frame_rate,
        bitrate,
    }
}

const P180: Layer = layer(320, 180, 15, 150_000);
const P360: Layer = layer(640, 360, 15, 400_000);

pub fn camera_encoding(resolution: CameraResolution, stage: Stage) -> CameraEncoding {
    let (mut capture, lower) = match resolution {
        CameraResolution::P360 => (layer(640, 360, 24, 600_000), vec![P180]),
        CameraResolution::P720 => (layer(1280, 720, 30, 1_500_000), vec![P180, P360]),
        CameraResolution::P1080 => (layer(1920, 1080, 30, 3_000_000), vec![P180, P360]),
    };
    if stage == Stage::Full {
        return CameraEncoding { capture, lower };
    }
    // On a poor link one small picture is worth more than three.
    capture.bitrate /= 2;
    capture.frame_rate = 15;
    CameraEncoding {
        capture,
        lower: vec![P180],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareProfile {
    /// The largest size. Smaller windows aren't scaled up.
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
    pub bitrate: u64,
    pub codec: VideoCodec,
}

/// The codec for a share that everyone can see: the preferred one, or VP8 as soon
/// as one participant can't show that. Every WebRTC browser can show VP8.
///
/// `ours` is what this build decodes. A Mac could encode H.264 without being
/// able to count on others showing it, so what we can't decode we don't send.
pub fn share_codec<'a>(
    chosen: ShareCodec,
    ours: &[VideoCodec],
    others: impl IntoIterator<Item = Option<&'a [VideoCodec]>>,
) -> VideoCodec {
    let chosen = match chosen {
        // Keeps text sharp for its size.
        ShareCodec::Auto | ShareCodec::Vp9 => VideoCodec::Vp9,
        ShareCodec::Av1 => VideoCodec::Av1,
        ShareCodec::H264 => VideoCodec::H264,
    };
    let wanted = if ours.contains(&chosen) {
        chosen
    } else {
        VideoCodec::Vp9
    };
    let shows = |decodes: Option<&[VideoCodec]>| decodes.is_some_and(|all| all.contains(&wanted));
    if others.into_iter().all(shows) {
        wanted
    } else {
        VideoCodec::Vp8
    }
}

pub fn share_profile(
    resolution: ShareResolution,
    frame_rate: u32,
    codec: VideoCodec,
) -> ShareProfile {
    let (width, height, rates) = match resolution {
        ShareResolution::P720 => (1280, 720, [1_200_000, 2_000_000, 3_000_000]),
        ShareResolution::P1080 => (1920, 1080, [2_200_000, 3_500_000, 5_000_000]),
        ShareResolution::P1440 => (2560, 1440, [3_500_000, 5_500_000, 8_000_000]),
        ShareResolution::P2160 => (3840, 2160, [6_000_000, 9_000_000, 13_000_000]),
    };
    let (frame_rate, bitrate) = match frame_rate {
        0..=15 => (15, rates[0]),
        16..=30 => (30, rates[1]),
        _ => (60, rates[2]),
    };
    ShareProfile {
        width,
        height,
        frame_rate,
        bitrate,
        codec,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poor_link_halves_the_camera() {
        for resolution in [
            CameraResolution::P360,
            CameraResolution::P720,
            CameraResolution::P1080,
        ] {
            let full = camera_encoding(resolution, Stage::Full);
            let reduced = camera_encoding(resolution, Stage::Reduced);
            assert_eq!(reduced.capture.bitrate * 2, full.capture.bitrate);
            let total = |encoding: &CameraEncoding| {
                encoding.capture.bitrate + encoding.lower.iter().map(|l| l.bitrate).sum::<u64>()
            };
            assert!(total(&reduced) < total(&full));
            for lower in full.lower {
                assert!(lower.width < full.capture.width);
            }
        }
    }

    #[test]
    fn a_share_uses_vp8_as_soon_as_one_viewer_needs_it() {
        use VideoCodec::{Av1, H264, Vp8, Vp9};
        let ours = [Vp8, Vp9, Av1];
        let desktop = Some(&ours[..]);
        // What LiveKit's browser SDK allows Safari before 16.
        let old_safari = Some(&[Vp8, H264][..]);
        let no_av1 = Some(&[Vp8, Vp9][..]);
        for (chosen, others, codec) in [
            (ShareCodec::Auto, vec![], Vp9),
            (ShareCodec::Auto, vec![desktop, no_av1], Vp9),
            (ShareCodec::Auto, vec![desktop, old_safari], Vp8),
            (ShareCodec::Auto, vec![desktop, None], Vp8),
            (ShareCodec::Av1, vec![desktop], Av1),
            (ShareCodec::Av1, vec![desktop, no_av1], Vp8),
            // This build can't decode H.264, so it doesn't send it either.
            (ShareCodec::H264, vec![desktop], Vp9),
            (ShareCodec::H264, vec![old_safari], Vp8),
        ] {
            assert_eq!(
                share_codec(chosen, &ours, others.clone()),
                codec,
                "{chosen:?} for {others:?}"
            );
        }
        let with_h264 = [Vp8, Vp9, Av1, H264];
        let others = [old_safari, Some(&with_h264[..])];
        assert_eq!(share_codec(ShareCodec::H264, &with_h264, others), H264);
    }

    #[test]
    fn share_bitrate_grows_with_size_and_rate() {
        let profile = |resolution, rate| share_profile(resolution, rate, VideoCodec::Vp9);
        assert_eq!(profile(ShareResolution::P1080, 60).bitrate, 5_000_000);
        assert_eq!(profile(ShareResolution::P720, 15).bitrate, 1_200_000);
        assert_eq!(profile(ShareResolution::P2160, 1).frame_rate, 15);
    }
}
