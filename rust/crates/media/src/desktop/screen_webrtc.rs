//! Windows and Linux capture through libwebrtc.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use libwebrtc::desktop_capturer::{
    CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};

use crate::{
    share::{
        Capture, MAX_WINDOWS, Permission, ShareError, ShareEvent, ShareSink, ShareSource, SourceId,
        SourceKind, WindowInfo, preview, screen_name, window_name,
    },
    video::{BgraFrame, Picture, ShareProfile},
};

/// A preview that takes longer than this is left out.
const PREVIEW_WAIT: Duration = Duration::from_millis(400);
/// Stops a picker full of slow windows from taking forever.
const PREVIEWS_WAIT: Duration = Duration::from_secs(4);

/// Only Linux has a session where apps can't look for themselves.
fn portal() -> bool {
    cfg!(target_os = "linux") && super::super::is_wayland()
}

/// The portal answers long after the capturer has begun.
pub(super) fn asks_while_starting() -> bool {
    portal()
}

pub(super) fn permission(_: bool) -> Permission {
    if portal() {
        Permission::AskedEachTime
    } else {
        Permission::Granted
    }
}

pub(super) fn open_settings() -> Result<(), ShareError> {
    Err(ShareError::Failed(
        "this system has no screen recording permission".into(),
    ))
}

fn capturer(kind: DesktopCaptureSourceType, cursor: bool) -> Result<DesktopCapturer, ShareError> {
    let mut options = DesktopCapturerOptions::new(kind);
    options.set_include_cursor(cursor);
    DesktopCapturer::new(options)
        .ok_or_else(|| ShareError::Failed("the screen can't be captured here".into()))
}

pub(super) fn sources() -> Result<Vec<ShareSource>, ShareError> {
    if portal() {
        return Ok(vec![ShareSource {
            id: SourceId::SystemPicker,
            kind: SourceKind::Screen,
            name: "Choose a screen or window…".into(),
            preview: None,
        }]);
    }
    #[cfg(target_os = "linux")]
    super::super::x11::require_window_manager()?;
    let deadline = Instant::now() + PREVIEWS_WAIT;
    let mut found = vec![];
    let screens = capturer(DesktopCaptureSourceType::Screen, false)?;
    for (index, screen) in screens.get_source_list().into_iter().enumerate() {
        let (size, preview) = look(DesktopCaptureSourceType::Screen, screen.id(), deadline);
        found.push(ShareSource {
            id: SourceId::Screen(screen.id()),
            kind: SourceKind::Screen,
            name: screen_name(index, &screen.title(), size),
            preview,
        });
    }
    let windows = capturer(DesktopCaptureSourceType::Window, false)?;
    let mut offered = 0;
    for window in windows.get_source_list() {
        if offered == MAX_WINDOWS {
            break;
        }
        let (size, preview) = look(DesktopCaptureSourceType::Window, window.id(), deadline);
        // libwebrtc already leaves out minimised and, on Windows, our own.
        let title = window.title();
        let info = WindowInfo {
            title: &title,
            width: size.0,
            height: size.1,
            ours: title == "Aulora call",
            ..WindowInfo::default()
        };
        if let Some(name) = window_name(&info) {
            offered += 1;
            found.push(ShareSource {
                id: SourceId::Window(window.id()),
                kind: SourceKind::Window,
                name,
                preview,
            });
        }
    }
    Ok(found)
}

type Look = ((u32, u32), Option<Arc<BgraFrame>>);

/// One picture of a source, for its size and preview.
fn look(kind: DesktopCaptureSourceType, id: u64, deadline: Instant) -> Look {
    let nothing = ((0, 0), None);
    let Ok(mut capturer) = capturer(kind, false) else {
        return nothing;
    };
    let Some(source) = capturer
        .get_source_list()
        .into_iter()
        .find(|source| source.id() == id)
    else {
        return nothing;
    };
    let (tell, told) = mpsc::channel();
    capturer.start_capture(Some(source), move |frame| {
        if let Ok(frame) = frame {
            let size = (frame.width().max(0) as u32, frame.height().max(0) as u32);
            let small = preview(size.0, size.1, frame.stride() as usize, frame.data());
            let _ = tell.send((size, small.map(Arc::new)));
        }
    });
    let until = deadline.min(Instant::now() + PREVIEW_WAIT);
    while Instant::now() < until {
        capturer.capture_frame();
        if let Ok(found) = told.recv_timeout(Duration::from_millis(20)) {
            return found;
        }
    }
    nothing
}

struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

pub(super) fn start(
    source: SourceId,
    profile: ShareProfile,
    sink: ShareSink,
) -> Result<Capture, ShareError> {
    let running = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&running);
    let (tell, told) = mpsc::channel();
    thread::Builder::new()
        .name("aulora-share".into())
        .spawn(move || {
            // The capturer belongs to the thread that starts it.
            let started = begin(source, sink);
            let mut run = match started {
                Ok(run) => run,
                Err(error) => {
                    let _ = tell.send(Err(error));
                    return;
                }
            };
            let _ = tell.send(Ok(()));
            let period = Duration::from_secs(1) / profile.frame_rate.max(1);
            let mut next = Instant::now();
            while flag.load(Ordering::Relaxed) && !run.over.load(Ordering::Relaxed) {
                run.capturer.capture_frame();
                next += period;
                match next.checked_duration_since(Instant::now()) {
                    Some(wait) => thread::sleep(wait),
                    // Capturing takes longer than a frame: don't pile up debt.
                    None => next = Instant::now(),
                }
            }
        })
        .map_err(|error| ShareError::Failed(error.to_string()))?;
    told.recv()
        .map_err(|error| ShareError::Failed(error.to_string()))??;
    Ok(Box::new(Running(running)))
}

struct Run {
    capturer: DesktopCapturer,
    over: Arc<AtomicBool>,
}

fn begin(source: SourceId, sink: ShareSink) -> Result<Run, ShareError> {
    let (kind, id) = match source {
        SourceId::Screen(id) => (DesktopCaptureSourceType::Screen, Some(id)),
        SourceId::Window(id) => (DesktopCaptureSourceType::Window, Some(id)),
        #[cfg(target_os = "linux")]
        SourceId::SystemPicker => (DesktopCaptureSourceType::Generic, None),
        #[cfg(not(target_os = "linux"))]
        SourceId::SystemPicker => return Err(ShareError::Gone),
    };
    #[cfg(target_os = "linux")]
    if id.is_some() {
        super::super::x11::survive_errors()?;
    }
    let mut capturer = capturer(kind, true)?;
    let chosen = match id {
        None => None,
        Some(id) => Some(
            capturer
                .get_source_list()
                .into_iter()
                .find(|source| source.id() == id)
                .ok_or(ShareError::Gone)?,
        ),
    };
    let picked = chosen.is_some();
    let over = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&over);
    let sink = Mutex::new(sink);
    capturer.start_capture(chosen, move |frame| {
        let mut sink = sink.lock().unwrap_or_else(|error| error.into_inner());
        match frame {
            Ok(frame) if frame.width() > 0 && frame.height() > 0 => {
                sink(ShareEvent::Picture(Picture::Bgra {
                    width: frame.width() as u32,
                    height: frame.height() as u32,
                    stride: frame.stride() as usize,
                    data: frame.data(),
                }));
            }
            // Nothing new, or the portal is still waiting for an answer.
            Ok(_) | Err(CaptureError::Temporary) => {}
            Err(CaptureError::Permanent) => {
                if !ended.swap(true, Ordering::Relaxed) {
                    sink(ShareEvent::Ended(if picked {
                        ShareError::Gone
                    } else {
                        ShareError::Cancelled
                    }));
                }
            }
        }
    });
    Ok(Run { capturer, over })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_that_is_gone_is_an_error_not_a_blank_share() {
        let sink: ShareSink = Box::new(|_| {});
        let result = begin(SourceId::Window(u64::MAX), sink);
        assert!(result.is_err());
    }

    /// CI runs this under Xvfb with a window manager and one window.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs an X server with a visible window"]
    fn x11_screens_and_windows_are_listed_with_previews_and_captured() {
        let sources = sources().unwrap();
        let kinds: Vec<_> = sources.iter().map(|source| source.kind).collect();
        assert!(kinds.contains(&SourceKind::Screen), "{sources:?}");
        assert!(kinds.contains(&SourceKind::Window), "{sources:?}");
        for source in &sources {
            let preview = source.preview.as_ref().expect("a preview");
            assert!(preview.width <= 320 && preview.height <= 180);
            let (tell, told) = mpsc::channel();
            let profile = crate::video::share_profile(
                crate::settings::ShareResolution::P1080,
                30,
                crate::control::VideoCodec::Vp9,
            );
            let capture = start(
                source.id,
                profile,
                Box::new(move |event| {
                    if let ShareEvent::Picture(picture) = event {
                        let _ = tell.send(picture.size());
                    }
                }),
            )
            .unwrap();
            for _ in 0..3 {
                let size = told.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(size.0 > 0 && size.1 > 0);
            }
            drop(capture);
        }
    }

    /// CI runs this under Xvfb with a window but without a window manager.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs an X server without a window manager"]
    fn bare_server_is_an_error_not_a_crash() {
        match sources() {
            Err(ShareError::Failed(reason)) => assert!(reason.contains("window manager")),
            other => panic!("{other:?}"),
        }
        // Past that check it still must not end the process.
        let windows = capturer(DesktopCaptureSourceType::Window, false).unwrap();
        assert!(windows.get_source_list().is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs an X server with a window manager"]
    fn x11_windows_may_close_while_they_are_listed_or_shared() {
        use std::process::{Child, Command};

        let open = || -> Child {
            Command::new("xclock")
                .args(["-title", "Closing"])
                .spawn()
                .unwrap()
        };
        let close = |mut clock: Child| {
            clock.kill().unwrap();
            clock.wait().unwrap();
        };
        super::super::super::x11::survive_errors().unwrap();
        let list = || {
            capturer(DesktopCaptureSourceType::Window, false)
                .unwrap()
                .get_source_list()
        };
        let churn = thread::spawn(move || {
            for index in 0..60 {
                let clock = open();
                thread::sleep(Duration::from_millis(40 + index % 7 * 15));
                close(clock);
            }
        });
        let mut seen = 0;
        while !churn.is_finished() {
            for window in list() {
                seen += usize::from(window.title() == "Closing");
                let soon = Instant::now() + Duration::from_millis(30);
                look(DesktopCaptureSourceType::Window, window.id(), soon);
            }
        }
        churn.join().unwrap();
        assert!(seen > 0, "no window was open while listing");

        let clock = open();
        let deadline = Instant::now() + Duration::from_secs(5);
        let id = loop {
            let found = list()
                .into_iter()
                .find(|window| window.title() == "Closing");
            if let Some(window) = found {
                break window.id();
            }
            assert!(Instant::now() < deadline, "the window never came");
            thread::sleep(Duration::from_millis(50));
        };
        let (tell, told) = mpsc::channel();
        let profile = crate::video::share_profile(
            crate::settings::ShareResolution::P720,
            30,
            crate::control::VideoCodec::Vp9,
        );
        let sink: ShareSink = Box::new(move |event| {
            let _ = tell.send(match event {
                ShareEvent::Picture(_) => None,
                ShareEvent::Ended(error) => Some(error),
            });
        });
        let _capture = start(SourceId::Window(id), profile, sink).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(told.recv_timeout(wait), Ok(None), "a picture first");
        close(clock);
        let ended = std::iter::from_fn(|| told.recv_timeout(wait).ok())
            .flatten()
            .next();
        assert_eq!(ended, Some(ShareError::Gone));
    }
}
