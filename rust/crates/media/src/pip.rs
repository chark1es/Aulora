//! The always-on-top call window (D10): where it goes and when it shows. The
//! app shell makes the window and draws it.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

const FILE: &str = "pip-window.json";
/// Logical pixels.
pub const MIN_SIZE: (f64, f64) = (240.0, 160.0);
pub const MAX_SIZE: (f64, f64) = (800.0, 600.0);
pub const DEFAULT_SIZE: (f64, f64) = (360.0, 240.0);
const MARGIN: f64 = 20.0;
/// How close an edge has to be to pull the window in, in physical pixels.
const SNAP: i32 = 24;
/// How long the window has to rest before it snaps and is remembered.
pub const SETTLE_MS: u64 = 350;

/// Physical pixels. Screens left of or above the main one are negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width as i32).contains(&x)
            && (self.y..self.y + self.height as i32).contains(&y)
    }

    /// The furthest the window's corner may go and still fit.
    fn limit(&self, size: (u32, u32)) -> (i32, i32) {
        (
            (self.x + self.width as i32 - size.0 as i32).max(self.x),
            (self.y + self.height as i32 - size.1 as i32).max(self.y),
        )
    }
}

/// A screen without its menu bar and dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub work_area: Area,
    pub scale: f64,
}

/// A remembered place. The position is physical and the size logical, as in
/// 1.x, whose file this reads.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: f64,
    pub height: f64,
}

impl Geometry {
    fn physical(&self, scale: f64) -> (u32, u32) {
        (
            (self.width * scale).round() as u32,
            (self.height * scale).round() as u32,
        )
    }

    /// `None` when there is nothing usable. A damaged file must never keep the
    /// window from opening.
    pub fn read(directory: &Path) -> Option<Self> {
        let text = fs::read_to_string(directory.join(FILE)).ok()?;
        let geometry: Self = serde_json::from_str(&text).ok()?;
        let sane = |side: f64| side > 0.0 && side < 10_000.0;
        (sane(geometry.width) && sane(geometry.height)).then_some(geometry)
    }

    pub fn write(&self, directory: &Path) -> io::Result<()> {
        fs::create_dir_all(directory)?;
        let path = directory.join(FILE);
        // Renamed into place, so a half-written file is never read back.
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec(self)?)?;
        fs::rename(&temporary, &path)
    }
}

pub fn clamp_size(width: f64, height: f64) -> (f64, f64) {
    let clamp = |value: f64, min: f64, max: f64| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            min
        }
    };
    (
        clamp(width, MIN_SIZE.0, MAX_SIZE.0),
        clamp(height, MIN_SIZE.1, MAX_SIZE.1),
    )
}

/// Where to open: the remembered place if its screen is still there, else the
/// bottom right corner of the screen that Aulora is on. `screens` starts with
/// that one.
pub fn open_at(saved: Option<Geometry>, screens: &[Screen]) -> Option<Geometry> {
    let home = screens.first()?;
    let (width, height) = saved.map_or(DEFAULT_SIZE, |saved| clamp_size(saved.width, saved.height));
    let mut geometry = Geometry {
        x: 0,
        y: 0,
        width,
        height,
    };
    let screen = match saved {
        Some(saved) => {
            (geometry.x, geometry.y) = (saved.x, saved.y);
            screens
                .iter()
                .find(|screen| screen.work_area.contains(saved.x, saved.y))
                .unwrap_or(home)
        }
        None => {
            let margin = (MARGIN * home.scale).round() as i32;
            let limit = home.work_area.limit(geometry.physical(home.scale));
            (geometry.x, geometry.y) = (limit.0 - margin, limit.1 - margin);
            home
        }
    };
    let limit = screen.work_area.limit(geometry.physical(screen.scale));
    geometry.x = geometry.x.clamp(screen.work_area.x, limit.0);
    geometry.y = geometry.y.clamp(screen.work_area.y, limit.1);
    Some(geometry)
}

/// Pulls each side to a nearby edge of the screen.
pub fn snap(geometry: Geometry, screen: &Screen) -> Geometry {
    let area = screen.work_area;
    let limit = area.limit(geometry.physical(screen.scale));
    let pull = |at: i32, low: i32, high: i32| {
        if at.abs_diff(low) <= SNAP as u32 {
            low
        } else if at.abs_diff(high) <= SNAP as u32 {
            high
        } else {
            at
        }
    };
    Geometry {
        x: pull(geometry.x, area.x, limit.0),
        y: pull(geometry.y, area.y, limit.1),
        ..geometry
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// A window of its own above all others.
    Window,
    /// Wayland gives apps no dependable way to stay on top, so the call stays
    /// docked inside the main window.
    Dock,
}

/// Whether the call window shows, and the debounce for remembering its place.
/// Closing it never ends the call.
#[derive(Debug)]
pub struct CallWindow {
    surface: Surface,
    open: bool,
    moved_at: Option<u64>,
}

impl CallWindow {
    pub fn new(surface: Surface) -> Self {
        Self {
            surface,
            open: false,
            moved_at: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Returns whether to make a window. An open one should be focused instead.
    pub fn open(&mut self, in_call: bool) -> bool {
        let make = in_call && self.surface == Surface::Window && !self.open;
        self.open |= make;
        make
    }

    /// The person closed it, or the window manager did.
    pub fn closed(&mut self) {
        self.open = false;
        self.moved_at = None;
    }

    /// Returns whether to close the window.
    pub fn call_ended(&mut self) -> bool {
        let was_open = self.open;
        self.closed();
        was_open
    }

    pub fn moved(&mut self, now: u64) {
        if self.open {
            self.moved_at = Some(now);
        }
    }

    /// True once, when the window has come to rest: snap it and remember it.
    pub fn settled(&mut self, now: u64) -> bool {
        self.moved_at.take_if(|at| now >= *at + SETTLE_MS).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Screen = Screen {
        work_area: Area {
            x: 0,
            y: 25,
            width: 1920,
            height: 1055,
        },
        scale: 1.0,
    };
    const LEFT: Screen = Screen {
        work_area: Area {
            x: -2560,
            y: 0,
            width: 2560,
            height: 1600,
        },
        scale: 2.0,
    };

    fn at(x: i32, y: i32) -> Geometry {
        Geometry {
            x,
            y,
            width: 360.0,
            height: 240.0,
        }
    }

    #[test]
    fn it_opens_in_the_corner_or_where_it_was() {
        assert_eq!(open_at(None, &[MAIN]), Some(at(1540, 820)));
        assert_eq!(open_at(None, &[LEFT]), Some(at(-760, 1080)));
        let saved = Some(at(-2000, 100));
        assert_eq!(open_at(saved, &[MAIN, LEFT]), saved);
        assert_eq!(open_at(saved, &[]), None);
    }

    #[test]
    fn a_place_on_a_screen_that_is_gone_is_brought_back() {
        assert_eq!(open_at(Some(at(-2000, 100)), &[MAIN]), Some(at(0, 100)));
        assert_eq!(
            open_at(Some(at(5_000, 5_000)), &[MAIN]),
            Some(at(1560, 840))
        );
        let tiny = Screen {
            work_area: Area {
                x: 100,
                y: 50,
                width: 200,
                height: 100,
            },
            scale: 1.0,
        };
        assert_eq!(open_at(None, &[tiny]), Some(at(100, 50)));
    }

    #[test]
    fn each_side_snaps_by_itself() {
        assert_eq!(snap(at(1550, 500), &MAIN), at(1560, 500));
        assert_eq!(snap(at(8, 30), &MAIN), at(0, 25));
        assert_eq!(snap(at(700, 500), &MAIN), at(700, 500));
        // On a screen at 200% the window is twice as many pixels wide.
        assert_eq!(snap(at(-730, 1110), &LEFT), at(-720, 1120));
    }

    #[test]
    fn it_remembers_its_place_and_survives_a_damaged_file() {
        let directory =
            std::env::temp_dir().join(format!("aulora-call-window-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        assert_eq!(Geometry::read(&directory), None);
        at(120, 240).write(&directory).unwrap();
        assert_eq!(Geometry::read(&directory), Some(at(120, 240)));
        for text in ["", "{", r#"{"x":0,"y":0,"width":-2,"height":10}"#] {
            fs::write(directory.join(FILE), text).unwrap();
            assert_eq!(Geometry::read(&directory), None, "{text}");
        }
        fs::remove_dir_all(&directory).unwrap();
        assert_eq!(clamp_size(f64::NAN, 9_000.0), (MIN_SIZE.0, MAX_SIZE.1));
    }

    #[test]
    fn it_follows_the_call_but_never_controls_it() {
        let mut window = CallWindow::new(Surface::Window);
        assert!(!window.open(false), "no call, no window");
        assert!(window.open(true));
        assert!(!window.open(true), "focus the open one");
        window.moved(100);
        window.moved(300);
        assert!(!window.settled(600));
        assert!(window.settled(650));
        assert!(!window.settled(700), "once");
        window.closed();
        assert!(!window.call_ended());
        assert!(window.open(true));
        assert!(window.call_ended());
        assert!(!CallWindow::new(Surface::Dock).open(true));
    }
}
