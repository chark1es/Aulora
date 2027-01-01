//! Sharing a screen or window (V08, D09), behind a trait for each system.

use std::{fmt, sync::Arc};

use crate::{
    audio::{AudioSink, device::Broken},
    video::{BgraFrame, Picture, ShareProfile},
};

/// Previews are at most this large.
pub const PREVIEW: (u32, u32) = (320, 180);
/// A picker with more windows would be slow to open.
pub const MAX_WINDOWS: usize = 48;
/// Smaller windows are helpers that nobody means to share.
const MIN_WINDOW: (u32, u32) = (100, 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Screen,
    Window,
}

/// A screen or window, by the system's own number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceId {
    Screen(u64),
    Window(u64),
    /// Let the system ask: the only way on Wayland.
    SystemPicker,
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Screen(id) => write!(f, "screen:{id}"),
            Self::Window(id) => write!(f, "window:{id}"),
            Self::SystemPicker => f.write_str("system"),
        }
    }
}

impl std::str::FromStr for SourceId {
    type Err = ShareError;
    fn from_str(text: &str) -> Result<Self, ShareError> {
        if text == "system" {
            return Ok(Self::SystemPicker);
        }
        let (kind, id) = text.split_once(':').ok_or(ShareError::Gone)?;
        let id = id.parse().map_err(|_| ShareError::Gone)?;
        match kind {
            "screen" => Ok(Self::Screen(id)),
            "window" => Ok(Self::Window(id)),
            _ => Err(ShareError::Gone),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ShareSource {
    pub id: SourceId,
    pub kind: SourceKind,
    pub name: String,
    pub preview: Option<Arc<BgraFrame>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    /// The person can grant it in the system's settings.
    Denied {
        can_open_settings: bool,
    },
    /// The system asks by itself each time.
    AskedEachTime,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShareError {
    #[error("that screen or window is no longer there")]
    Gone,
    #[error("Aulora isn't allowed to record the screen")]
    Denied,
    /// The person closed the system's picker.
    #[error("nothing was shared")]
    Cancelled,
    /// One person shares at a time, and the newest share wins.
    #[error("someone else is sharing now")]
    Replaced,
    /// The connection was lost, or the call moved to a new room.
    #[error("the call has a new connection")]
    Disconnected,
    #[error("{0}")]
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemAudio {
    /// Everything but Aulora, so nobody hears themselves.
    WithoutCall,
    /// The system can't leave Aulora out: others may hear themselves faintly.
    WithCall,
    Unsupported,
}

pub enum ShareEvent<'a> {
    Picture(Picture<'a>),
    /// It stopped by itself: the window closed, or the system ended it.
    Ended(ShareError),
}

/// Called from a capture thread.
pub type ShareSink = Box<dyn FnMut(ShareEvent<'_>) + Send>;
/// Dropping it stops the capture.
pub type Capture = Box<dyn Send>;

/// The system's sound while it is recorded. Dropping `keep` stops it.
pub struct SystemSound {
    pub kind: SystemAudio,
    /// Set once no more sound comes, for example because the output is gone.
    pub broken: Broken,
    pub keep: Capture,
}

/// Screens, windows and system sound. Every method may block for a while.
pub trait ShareHost: Send + Sync + 'static {
    /// `ask` lets the system show its own prompt.
    fn permission(&self, ask: bool) -> Permission;
    fn open_settings(&self) -> Result<(), ShareError>;
    /// Screens, then windows, with previews. On Wayland just the system picker.
    fn sources(&self) -> Result<Vec<ShareSource>, ShareError>;
    /// Whether [`Self::start`] with [`SourceId::SystemPicker`] comes back while the system still
    /// asks the person. Then the first picture is their yes, and [`ShareError::Cancelled`] is
    /// their no.
    fn asks_while_starting(&self) -> bool {
        false
    }
    fn start(
        &self,
        source: SourceId,
        profile: ShareProfile,
        sink: ShareSink,
    ) -> Result<Capture, ShareError>;
    fn system_audio(&self) -> SystemAudio;
    /// Sends 10 ms frames of 48 kHz stereo.
    fn start_audio(&self, sink: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError>;
}

/// What a system says about a window, before deciding whether to offer it.
#[derive(Clone, Debug, Default)]
pub struct WindowInfo<'a> {
    pub title: &'a str,
    pub app: &'a str,
    /// Zero when the system doesn't say.
    pub width: u32,
    pub height: u32,
    pub minimized: bool,
    /// Sharing our own window would show the call inside the call.
    pub ours: bool,
}

/// The name to show, or `None` for a window that nobody would pick.
pub fn window_name(window: &WindowInfo<'_>) -> Option<String> {
    let sized = window.width > 0 && window.height > 0;
    if window.ours
        || window.minimized
        || sized && (window.width < MIN_WINDOW.0 || window.height < MIN_WINDOW.1)
    {
        return None;
    }
    match (window.title.trim(), window.app.trim()) {
        ("", "") => None,
        (title, "") => Some(title.into()),
        ("", app) => Some(app.into()),
        (title, app) if title.contains(app) => Some(title.into()),
        (title, app) => Some(format!("{title} · {app}")),
    }
}

pub fn screen_name(index: usize, title: &str, size: (u32, u32)) -> String {
    let title = title.trim();
    let name = if title.is_empty() {
        format!("Screen {}", index + 1)
    } else {
        title.into()
    };
    match size {
        (0, _) | (_, 0) => name,
        (width, height) => format!("{name} ({width}×{height})"),
    }
}

/// A preview, averaged down so that text stays recognisable. The fourth byte is
/// ignored: Windows leaves it unset.
pub fn preview(width: u32, height: u32, stride: usize, data: &[u8]) -> Option<BgraFrame> {
    let (out_width, out_height) = crate::video::fit_within((width, height), PREVIEW);
    if out_width == 0 || out_height == 0 || stride < width as usize * 4 {
        return None;
    }
    if data.len() < stride * (height as usize - 1) + width as usize * 4 {
        return None;
    }
    let mut out = BgraFrame {
        width: out_width,
        height: out_height,
        data: Vec::with_capacity((out_width * out_height * 4) as usize),
    };
    // Four samples across each source block are enough at this size.
    let spread = |index: u32, count: u32, size: u32| {
        [1_u64, 3, 5, 7].map(|part| {
            ((u64::from(index) * 8 + part) * u64::from(size) / (u64::from(count) * 8)) as usize
        })
    };
    for y in 0..out_height {
        let rows = spread(y, out_height, height);
        for x in 0..out_width {
            let columns = spread(x, out_width, width);
            let mut sum = [0_u32; 3];
            for row in rows {
                for column in columns {
                    let at = row * stride + column * 4;
                    for (sum, value) in sum.iter_mut().zip(&data[at..at + 3]) {
                        *sum += u32::from(*value);
                    }
                }
            }
            let [blue, green, red] = sum.map(|sum| (sum / 16) as u8);
            out.data.extend([blue, green, red, 255]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_ids_round_trip_and_reject_anything_else() {
        for id in [
            SourceId::Screen(7),
            SourceId::Window(42),
            SourceId::SystemPicker,
        ] {
            assert_eq!(id.to_string().parse(), Ok(id));
        }
        for text in ["", "screen", "screen:", "tab:3", "screen:-1", ":4"] {
            assert_eq!(text.parse::<SourceId>(), Err(ShareError::Gone), "{text}");
        }
    }

    #[test]
    fn helper_windows_and_our_own_are_not_offered() {
        let window = WindowInfo {
            title: "Budget",
            app: "Sheets",
            width: 800,
            height: 600,
            ..WindowInfo::default()
        };
        assert_eq!(window_name(&window).unwrap(), "Budget · Sheets");
        let hidden = [
            WindowInfo {
                ours: true,
                ..window.clone()
            },
            WindowInfo {
                minimized: true,
                ..window.clone()
            },
            WindowInfo {
                width: 40,
                ..window.clone()
            },
            WindowInfo {
                title: " ",
                app: "",
                ..window.clone()
            },
        ];
        assert!(hidden.iter().all(|window| window_name(window).is_none()));
        let unsized_window = WindowInfo {
            width: 0,
            height: 0,
            title: "Budget - Sheets",
            ..window
        };
        assert_eq!(window_name(&unsized_window).unwrap(), "Budget - Sheets");
        assert_eq!(screen_name(1, "", (1920, 1080)), "Screen 2 (1920×1080)");
    }

    #[test]
    fn previews_shrink_and_ignore_alpha() {
        let stride = 1920 * 4 + 64;
        let mut data = vec![0; stride * 1080];
        for row in data.chunks_exact_mut(stride) {
            for pixel in row[..1920 * 4].as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&[40, 120, 200, 0]);
            }
        }
        let small = preview(1920, 1080, stride, &data).unwrap();
        assert_eq!((small.width, small.height), (320, 180));
        assert!(
            small
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [40, 120, 200, 255])
        );
        assert!(preview(1920, 1080, stride, &data[..100]).is_none());
        assert!(preview(0, 0, 0, &[]).is_none());
    }
}
