//! Cameras through nokhwa: AVFoundation, Media Foundation and V4L2.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use nokhwa::{
    Camera,
    utils::{ApiBackend, CameraFormat, FrameFormat, RequestedFormat, RequestedFormatType},
};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use crate::{
    audio::device::{Broken, Device, DeviceError},
    camera::{CameraHost, CameraSink, OpenCamera},
    video::{I420Frame, Layer},
};

/// How long a person may take to answer the system's question.
const ASKING: Duration = Duration::from_secs(120);
/// Pictures that fail in a row before the camera counts as gone.
const PATIENCE: u32 = 30;

const FORMATS: [FrameFormat; 3] = [FrameFormat::NV12, FrameFormat::YUYV, FrameFormat::MJPEG];

pub struct SystemCameras;

fn failed(error: impl std::fmt::Display) -> DeviceError {
    let text = error.to_string();
    if text.contains("ermission") || text.contains("denied") {
        DeviceError::Denied
    } else if text.contains("busy") {
        DeviceError::Busy
    } else {
        DeviceError::Failed(text)
    }
}

/// A camera's stable name where it has one, else its number.
fn device_id(info: &nokhwa::utils::CameraInfo) -> String {
    match info.misc() {
        misc if misc.is_empty() => info.index().to_string(),
        misc => misc,
    }
}

/// The mode to use: close in size, then fast enough, then cheap to decode.
fn choose(modes: &[CameraFormat], wanted: Layer) -> Option<CameraFormat> {
    let cost = |format| match format {
        FrameFormat::NV12 => Some(0),
        FrameFormat::YUYV => Some(1),
        FrameFormat::MJPEG => Some(2),
        _ => None,
    };
    modes
        .iter()
        .filter_map(|mode| {
            let (width, height) = (mode.width(), mode.height());
            // Too small looks worse than too large.
            let missing =
                wanted.width.saturating_sub(width) * 4 + wanted.height.saturating_sub(height) * 4;
            let extra = width.saturating_sub(wanted.width) + height.saturating_sub(wanted.height);
            let slow = wanted.frame_rate.saturating_sub(mode.frame_rate());
            let fast = mode.frame_rate().saturating_sub(wanted.frame_rate);
            Some(((missing + extra, slow, fast, cost(mode.format())?), *mode))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, mode)| mode)
}

/// Turns one picture into planar YUV. Returns false if it was damaged.
fn decode(format: FrameFormat, size: (u32, u32), data: &[u8], out: &mut I420Frame) -> bool {
    let (width, height) = size;
    match format {
        FrameFormat::NV12 => out.read_nv12(width, height, data),
        FrameFormat::YUYV => out.read_yuyv(width, height, data),
        FrameFormat::MJPEG => {
            let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
            let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
            let Ok(pixels) = decoder.decode() else {
                return false;
            };
            decoder.info().is_some_and(|info| {
                out.read_rgb(
                    u32::from(info.width),
                    u32::from(info.height),
                    &pixels,
                    3,
                    [0, 1, 2],
                )
            })
        }
        _ => false,
    }
}

fn allowed() -> bool {
    if nokhwa::nokhwa_check() {
        return true;
    }
    let (answer, answered) = mpsc::channel();
    nokhwa::nokhwa_initialize(move |granted| {
        let _ = answer.send(granted);
    });
    answered.recv_timeout(ASKING).unwrap_or(false)
}

fn open(id: Option<&str>, size: Layer) -> Result<Camera, DeviceError> {
    let cameras = nokhwa::query(ApiBackend::Auto).map_err(failed)?;
    // A camera that was unplugged falls back to the first, as microphones do.
    let index = cameras
        .iter()
        .find(|info| id.is_some_and(|id| device_id(info) == id))
        .or(cameras.first())
        .map(|info| info.index().clone())
        .ok_or(DeviceError::Missing)?;
    let any =
        RequestedFormat::with_formats(RequestedFormatType::AbsoluteHighestFrameRate, &FORMATS);
    let mut camera = Camera::new(index, any).map_err(failed)?;
    let modes = camera.compatible_camera_formats().map_err(failed)?;
    if let Some(mode) = choose(&modes, size) {
        let exact = [mode.format()];
        camera
            .set_camera_requset(RequestedFormat::with_formats(
                RequestedFormatType::Exact(mode),
                &exact,
            ))
            .map_err(failed)?;
    }
    camera.open_stream().map_err(failed)?;
    Ok(camera)
}

struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        // The thread closes the camera after the picture it is waiting for.
        self.0.store(false, Ordering::Relaxed);
    }
}

impl CameraHost for SystemCameras {
    fn devices(&self) -> Vec<Device> {
        nokhwa::query(ApiBackend::Auto)
            .unwrap_or_default()
            .iter()
            .map(|info| Device {
                id: device_id(info),
                name: info.human_name(),
            })
            .collect()
    }

    fn open(
        &self,
        id: Option<&str>,
        size: Layer,
        mut sink: CameraSink,
    ) -> Result<OpenCamera, DeviceError> {
        if !allowed() {
            return Err(DeviceError::Denied);
        }
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);
        let broken = Broken::default();
        let gone = broken.clone();
        let id = id.map(str::to_owned);
        let (tell, told) = mpsc::channel();
        // The camera is opened, read and closed on one thread, which COM needs.
        thread::Builder::new()
            .name("aulora-camera".into())
            .spawn(move || {
                let mut camera = match open(id.as_deref(), size) {
                    Ok(camera) => camera,
                    Err(error) => {
                        let _ = tell.send(Err(error));
                        return;
                    }
                };
                let _ = tell.send(Ok(()));
                let mut frame = I420Frame::default();
                let mut failures = 0;
                while flag.load(Ordering::Relaxed) && failures < PATIENCE {
                    let good = camera.frame().is_ok_and(|picture| {
                        let size = picture.resolution();
                        decode(
                            picture.source_frame_format(),
                            (size.width(), size.height()),
                            picture.buffer(),
                            &mut frame,
                        )
                    });
                    if good {
                        failures = 0;
                        sink(&mut frame);
                    } else {
                        failures += 1;
                    }
                }
                let _ = camera.stop_stream();
                gone.set();
            })
            .map_err(failed)?;
        told.recv().map_err(failed)??;
        Ok(OpenCamera {
            broken,
            keep: Box::new(Running(running)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Layer = Layer {
        width: 1280,
        height: 720,
        frame_rate: 30,
        bitrate: 0,
    };

    fn mode(width: u32, height: u32, format: FrameFormat, rate: u32) -> CameraFormat {
        CameraFormat::new_from(width, height, format, rate)
    }

    #[test]
    fn the_right_size_at_full_speed_beats_an_easy_format() {
        // What a common USB camera offers.
        let modes = [
            mode(1280, 720, FrameFormat::YUYV, 10),
            mode(1280, 720, FrameFormat::MJPEG, 30),
            mode(1920, 1080, FrameFormat::MJPEG, 30),
            mode(640, 480, FrameFormat::YUYV, 30),
            mode(1280, 720, FrameFormat::GRAY, 30),
        ];
        assert_eq!(choose(&modes, HD), Some(modes[1]));
        assert_eq!(
            choose(&modes[2..], HD),
            Some(modes[2]),
            "larger before smaller"
        );
        let easy = mode(1280, 720, FrameFormat::NV12, 30);
        assert_eq!(choose(&[modes[1], easy], HD), Some(easy));
        assert_eq!(choose(&modes[4..], HD), None);
    }

    #[test]
    fn a_damaged_picture_is_skipped() {
        let mut out = I420Frame::default();
        assert!(!decode(
            FrameFormat::MJPEG,
            (64, 64),
            &[0xff, 0xd8, 1, 2],
            &mut out
        ));
        assert!(!decode(FrameFormat::YUYV, (64, 64), &[0; 10], &mut out));
        assert!(!decode(FrameFormat::GRAY, (1, 1), &[0; 10], &mut out));
        assert!(decode(FrameFormat::NV12, (4, 2), &[100; 12], &mut out));
    }
}
