//! What the desktop app remembers between launches: the chosen theme, each
//! window's size and place and the workspace layout. Nothing private belongs
//! here.
use aulora_tokens::Theme;
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// The app's own name in the system. 1.x has the same, and keeps files in that folder.
const NAMESPACE: &str = "dev.spwnd.aulora";
/// Ours are in a folder inside of it. So neither version writes over the other's, and
/// whoever goes back to 1.x finds everything as it was.
const OWN: &str = "2";

/// The file holding the theme choice.
pub struct ThemeFile {
    dir: PathBuf,
}

impl ThemeFile {
    /// `None` for a diagnostic or qualification run, which must neither read
    /// nor change the reader's choice, and when there is no config directory.
    pub fn for_this_run() -> Option<Self> {
        Some(Self { dir: run_dir()? })
    }

    /// The saved choice, or the default when nothing was saved. Fails when
    /// the file is unreadable or doesn't name a theme.
    pub fn load(&self) -> io::Result<Theme> {
        // Longer than any valid file.
        let Some(saved) = read(&self.dir.join("theme"), 63)? else {
            return Ok(Theme::default());
        };
        match saved.trim() {
            "dark" => Ok(Theme::Dark),
            "light" => Ok(Theme::Light),
            "system" => Ok(Theme::System),
            _ => Err(invalid("not a known theme")),
        }
    }

    /// Whether somebody has chosen one, also if it can't be read now.
    pub fn is_saved(&self) -> bool {
        self.dir.join("theme").exists()
    }

    pub fn save(&self, theme: Theme) -> io::Result<()> {
        let name = match theme {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::System => "system",
        };
        replace(&self.dir, "theme", &format!("{name}\n"))
    }
}

/// How this computer shows notices, as the interface hands it over. It holds nothing private.
pub struct NoticesFile {
    dir: PathBuf,
}

impl NoticesFile {
    /// `None` in the same cases as [`ThemeFile::for_this_run`].
    pub fn for_this_run() -> Option<Self> {
        Some(Self { dir: run_dir()? })
    }

    /// For tests, which must stay out of the real config directory.
    pub fn in_dir(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Nothing if nothing was saved.
    pub fn load(&self) -> io::Result<Option<String>> {
        read(&self.dir.join("notices"), 4 * 1024)
    }

    pub fn save(&self, settings: &str) -> io::Result<()> {
        replace(&self.dir, "notices", settings)
    }
}

/// Longer than every command with a shortcut of its own.
const MAX_SETTINGS: usize = 8 * 1024;

/// The preferences every window shares, as the interface hands them over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedSettings {
    /// Percent of the design size.
    pub text_size: u16,
    pub reduce_motion: bool,
    pub quit_on_close: bool,
    /// One `command chord` line for each changed shortcut.
    pub keys: String,
}

impl Default for SavedSettings {
    fn default() -> Self {
        Self {
            text_size: 100,
            reduce_motion: false,
            quit_on_close: false,
            keys: String::new(),
        }
    }
}

/// One `name value` line for each preference. A line that is damaged or from
/// another version keeps its default and leaves the others alone.
pub struct SettingsFile {
    dir: PathBuf,
}

impl SettingsFile {
    /// `None` in the same cases as [`ThemeFile::for_this_run`].
    pub fn for_this_run() -> Option<Self> {
        Some(Self { dir: run_dir()? })
    }

    pub fn load(&self) -> io::Result<SavedSettings> {
        let mut settings = SavedSettings::default();
        let Some(saved) = read(&self.dir.join("settings"), MAX_SETTINGS)? else {
            return Ok(settings);
        };
        for (name, value) in saved.lines().filter_map(|line| line.split_once(' ')) {
            match name {
                "text-size" => {
                    settings.text_size = value.parse().unwrap_or(settings.text_size);
                }
                "reduce-motion" => settings.reduce_motion = value == "true",
                "quit-on-close" => settings.quit_on_close = value == "true",
                "key" => {
                    settings.keys.push_str(value);
                    settings.keys.push('\n');
                }
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save(&self, settings: &SavedSettings) -> io::Result<()> {
        let mut contents = format!(
            "text-size {}\nreduce-motion {}\nquit-on-close {}\n",
            settings.text_size, settings.reduce_motion, settings.quit_on_close
        );
        for key in settings.keys.lines() {
            contents.push_str(&format!("key {key}\n"));
        }
        if contents.len() > MAX_SETTINGS {
            return Err(invalid("settings too long"));
        }
        replace(&self.dir, "settings", &contents)
    }
}

/// Bound the number of native windows a file can open at launch.
pub const MAX_WINDOWS: usize = 8;
/// The longest layout that is saved or read, in bytes.
pub const MAX_LAYOUT: usize = 64 * 1024;
/// Longer than any valid first line.
const MAX_HEADER: usize = 64;
/// The longest window side, so a damaged file can't ask for a huge surface.
const MAX_SIDE: u32 = 16_384;
/// The furthest a window can be from its display's corner, on either axis.
const MAX_OFFSET: i32 = 65_536;

/// Where a window's top left corner was on its display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedPlace {
    /// Logical pixels from the display's top left corner. Negative when the
    /// window hangs over the left or top edge.
    pub x: i32,
    pub y: i32,
    /// Tells the displays of one computer apart. Too short to identify a
    /// display anywhere else.
    pub display: u16,
}

impl SavedPlace {
    /// `None` when the offsets are too far away to be worth restoring.
    pub fn new(x: f32, y: f32, display: u16) -> Option<Self> {
        let place = Self {
            x: x.round() as i32,
            y: y.round() as i32,
            display,
        };
        (x.is_finite() && y.is_finite() && place.valid()).then_some(place)
    }

    fn valid(&self) -> bool {
        let offset = -MAX_OFFSET..=MAX_OFFSET;
        offset.contains(&self.x) && offset.contains(&self.y)
    }
}

/// How a window filled its display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SavedState {
    #[default]
    Windowed,
    Maximized,
    FullScreen,
}

/// The window as it was last left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedWindow {
    /// Logical pixels, when neither maximized nor full screen.
    pub width: u32,
    pub height: u32,
    /// How to open it. The size and place are for when it leaves that state.
    pub state: SavedState,
    /// `None` where the compositor places windows, and in files written
    /// before places were saved.
    pub place: Option<SavedPlace>,
    /// Written by the shell and opaque here. An empty one loads as `None`.
    pub layout: Option<String>,
}

impl SavedWindow {
    fn parse(saved: &str) -> Option<Self> {
        let (header, layout) = saved.split_once('\n')?;
        let mut words = header.split(' ');
        let version = words.next()?;
        let width: u32 = words.next()?.parse().ok()?;
        let height: u32 = words.next()?.parse().ok()?;
        let state = match version {
            "1" | "3" => SavedState::Windowed,
            "4" | "5" => match words.next()? {
                "maximized" => SavedState::Maximized,
                "full" => SavedState::FullScreen,
                _ => return None,
            },
            _ => return None,
        };
        let place = if matches!(version, "3" | "5") {
            Some(SavedPlace {
                x: words.next()?.parse().ok()?,
                y: words.next()?.parse().ok()?,
                display: words.next()?.parse().ok()?,
            })
        } else {
            None
        };
        let window = Self {
            width,
            height,
            state,
            place,
            layout: (!layout.is_empty()).then(|| layout.to_owned()),
        };
        (words.next().is_none() && window.valid()).then_some(window)
    }

    fn valid(&self) -> bool {
        let side = 1..=MAX_SIDE;
        side.contains(&self.width)
            && side.contains(&self.height)
            && self.place.as_ref().is_none_or(SavedPlace::valid)
            && self.layout.as_ref().is_none_or(|it| it.len() <= MAX_LAYOUT)
    }
}

/// A record starts with `1 width height`, or `3 width height x y display` when
/// the place is known, and the layout follows. Records 4 and 5 are the same for
/// a window that filled its display, with `maximized` or `full` after the height.
/// One window is a lone record. Version 2 groups several: a count, then a byte
/// length before each record, as layouts may contain newlines.
pub struct WindowFile {
    dir: PathBuf,
    /// See [`Self::is_kept`].
    kept: AtomicBool,
}

impl WindowFile {
    /// `None` in the same cases as [`ThemeFile::for_this_run`].
    pub fn for_this_run() -> Option<Self> {
        Some(Self::in_dir(run_dir()?))
    }

    /// For tests, which must stay out of the real config directory.
    pub fn in_dir(dir: PathBuf) -> Self {
        Self {
            dir,
            kept: AtomicBool::new(false),
        }
    }

    /// Puts the file aside as `window.old`, for when something in it can't be
    /// used. The next save would remove every trace of it. If this fails, the
    /// file stays, and nothing is saved over it for the rest of this run.
    pub fn set_aside(&self) -> io::Result<()> {
        let moved = fs::rename(self.dir.join("window"), self.dir.join("window.old"));
        match moved {
            // Without a file there is nothing to keep.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => {
                self.kept.store(true, Ordering::Relaxed);
                Err(error)
            }
            Ok(()) => Ok(()),
        }
    }

    /// Removes what was put aside, and what a crash left of a save. Call it when
    /// something has to be gone from this computer, and never during a save.
    pub fn clear_aside(&self) {
        let Ok(files) = fs::read_dir(&self.dir) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            let unfinished = name.starts_with("window.") && name.ends_with(".tmp");
            if name == "window.old" || unfinished {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    /// Whether the file has something that could be neither used nor put aside,
    /// so that it is left alone.
    pub fn is_kept(&self) -> bool {
        self.kept.load(Ordering::Relaxed)
    }

    /// Sets the file aside if any of it is damaged. See [`Self::is_kept`].
    pub fn load(&self) -> io::Result<Vec<SavedWindow>> {
        let result = self.read_windows();
        let whole = result.as_ref().is_ok_and(|(_, whole)| *whole);
        if !whole {
            let _ = self.set_aside();
        }
        result.map(|(windows, _)| windows)
    }

    /// The windows, and whether the file had no others.
    fn read_windows(&self) -> io::Result<(Vec<SavedWindow>, bool)> {
        let limit = MAX_HEADER + MAX_WINDOWS * (2 * MAX_HEADER + MAX_LAYOUT);
        let Some(saved) = read(&self.dir.join("window"), limit)? else {
            return Ok((Vec::new(), true));
        };
        let bad = || invalid("invalid saved window");
        let Some(group) = saved.strip_prefix("2 ") else {
            return Ok((vec![SavedWindow::parse(&saved).ok_or_else(bad)?], true));
        };
        let (count, mut records) = group.split_once('\n').ok_or_else(bad)?;
        let count = count.parse::<usize>().map_err(|_| bad())?;
        if !(2..=MAX_WINDOWS).contains(&count) {
            return Err(bad());
        }
        let mut windows = Vec::with_capacity(count);
        for _ in 0..count {
            let (length, tail) = records.split_once('\n').ok_or_else(bad)?;
            let length = length.parse().map_err(|_| bad())?;
            let (record, rest) = tail.split_at_checked(length).ok_or_else(bad)?;
            // One damaged window costs only itself.
            windows.extend(SavedWindow::parse(record));
            records = rest;
        }
        if !records.is_empty() || windows.is_empty() {
            return Err(bad());
        }
        let whole = windows.len() == count;
        Ok((windows, whole))
    }

    /// Leaves out a window that couldn't be read back. Without any other, the
    /// file stays as it was.
    pub fn save(&self, windows: &[SavedWindow]) -> io::Result<()> {
        if self.is_kept() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let windows: Vec<_> = windows.iter().filter(|it| it.valid()).collect();
        if !(1..=MAX_WINDOWS).contains(&windows.len()) {
            return Err(invalid("window count, size, place or layout out of range"));
        }
        let mut contents = String::new();
        if windows.len() > 1 {
            contents = format!("2 {}\n", windows.len());
        }
        for SavedWindow {
            width,
            height,
            state,
            place,
            layout,
        } in &windows
        {
            let layout = layout.as_deref().unwrap_or_default();
            // Versions that don't know the state can still read the others.
            let (plain, placed, state) = match state {
                SavedState::Windowed => (1, 3, ""),
                SavedState::Maximized => (4, 5, " maximized"),
                SavedState::FullScreen => (4, 5, " full"),
            };
            let record = match place {
                None => format!("{plain} {width} {height}{state}\n{layout}"),
                Some(SavedPlace { x, y, display }) => {
                    format!("{placed} {width} {height}{state} {x} {y} {display}\n{layout}")
                }
            };
            if windows.len() > 1 {
                contents.push_str(&format!("{}\n", record.len()));
            }
            contents.push_str(&record);
        }
        replace(&self.dir, "window", &contents)
    }
}

fn invalid(problem: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, problem)
}

/// The whole file, or `None` when there isn't one. Fails past `most` bytes, so
/// a damaged file can't fill memory.
fn read(path: &Path, most: usize) -> io::Result<Option<String>> {
    let file = match fs::File::open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut saved = String::new();
    file.take(most as u64 + 1).read_to_string(&mut saved)?;
    if saved.len() > most {
        return Err(invalid("file too long"));
    }
    Ok(Some(saved))
}

/// Replaces the file in one step, so a crash leaves the old contents or the
/// new ones.
fn replace(dir: &Path, name: &str, contents: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    // Two running copies must not share a temporary file.
    let temporary = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, dir.join(name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Diagnostic windows have a fixed command list even on hosts without
/// a config directory. Ordinary windows may share state in memory there.
pub fn diagnostic_run() -> bool {
    // Only compared with the fixed names of `TRIALS`.
    // nosemgrep: rust.lang.security.args-os.args-os
    let arguments = std::env::args_os().skip(1);
    let names = std::env::vars_os().map(|(name, _)| name);
    diagnostic(arguments, names)
}

/// The system starts the app with a link to open. That is an ordinary run.
pub fn is_link(argument: &OsStr) -> bool {
    const START: &str = "aulora://";
    argument
        .to_str()
        .and_then(|text| text.get(..START.len()))
        .is_some_and(|start| start.eq_ignore_ascii_case(START))
}

static IN_MEMORY: AtomicBool = AtomicBool::new(false);

/// Leaves the files alone for the rest of this run. Two apps that write the
/// same ones would undo each other's changes.
pub fn run_in_memory() {
    IN_MEMORY.store(true, Ordering::Relaxed);
}

/// Whether [`run_in_memory`] was called.
pub fn saves_nothing() -> bool {
    IN_MEMORY.load(Ordering::Relaxed)
}

/// Where this run keeps its files, or `None` in the same cases as
/// [`ThemeFile::for_this_run`] and after [`run_in_memory`].
pub fn run_dir() -> Option<PathBuf> {
    if diagnostic_run() || saves_nothing() {
        return None;
    }
    config_dir(|name| std::env::var_os(name))
}

/// What the shell knows of its trials. A test there compares its own flags with these.
pub const TRIALS: [&str; 9] = [
    "--trace",
    "--calibrate",
    "--long-chat",
    "--reader",
    "--ime-replay",
    "--focus-observe",
    "--focus-preflight",
    "--focus-replay",
    "--dxgi-check",
];

/// M0a runs pass a flag, and M0b and the X11 smoke check set variables. No other
/// argument counts, or somebody who types one would find the sample instead of
/// their servers. The same goes for the variables: whoever runs a server can have its
/// `AULORA_` settings around, and the app would keep nothing.
fn diagnostic(
    mut arguments: impl Iterator<Item = OsString>,
    mut names: impl Iterator<Item = OsString>,
) -> bool {
    arguments.any(|argument| TRIALS.iter().any(|trial| argument == *trial))
        || names.any(|name| {
            let name = name.to_string_lossy();
            name.starts_with("M0B_") || name == "AULORA_X11_SMOKE"
        })
}

/// Relative paths are ignored, as the XDG specification requires.
fn config_dir(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| {
        var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(target_os = "windows") {
        absolute("APPDATA")?
    } else if cfg!(target_os = "macos") {
        absolute("HOME")?.join("Library/Application Support")
    } else {
        absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))?
    };
    Some(base.join(NAMESPACE).join(OWN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_and_damage_costs_only_the_damaged_line() {
        let scratch = Scratch::new("settings");
        let file = SettingsFile {
            dir: scratch.0.dir.clone(),
        };
        assert_eq!(file.load().unwrap(), SavedSettings::default());
        let settings = SavedSettings {
            text_size: 150,
            reduce_motion: true,
            quit_on_close: true,
            keys: "find ctrl-j\njump none\n".into(),
        };
        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap(), settings);
        assert_eq!(scratch.files(), ["settings"]);
        fs::write(
            scratch.0.dir.join("settings"),
            "text-size huge\nreduce-motion true\nfuture thing\nkey find ctrl-j\nquit-on-close\n",
        )
        .unwrap();
        let read = file.load().unwrap();
        assert_eq!(
            read,
            SavedSettings {
                reduce_motion: true,
                keys: "find ctrl-j\n".into(),
                ..SavedSettings::default()
            }
        );
        fs::write(scratch.0.dir.join("settings"), [b'x'; MAX_SETTINGS + 1]).unwrap();
        assert!(file.load().is_err());
    }

    #[test]
    fn a_link_is_not_a_diagnostic_argument() {
        let none = || std::iter::empty::<OsString>();
        let args = |args: &[&str]| {
            let owned: Vec<_> = args.iter().map(OsString::from).collect();
            owned.into_iter()
        };
        assert!(!diagnostic(args(&["aulora://open/RS/drive"]), none()));
        assert!(!diagnostic(args(&["AULORA://open/RS/drive"]), none()));
        assert!(diagnostic(
            args(&["--reader", "aulora://open/RS/drive"]),
            none()
        ));
        // Nor is anything else that nobody knows as a trial.
        assert!(!diagnostic(args(&["aulora:x", "--help"]), none()));
    }

    /// A directory under `target` that is removed when the test ends.
    struct Scratch(ThemeFile);
    impl Scratch {
        fn new(test: &str) -> Self {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target")
                .join(format!("preferences-{test}-{}", std::process::id()));
            Self(ThemeFile { dir })
        }
        fn window(&self) -> WindowFile {
            WindowFile::in_dir(self.0.dir.clone())
        }
        fn files(&self) -> Vec<OsString> {
            fs::read_dir(&self.0.dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0.dir);
        }
    }

    #[test]
    fn a_choice_survives_and_the_last_one_wins() {
        let scratch = Scratch::new("round-trip");
        assert_eq!(scratch.0.load().unwrap(), Theme::Dark);
        assert!(!scratch.0.dir.exists(), "loading creates nothing");
        for theme in [Theme::Light, Theme::System, Theme::Dark] {
            scratch.0.save(theme).unwrap();
            assert_eq!(scratch.0.load().unwrap(), theme);
        }
        assert_eq!(scratch.files(), ["theme"]);
    }

    #[test]
    fn a_damaged_file_is_an_error_until_the_next_choice() {
        let scratch = Scratch::new("damaged");
        fs::create_dir_all(&scratch.0.dir).unwrap();
        let path = scratch.0.dir.join("theme");
        for bytes in [
            &b""[..],
            b"sepia",
            b"light dark",
            b"\xff\xfe",
            &[b'x'; 4096],
        ] {
            fs::write(&path, bytes).unwrap();
            let error = scratch.0.load().unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{bytes:?}");
        }
        scratch.0.save(Theme::Light).unwrap();
        assert_eq!(scratch.0.load().unwrap(), Theme::Light);
    }

    #[test]
    fn a_failed_save_reports_it_and_leaves_no_temporary_file() {
        let scratch = Scratch::new("failed");
        // A directory in the way makes the final rename fail everywhere.
        fs::create_dir_all(scratch.0.dir.join("theme/blocker")).unwrap();
        assert!(scratch.0.save(Theme::Light).is_err());
        assert_eq!(scratch.files(), ["theme"]);
    }

    #[test]
    fn a_window_survives_beside_the_theme() {
        let scratch = Scratch::new("window");
        let file = scratch.window();
        assert!(file.load().unwrap().is_empty());
        assert!(!scratch.0.dir.exists(), "loading creates nothing");
        scratch.0.save(Theme::Light).unwrap();
        for layout in [
            Some("tabs\n\nsplit 0.5\r\né\n".to_owned()),
            Some("x".repeat(MAX_LAYOUT)),
            None,
        ] {
            let window = SavedWindow {
                width: MAX_SIDE,
                height: 676,
                state: SavedState::Windowed,
                place: None,
                layout,
            };
            file.save(std::slice::from_ref(&window)).unwrap();
            assert!(file.load().unwrap() == [window]);
        }
        assert_eq!(scratch.0.load().unwrap(), Theme::Light);
        let mut files = scratch.files();
        files.sort();
        assert_eq!(files, ["theme", "window"]);
    }

    #[test]
    fn windows_restore_together_and_a_damaged_one_costs_only_itself() {
        let scratch = Scratch::new("group");
        let file = scratch.window();
        let windows = [
            SavedWindow {
                width: 1024,
                height: 800,
                state: SavedState::Windowed,
                place: SavedPlace::new(-12.4, 30.6, u16::MAX),
                layout: Some("a\n🗺️".into()),
            },
            SavedWindow {
                width: 1190,
                height: 840,
                state: SavedState::Windowed,
                place: None,
                layout: None,
            },
        ];
        file.save(&windows).unwrap();
        assert_eq!(file.load().unwrap(), windows);
        let path = file.dir.join("window");
        let mut data = fs::read(&path).unwrap();
        let damaged = String::from_utf8(data.clone()).unwrap();
        let damaged = damaged.replace("1 1190 840", "1 1190 nil");
        fs::write(&path, damaged).unwrap();
        assert_eq!(file.load().unwrap(), windows[..1]);
        // What couldn't be used is still there after the next save.
        let aside = || fs::read_to_string(file.dir.join("window.old")).unwrap();
        assert!(aside().contains("1190 nil"));
        file.save(&windows[..1]).unwrap();
        file.load().unwrap();
        assert!(aside().contains("1190 nil"));
        let long = SavedWindow {
            layout: Some("x".repeat(MAX_LAYOUT + 1)),
            ..windows[0].clone()
        };
        file.save(&[long, windows[1].clone()]).unwrap();
        assert_eq!(file.load().unwrap(), windows[1..]);
        // A file that was cut off has no end to trust.
        data.pop();
        fs::write(&path, data).unwrap();
        assert!(file.load().is_err());
    }

    /// Something else has the name that it would be put aside under.
    #[test]
    fn a_file_that_can_not_be_put_aside_is_left_alone() {
        let scratch = Scratch::new("kept");
        let file = scratch.window();
        let path = file.dir.join("window");
        fs::create_dir_all(file.dir.join("window.old/in-the-way")).unwrap();
        fs::write(&path, "2 damaged").unwrap();
        assert!(file.load().is_err() && file.is_kept());
        let window = SavedWindow {
            width: 1000,
            height: 700,
            state: SavedState::Windowed,
            place: None,
            layout: None,
        };
        assert!(file.save(&[window]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "2 damaged");
    }

    #[test]
    fn a_window_that_filled_its_display_does_so_again() {
        let scratch = Scratch::new("filled");
        let file = scratch.window();
        for state in [SavedState::Maximized, SavedState::FullScreen] {
            for place in [None, SavedPlace::new(40., -8., 7)] {
                let window = SavedWindow {
                    width: 1024,
                    height: 800,
                    state,
                    place,
                    layout: Some("tabs\n".into()),
                };
                file.save(std::slice::from_ref(&window)).unwrap();
                assert_eq!(file.load().unwrap(), [window]);
            }
        }
    }

    #[test]
    fn a_place_survives_at_its_limits() {
        let scratch = Scratch::new("place");
        let file = scratch.window();
        for (x, y) in [(0, 0), (-MAX_OFFSET, MAX_OFFSET)] {
            let window = SavedWindow {
                width: MAX_SIDE,
                height: MAX_SIDE,
                state: SavedState::Windowed,
                place: Some(SavedPlace {
                    x,
                    y,
                    display: u16::MAX,
                }),
                layout: Some("3 1 1\n".into()),
            };
            let group = vec![window.clone(); MAX_WINDOWS];
            file.save(&group).unwrap();
            assert_eq!(file.load().unwrap(), group);
            file.save(std::slice::from_ref(&window)).unwrap();
            assert_eq!(file.load().unwrap(), [window]);
        }
        for bad in [f32::NAN, f32::INFINITY, -65_537., 1e30] {
            assert_eq!(SavedPlace::new(bad, 0., 0), None);
            assert_eq!(SavedPlace::new(0., bad, 0), None);
        }
    }

    #[test]
    fn files_from_before_places_were_saved_still_load() {
        let scratch = Scratch::new("older");
        fs::create_dir_all(&scratch.0.dir).unwrap();
        let path = scratch.0.dir.join("window");
        let window = |width, height, layout: Option<&str>| SavedWindow {
            width,
            height,
            state: SavedState::Windowed,
            place: None,
            layout: layout.map(Into::into),
        };
        fs::write(&path, "1 1024 800\ntabs\n").unwrap();
        assert_eq!(
            scratch.window().load().unwrap(),
            [window(1024, 800, Some("tabs\n"))]
        );
        fs::write(&path, "2 2\n15\n1 1024 800\ntabs11\n1 1190 840\n").unwrap();
        assert_eq!(
            scratch.window().load().unwrap(),
            [window(1024, 800, Some("tabs")), window(1190, 840, None)]
        );
    }

    #[test]
    fn a_damaged_window_is_an_error() {
        let scratch = Scratch::new("damaged-window");
        fs::create_dir_all(&scratch.0.dir).unwrap();
        let too_long = format!("1 800 700\n{}", "x".repeat(MAX_LAYOUT + 1));
        for bytes in [
            &b""[..],
            b"1 800 700",
            b"2 800 700\n",
            b"1 800\n",
            b"1 800 700 1\n",
            b"1 0 700\n",
            b"1 800 -700\n",
            b"1 800 NaN\n",
            b"1 4294967295 700\n",
            b"3 800 700\n",
            b"3 800 700 0 0\n",
            b"3 800 700 0 0 0 0\n",
            b"3 800 700 0 0 -1\n",
            b"3 800 700 0 0 65536\n",
            b"3 800 700 0.5 0 0\n",
            b"3 800 700 65537 0 0\n",
            b"3 800 700 0 -2147483648 0\n",
            b"4 800 700\n",
            b"4 800 700 wide\n",
            b"4 800 700 maximized 0 0 0\n",
            b"5 800 700 full\n",
            b"6 800 700\n",
            b"1 800 700\n\xff",
            too_long.as_bytes(),
            &[b'x'; 2 * MAX_LAYOUT],
        ] {
            fs::write(scratch.0.dir.join("window"), bytes).unwrap();
            let error = scratch.window().load().unwrap_err();
            let start = &bytes[..bytes.len().min(20)];
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{start:?}");
        }
    }

    #[test]
    fn a_window_that_could_not_be_read_back_is_not_saved() {
        let scratch = Scratch::new("refused-window");
        let good = SavedWindow {
            width: 800,
            height: 700,
            state: SavedState::Windowed,
            place: None,
            layout: Some("good".into()),
        };
        scratch.window().save(std::slice::from_ref(&good)).unwrap();
        let long = SavedWindow {
            layout: Some("x".repeat(MAX_LAYOUT + 1)),
            ..good.clone()
        };
        let empty = SavedWindow {
            width: 0,
            ..good.clone()
        };
        let far = SavedWindow {
            place: Some(SavedPlace {
                x: MAX_OFFSET + 1,
                y: 0,
                display: 0,
            }),
            ..good.clone()
        };
        for bad in [long, empty, far] {
            assert!(scratch.window().save(&[bad]).is_err());
        }
        assert_eq!(scratch.window().load().unwrap(), [good]);
    }

    #[test]
    fn diagnostic_runs_are_isolated() {
        let run = |arguments: &[&str], names: &[&str]| {
            let arguments = arguments.iter().map(OsString::from);
            let names = names.iter().map(OsString::from);
            diagnostic(arguments, names)
        };
        assert!(!run(&[], &["HOME", "PATH", "WAYLAND_DISPLAY"]));
        assert!(run(&["--calibrate"], &["HOME"]));
        assert!(run(&["aulora://open/a", "--trace"], &[]));
        assert!(run(&[], &["HOME", "M0B_ORIGIN"]));
        assert!(run(&[], &["AULORA_X11_SMOKE"]));
        assert!(!run(&[], &["AULORA_SITE_URL", "AULORA_VERSION"]));
        // Nobody meets the sample with something that they typed, or that a system adds.
        for typed in ["--help", "--version", "-psn_0_1234", "notes.txt", "--Trace"] {
            assert!(!run(&[typed], &["HOME"]), "{typed}");
        }
    }

    /// No other test here asks for the real directory.
    #[test]
    fn a_run_in_memory_has_no_files() {
        run_in_memory();
        assert!(run_dir().is_none());
        assert!(ThemeFile::for_this_run().is_none());
        assert!(SettingsFile::for_this_run().is_none());
        assert!(WindowFile::for_this_run().is_none());
    }

    #[test]
    fn the_directory_follows_the_platform() {
        let home = Path::new(if cfg!(windows) { r"C:\eli" } else { "/eli" });
        let only = |wanted: &'static str, value: &Path| {
            let value = value.as_os_str().to_owned();
            config_dir(move |name| (name == wanted).then(|| value.clone()))
        };
        let (variable, base) = if cfg!(target_os = "windows") {
            ("APPDATA", home.to_owned())
        } else if cfg!(target_os = "macos") {
            ("HOME", home.join("Library/Application Support"))
        } else {
            assert_eq!(
                only("XDG_CONFIG_HOME", home),
                Some(home.join("dev.spwnd.aulora").join("2"))
            );
            ("HOME", home.join(".config"))
        };
        assert_eq!(
            only(variable, home),
            Some(base.join("dev.spwnd.aulora").join("2"))
        );
        assert_eq!(only(variable, Path::new("relative")), None);
        assert_eq!(config_dir(|_| None), None);
    }
}
