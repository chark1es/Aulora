//! Camera and share pictures: formats, tiles, encodings and backgrounds.

pub mod blur;
mod convert;
pub mod covers;
mod frame;
mod planes;
mod profile;
mod tiles;

pub use frame::{BgraFrame, I420Frame, Picture};
pub(crate) use planes::turn;
pub use planes::{PlaneSink, Planes, Rotation};
pub use profile::{
    CameraEncoding, Layer, ShareProfile, camera_encoding, share_codec, share_profile,
};
pub use tiles::{DecodedPicture, Tiles, TilesStats};

/// Takes pictures for the call, from a capture thread.
pub trait VideoSink: Send + Sync {
    fn push(&self, picture: Picture<'_>);
}

/// The largest size with the same shape that fits, never larger than the
/// original. A zero limit is no limit.
pub fn fit_within(size: (u32, u32), limit: (u32, u32)) -> (u32, u32) {
    let (width, height) = size;
    if width == 0 || height == 0 {
        return size;
    }
    let max_width = if limit.0 == 0 { width } else { limit.0 };
    let max_height = if limit.1 == 0 { height } else { limit.1 };
    if width <= max_width && height <= max_height {
        return size;
    }
    let scale = |side: u32, by: u32, of: u32| {
        u32::try_from(u64::from(side) * u64::from(by) / u64::from(of))
            .unwrap_or(u32::MAX)
            .max(1)
    };
    // Cross-multiplied, so the limiting side is exact.
    if u64::from(max_width) * u64::from(height) <= u64::from(max_height) * u64::from(width) {
        (max_width, scale(height, max_width, width))
    } else {
        (scale(width, max_height, height), max_height)
    }
}

/// Video encoders refuse odd sizes.
pub fn even(size: (u32, u32)) -> (u32, u32) {
    ((size.0 & !1).max(2), (size.1 & !1).max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_shrink_to_fit_and_never_grow() {
        for (size, limit, fitted) in [
            ((1280, 720), (1920, 1080), (1280, 720)),
            ((3840, 2160), (1920, 1080), (1920, 1080)),
            ((3440, 1440), (1920, 1080), (1920, 803)),
            ((1080, 1920), (1920, 1080), (607, 1080)),
            ((1920, 1080), (1280, 0), (1280, 720)),
            ((1920, 1080), (0, 0), (1920, 1080)),
            ((0, 0), (1920, 1080), (0, 0)),
        ] {
            assert_eq!(fit_within(size, limit), fitted, "{size:?} in {limit:?}");
        }
        assert_eq!(even((607, 1)), (606, 2));
    }
}
