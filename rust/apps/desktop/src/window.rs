//! Carries each window's size, place and workspace layout from one launch to
//! the next. A window reopens on the display it was on, moved or shrunk as
//! needed to fit there. Wayland neither reports nor accepts a position, so its
//! compositor places the windows.
use crate::disk;
use aulora_preferences::{SavedPlace, SavedState, SavedWindow, WindowFile};
use aulora_ui_gpui::{
    diagnostics::{Level, record},
    without_servers,
};
use gpui::{
    AnyWindowHandle, App, Bounds, DisplayId, Entity, Pixels, PlatformDisplay, Point, SharedString,
    Size, WeakEntity, Window, WindowBounds, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

pub const MIN_SIZE: Size<Pixels> = size(px(640.), px(676.));
/// How far a new window is moved to keep the one below it in sight.
const CASCADE: Pixels = px(32.);
/// Windows closer than this on both axes would look like one.
const STACKED: f32 = 8.;
/// GPUI opens X11 windows 2 device pixels to the right of where it's asked to
/// and reports that later. Ignoring it stops a creep to the right with every
/// launch.
const UNMOVED: i32 = 2;

/// A connected display. GPUI's coordinates differ by platform: macOS counts
/// from the corner of each display, while Windows counts from the primary one,
/// so displays to its left or above have a negative origin. Offsets from
/// `bounds` mean the same on both.
#[derive(Clone, Copy)]
struct Screen {
    id: DisplayId,
    tag: u16,
    bounds: Bounds<Pixels>,
    /// Without the taskbar, dock and menu bar, where the platform says.
    visible: Bounds<Pixels>,
}

/// Shortens the display's UUID, so the file doesn't identify the hardware.
fn tag(display: &dyn PlatformDisplay) -> u16 {
    display.uuid().map_or(0, |uuid| {
        uuid.as_bytes().iter().fold(0, |tag: u16, byte| {
            tag.wrapping_mul(31).wrapping_add(u16::from(*byte))
        })
    })
}

fn compositor_places_windows(cx: &App) -> bool {
    cx.compositor_name() == "Wayland"
}

fn screens(cx: &App) -> Vec<Screen> {
    if compositor_places_windows(cx) {
        return Vec::new();
    }
    cx.displays()
        .iter()
        .map(|display| Screen {
            id: display.id(),
            tag: tag(&**display),
            bounds: display.bounds(),
            visible: display.visible_bounds(),
        })
        .filter(|it| it.visible.size.width > px(0.) && it.visible.size.height > px(0.))
        .collect()
}

/// How to ask for a window that fills its display. `bounds` is what it goes back
/// to.
pub fn bounds_for(state: SavedState, bounds: Bounds<Pixels>) -> WindowBounds {
    match state {
        SavedState::Windowed => WindowBounds::Windowed(bounds),
        SavedState::Maximized => WindowBounds::Maximized(bounds),
        SavedState::FullScreen => WindowBounds::Fullscreen(bounds),
    }
}

fn state_of(window: &Window) -> SavedState {
    if window.is_fullscreen() {
        SavedState::FullScreen
    } else if window.is_maximized() {
        SavedState::Maximized
    } else {
        SavedState::Windowed
    }
}

/// Where a window is about to open.
pub struct Opening {
    pub bounds: Bounds<Pixels>,
    /// The display `bounds` is for. `None` leaves the choice to the platform.
    pub display: Option<DisplayId>,
    pub place: Option<SavedPlace>,
}

/// Picks the display the window was on, or else the primary one, and fits the
/// window inside its visible area. A window that isn't exactly where it was
/// left is kept off the corners in `taken`. `None` without a usable display.
fn choose(
    screens: &[Screen],
    primary: Option<DisplayId>,
    saved: Option<SavedPlace>,
    wanted: Size<Pixels>,
    taken: &[SavedPlace],
) -> Option<Opening> {
    let known = saved.and_then(|saved| screens.iter().find(|it| it.tag == saved.display));
    let screen = known
        .or_else(|| screens.iter().find(|it| Some(it.id) == primary))
        .or(screens.first())?;
    let area = screen.visible;
    let size = wanted.min(&area.size);
    let furthest = point(area.right() - size.width, area.bottom() - size.height);
    let asked = saved.map(|saved| {
        // On another display the offset still keeps windows apart.
        screen.bounds.origin + point(px(saved.x as f32), px(saved.y as f32))
    });
    let start = match asked {
        Some(asked) => asked.clamp(&area.origin, &furthest),
        None => Bounds::centered_at(area.center(), size).origin,
    };
    let origin = if known.is_some() && asked == Some(start) {
        start
    } else {
        cascade(start, area.origin, furthest, |at| {
            let offset = at - screen.bounds.origin;
            taken.iter().any(|it| {
                it.display == screen.tag
                    && (it.x as f32 - offset.x.as_f32()).abs() < STACKED
                    && (it.y as f32 - offset.y.as_f32()).abs() < STACKED
            })
        })
    };
    let offset = origin - screen.bounds.origin;
    Some(Opening {
        bounds: Bounds::new(origin, size),
        display: Some(screen.id),
        place: SavedPlace::new(offset.x.as_f32(), offset.y.as_f32(), screen.tag),
    })
}

/// Steps down and right until the corner is free, going back to the left or
/// top edge where there is no more room. A window as large as the display has
/// nowhere to go and stays at `start`.
fn cascade(
    start: Point<Pixels>,
    nearest: Point<Pixels>,
    furthest: Point<Pixels>,
    taken: impl Fn(Point<Pixels>) -> bool,
) -> Point<Pixels> {
    let mut at = start;
    // Far more steps than there can be windows, as some corners repeat.
    for _ in 0..64 {
        if !taken(at) {
            return at;
        }
        at += point(CASCADE, CASCADE);
        if at.x > furthest.x {
            at.x = nearest.x;
        }
        if at.y > furthest.y {
            at.y = nearest.y;
        }
    }
    start
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Normal {
    size: Size<Pixels>,
    place: Option<SavedPlace>,
}

/// The bounds to return to from maximized or full screen. Wayland and Windows
/// report them even then. X11 reports the bounds on screen instead, and can do
/// so before saying the window is maximized, so those before the latest resize
/// are kept to go back to.
#[derive(Clone, Copy)]
struct NormalBounds {
    opened: Option<SavedPlace>,
    last: Normal,
    before: Normal,
    expanded: Option<Size<Pixels>>,
}

impl NormalBounds {
    fn new(normal: Normal) -> Self {
        Self {
            opened: normal.place,
            last: normal,
            before: normal,
            expanded: None,
        }
    }

    /// `reported` is what GPUI says to reopen with, and `shown` is the size on
    /// screen.
    fn changed(&mut self, reported: Normal, shown: Size<Pixels>, normal: bool) {
        if !normal && reported.size == shown {
            self.expanded = Some(shown);
            return;
        }
        self.expanded = None;
        // Moving alone doesn't count, since maximizing can do both in turn.
        if reported.size != self.last.size {
            self.before = self.last;
        }
        self.last = reported;
    }

    fn to_save(self) -> Normal {
        // X11 can announce maximization while still showing the old size.
        // Only discard the latest resize if it matches the final geometry.
        let mut normal = if self.expanded == Some(self.last.size) {
            self.before
        } else {
            self.last
        };
        if let (Some(opened), Some(place)) = (self.opened, normal.place)
            && opened.display == place.display
            && (opened.x - place.x).abs() <= UNMOVED
            && (opened.y - place.y).abs() <= UNMOVED
        {
            normal.place = self.opened;
        }
        normal
    }
}

fn reported(window: &Window, cx: &App) -> Normal {
    let bounds = window.window_bounds().get_bounds();
    let display = if compositor_places_windows(cx) {
        None
    } else {
        window.display(cx)
    };
    Normal {
        size: bounds.size,
        place: display.and_then(|display| {
            let offset = bounds.origin - display.bounds().origin;
            SavedPlace::new(offset.x.as_f32(), offset.y.as_f32(), tag(&*display))
        }),
    }
}

/// What to save of a window's outside.
struct Frame {
    normal: Cell<NormalBounds>,
    state: Cell<SavedState>,
    /// See [`Windows::doubts`].
    doubts: bool,
}

impl Frame {
    fn track(&self, window: &Window, cx: &App) {
        let mut bounds = self.normal.get();
        bounds.changed(
            reported(window, cx),
            window.viewport_size(),
            state_of(window) == SavedState::Windowed,
        );
        self.normal.set(bounds);
    }

    /// False if the window seems to have got its normal size back, but may only
    /// be minimized. Then look at it again once it has said whether it is in
    /// sight. Everything else counts at once, since the window can close now.
    fn track_state(&self, window: &Window) -> bool {
        let state = state_of(window);
        let normal = state == SavedState::Windowed && self.state.get() != state;
        let clear = !(self.doubts && normal);
        if clear {
            self.state.set(state);
        }
        clear
    }
}

// A longer one would never be saved.
const _: () = assert!(aulora_ui_gpui::MAX_LAYOUT <= aulora_preferences::MAX_LAYOUT);

struct Entry<V: 'static> {
    handle: AnyWindowHandle,
    view: WeakEntity<V>,
    frame: Rc<Frame>,
    /// The last layout it had, should the view not have one to give.
    layout: RefCell<Option<String>>,
}

/// How long changes collect before they are written, so that dragging an edge
/// or scrolling doesn't write all the time.
const SETTLE: Duration = Duration::from_secs(2);

/// How long a window takes at most to say that it is no longer in sight. Less than
/// [`SETTLE`], so that what is written is up to date.
const SHOWN: Duration = Duration::from_millis(250);

/// Writes away from the interface, see [`disk`].
struct Writer {
    file: WindowFile,
    /// What the file has, as far as this run knows.
    last: Mutex<Vec<SavedWindow>>,
}

impl Writer {
    /// Does nothing if nothing has changed.
    fn write(&self, windows: Vec<SavedWindow>) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if windows == *last || self.file.is_kept() {
            return;
        }
        match self.file.save(&windows) {
            Ok(()) => *last = windows,
            Err(error) => eprintln!("Could not save the windows: {error}"),
        }
    }
}

/// Every open window is saved in one operation, soon after a change and once
/// more on quitting, so a crash or the end of the session costs little.
/// Closing a window removes it from the set, except that the last window is
/// saved on close.
pub struct Windows<V: 'static> {
    entries: RefCell<Vec<Entry<V>>>,
    writer: Option<Arc<Writer>>,
    /// The last that this run has given to the disk, which can be behind.
    given: RefCell<Vec<SavedWindow>>,
    /// A save is due.
    waiting: Cell<bool>,
    snapshot: fn(&V, &App) -> Option<String>,
    /// One for each window the platform is still creating.
    opening: RefCell<Vec<Option<SavedPlace>>>,
    /// Whether the app goes on without a window. A window that is still opening
    /// isn't one yet, since it can fail.
    when_empty: RefCell<Option<WhenEmpty<V>>>,
    /// Windows says that a window isn't maximized while it is minimized, and
    /// only a moment later that nobody sees it. It comes back as it was. Other
    /// systems tell the truth, also about a window behind others.
    doubts: Cell<bool>,
}

/// Gets the last window's view, if a window has just closed, and whether another
/// one is still opening. In that case the app goes on anyway for now.
type WhenEmpty<V> = Rc<dyn Fn(Option<Entity<V>>, bool, &mut App) -> bool>;

impl<V: 'static> Windows<V> {
    pub fn new(
        file: Option<WindowFile>,
        snapshot: fn(&V, &App) -> Option<String>,
        cx: &App,
    ) -> Rc<Self> {
        let windows = Rc::new(Self {
            entries: RefCell::default(),
            writer: file.map(|file| {
                Arc::new(Writer {
                    file,
                    last: Mutex::default(),
                })
            }),
            given: RefCell::default(),
            waiting: Cell::default(),
            snapshot,
            opening: RefCell::default(),
            when_empty: RefCell::default(),
            doubts: Cell::new(cfg!(target_os = "windows")),
        });
        let group = windows.clone();
        cx.on_window_closed(move |cx, closed| {
            let mut entries = group.entries.borrow_mut();
            if entries.len() == 1 && entries[0].handle.window_id() == closed {
                group.save(&entries, cx);
            }
            let mut view = None;
            entries.retain(|entry| {
                let open = entry.handle.window_id() != closed;
                if !open {
                    view = entry.view.upgrade();
                }
                open
            });
            let empty = entries.is_empty();
            drop(entries);
            group.changed(cx);
            let waits = !group.is_deserted(cx);
            if empty && !group.goes_on(view, waits, cx) && !waits {
                cx.quit();
            }
        })
        .detach();
        let group = windows.clone();
        cx.on_app_quit(move |cx| {
            let entries = group.entries.take();
            if !entries.is_empty() {
                group.save(&entries, cx);
            }
            drop(entries);
            // GPUI waits a moment for this. Whoever is signed in has it already, because the
            // app waits for as long as it takes before it quits.
            disk::written(cx)
        })
        .detach();
        windows
    }

    pub fn views(&self) -> Vec<Entity<V>> {
        self.entries
            .borrow()
            .iter()
            .filter_map(|e| e.view.upgrade())
            .collect()
    }

    /// Asks `f` before quitting because no window is left. Without this the
    /// app ends with its last window.
    pub fn when_empty(&self, f: impl Fn(Option<Entity<V>>, bool, &mut App) -> bool + 'static) {
        self.when_empty.replace(Some(Rc::new(f)));
    }

    fn goes_on(&self, view: Option<Entity<V>>, waits: bool, cx: &mut App) -> bool {
        let when_empty = self.when_empty.borrow().clone();
        when_empty.is_some_and(|f| f(view, waits, cx))
    }

    /// The windows that are really there.
    pub fn handles(&self) -> Vec<AnyWindowHandle> {
        self.entries.borrow().iter().map(|it| it.handle).collect()
    }

    /// Puts the file aside, since the next save replaces what this start
    /// couldn't use.
    pub fn set_aside(&self) {
        if let Some(writer) = &self.writer
            && let Err(error) = writer.file.set_aside()
        {
            eprintln!("Could not put the saved windows aside: {error}");
        }
    }

    /// Someone signed out of these servers or lost their workspaces. What was open there goes
    /// from the files at once, also while the app is in the tray and no window saves itself.
    pub fn forget(self: &Rc<Self>, gone: &[SharedString], cx: &mut App) {
        let Some(writer) = &self.writer else {
            return;
        };
        let entries = self.entries.borrow();
        for entry in entries.iter() {
            // It is saved again if the window can't give another one.
            if let Some(layout) = entry.layout.borrow_mut().as_mut() {
                *layout = without_servers(layout, gone);
            }
        }
        if entries.is_empty() {
            // No window says it, so only the file does.
            let mut windows = self.saved();
            for layout in windows.iter_mut().filter_map(|it| it.layout.as_mut()) {
                *layout = without_servers(layout, gone);
            }
            self.give(windows, cx);
        }
        drop(entries);
        let writer = writer.clone();
        // Last, because reading a damaged file puts it aside.
        disk::after(cx, move || writer.file.clear_aside());
        self.changed(cx);
    }

    /// Whether the file stays as it is, because something in it could be neither
    /// used nor put aside. Then this run saves no windows.
    pub fn keeps_file(&self) -> bool {
        self.writer.as_ref().is_some_and(|it| it.file.is_kept())
    }

    /// The windows as the last save left them.
    pub fn saved(&self) -> Vec<SavedWindow> {
        let given = self.given.borrow();
        if !given.is_empty() {
            return given.clone();
        }
        self.writer
            .as_ref()
            .and_then(|writer| writer.file.load().ok())
            .unwrap_or_default()
    }

    /// With those that are still opening. Use it to keep to the most there can
    /// be, and [`Self::handles`] for anything that needs a window.
    pub fn count(&self) -> usize {
        self.entries.borrow().len() + self.opening.borrow().len()
    }

    /// Whether nothing is left to show or wait for, so the app has to quit.
    fn is_deserted(&self, cx: &App) -> bool {
        cx.windows().is_empty() && self.opening.borrow().is_empty()
    }

    /// Chooses where to open a window, `default` in size unless `saved`, and
    /// on the display `on` rather than the primary one. Pass the place to [`Self::finish_opening`] once the platform has answered.
    pub fn start_opening(
        &self,
        saved: Option<&SavedWindow>,
        remaining: &[SavedWindow],
        default: Size<Pixels>,
        on: Option<DisplayId>,
        cx: &App,
    ) -> Opening {
        let wanted = saved.map_or(default, |saved| {
            size(px(saved.width as f32), px(saved.height as f32)).max(&MIN_SIZE)
        });
        // It can have been unplugged since.
        let on = on.filter(|on| cx.displays().iter().any(|display| display.id() == *on));
        // Reserve later windows' saved corners too. A displaced window
        // must not cover one that can still open where it was left.
        let taken: Vec<_> = self
            .entries
            .borrow()
            .iter()
            .map(|entry| entry.frame.normal.get().to_save().place)
            .chain(self.opening.borrow().iter().copied())
            .chain(remaining.iter().map(|window| window.place))
            .flatten()
            .collect();
        let opening = choose(
            &screens(cx),
            on.or_else(|| cx.primary_display().map(|display| display.id())),
            saved.and_then(|saved| saved.place),
            wanted,
            &taken,
        )
        .unwrap_or_else(|| Opening {
            bounds: Bounds::centered(None, wanted, cx),
            display: None,
            place: None,
        });
        self.opening.borrow_mut().push(opening.place);
        opening
    }

    /// Call this whether or not the window opened. Quits and returns true if
    /// no window is left: the new one can be closed before its opener hears
    /// that it opened, and closing it doesn't quit while it still counts as
    /// opening.
    pub fn finish_opening(&self, place: Option<SavedPlace>, cx: &mut App) -> bool {
        let mut opening = self.opening.borrow_mut();
        // Equal places are interchangeable.
        if let Some(index) = opening.iter().position(|it| *it == place) {
            opening.swap_remove(index);
        }
        drop(opening);
        let deserted = self.is_deserted(cx) && !self.goes_on(None, false, cx);
        if deserted {
            cx.quit();
        }
        deserted
    }

    /// Saves the windows a little later, off the main thread. Call this for
    /// any change that could show in the file.
    fn changed(self: &Rc<Self>, cx: &mut App) {
        if self.writer.is_none() || self.waiting.replace(true) {
            return;
        }
        let group = Rc::downgrade(self);
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(SETTLE).await;
                let Some(group) = group.upgrade() else { return };
                // The file still has windows that aren't here yet.
                if group.opening.borrow().is_empty() {
                    group.waiting.set(false);
                    return cx.update(|cx| group.keep(cx));
                }
            }
        })
        .detach();
    }

    /// Saves the windows as they are now, unless one of the file is still opening.
    pub fn keep(&self, cx: &mut App) {
        let entries = self.entries.borrow();
        // The last window saved itself when it closed.
        if !entries.is_empty() && self.opening.borrow().is_empty() {
            self.save(&entries, cx);
        }
    }

    fn save(&self, entries: &[Entry<V>], cx: &mut App) {
        if self.writer.is_some() {
            self.give(self.records(entries, cx), cx);
        }
    }

    fn give(&self, windows: Vec<SavedWindow>, cx: &mut App) {
        let Some(writer) = self.writer.clone().filter(|_| !windows.is_empty()) else {
            return;
        };
        self.given.replace(windows.clone());
        disk::write("windows", cx, move || writer.write(windows));
    }

    fn records(&self, entries: &[Entry<V>], cx: &App) -> Vec<SavedWindow> {
        entries
            .iter()
            .filter_map(|entry| {
                let view = entry.view.upgrade()?;
                let Normal { size, place } = entry.frame.normal.get().to_save();
                match (self.snapshot)(view.read(cx), cx) {
                    Some(layout) => {
                        entry.layout.replace(Some(layout));
                    }
                    // Not the same as a window without tabs.
                    None => record(
                        Level::Warning,
                        "windows",
                        "could not describe a window, so its last layout stays",
                    ),
                }
                Some(SavedWindow {
                    width: size.width.as_f32().round() as u32,
                    height: size.height.as_f32().round() as u32,
                    state: entry.frame.state.get(),
                    place,
                    layout: entry.layout.borrow().clone(),
                })
            })
            .collect()
    }

    /// `layout` is what the window opened with, for as long as it can't give
    /// one of its own.
    pub fn remember(
        self: &Rc<Self>,
        view: &Entity<V>,
        layout: Option<String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let frame = Rc::new(Frame {
            normal: Cell::new(NormalBounds::new(reported(window, cx))),
            state: Cell::new(state_of(window)),
            doubts: self.doubts.get(),
        });
        view.update(cx, |_, cx| {
            let (moved, group) = (frame.clone(), self.clone());
            cx.observe_window_bounds(window, move |_, window, cx| {
                moved.track(window, cx);
                group.changed(cx);
                if moved.track_state(window) {
                    return;
                }
                let moved = moved.clone();
                cx.spawn_in(window, async move |_, cx| {
                    cx.background_executor().timer(SHOWN).await;
                    let _ = cx.update(|window, _| {
                        if window.visibility().is_visible() {
                            moved.state.set(state_of(window));
                        }
                    });
                })
                .detach();
            })
            .detach();
            // The platform can report the move before the new display.
            let (moved, group) = (frame.clone(), self.clone());
            cx.observe_window_display(window, move |_, window, cx| {
                moved.track(window, cx);
                group.changed(cx);
            })
            .detach();
        });
        // Tabs and splits. This also comes with changes that aren't saved, and
        // then there is nothing to write.
        let group = self.clone();
        cx.observe(view, move |_, cx| group.changed(cx)).detach();

        self.entries.borrow_mut().push(Entry {
            handle: window.window_handle(),
            view: view.downgrade(),
            frame,
            layout: RefCell::new(layout),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        AnyWindowHandle, Context, Empty, IntoElement, Render, TestAppContext, VisualTestContext,
        WindowVisibility,
    };
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    struct View(&'static str);
    impl Render for View {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    /// A directory under `target` that is removed when the test ends.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(test: &str) -> Self {
            Self(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target")
                    .join(format!("window-{test}-{}", std::process::id())),
            )
        }
        fn file(&self) -> WindowFile {
            WindowFile::in_dir(self.0.clone())
        }
        fn windows(&self, cx: &mut TestAppContext) -> Rc<Windows<View>> {
            cx.update(|cx| {
                let layout = |view: &View, _: &App| -> Option<String> {
                    (view.0 != "broken").then(|| view.0.into())
                };
                Windows::new(Some(self.file()), layout, cx)
            })
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Opens a window in the corner of the only display.
    fn open(windows: &Rc<Windows<View>>, cx: &mut TestAppContext) -> AnyWindowHandle {
        let handle: AnyWindowHandle = cx
            .open_window(size(px(1000.), px(700.)), |_, _| View("opened"))
            .into();
        handle
            .update(cx, |root, window, cx| {
                let view = root.downcast::<View>().ok().unwrap();
                windows.remember(&view, Some("before".into()), window, cx);
                view.update(cx, |view, _| view.0 = "arranged");
            })
            .unwrap();
        handle
    }
    fn close(handle: AnyWindowHandle, cx: &mut TestAppContext) {
        handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
    fn arranged(width: u32, height: u32, cx: &mut TestAppContext) -> SavedWindow {
        let display = cx.update(|cx| tag(&*cx.primary_display().unwrap()));
        SavedWindow {
            width,
            height,
            state: SavedState::Windowed,
            place: at(0, 0, display),
            layout: Some("arranged".into()),
        }
    }
    fn at(x: i32, y: i32, display: u16) -> Option<SavedPlace> {
        Some(SavedPlace { x, y, display })
    }
    fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[gpui::test]
    fn the_titlebar_close_saves_the_last_size_and_layout(cx: &mut TestAppContext) {
        let scratch = Scratch::new("close");
        let handle = open(&scratch.windows(cx), cx);
        cx.simulate_window_resize(handle, size(px(1200.4), px(800.)));
        assert!(!scratch.0.exists(), "resizing writes nothing");
        close(handle, cx);
        let saved = arranged(1200, 800, cx);
        assert_eq!(scratch.file().load().unwrap(), [saved]);
    }

    fn settle(cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.executor().advance_clock(SETTLE);
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_full_screen_window_is_saved_as_one_with_its_old_size(cx: &mut TestAppContext) {
        let scratch = Scratch::new("filled");
        let windows = scratch.windows(cx);
        let handle = open(&windows, cx);
        for state in [SavedState::FullScreen, SavedState::Windowed] {
            handle
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .unwrap();
            cx.simulate_window_resize(
                handle,
                if state == SavedState::Windowed {
                    size(px(1000.), px(700.))
                } else {
                    size(px(1920.), px(1080.))
                },
            );
            settle(cx);
            let saved = SavedWindow {
                state,
                ..arranged(1000, 700, cx)
            };
            assert_eq!(scratch.file().load().unwrap(), [saved]);
        }
        let bounds = area(10., 20., 1000., 700.);
        assert_eq!(
            bounds_for(SavedState::Maximized, bounds),
            WindowBounds::Maximized(bounds)
        );
        assert_eq!(
            bounds_for(SavedState::FullScreen, bounds),
            WindowBounds::Fullscreen(bounds)
        );
    }

    #[gpui::test]
    fn a_window_that_cannot_be_described_keeps_its_last_layout(cx: &mut TestAppContext) {
        let scratch = Scratch::new("broken");
        let windows = scratch.windows(cx);
        let handle = open(&windows, cx);
        for (view, saved) in [
            ("broken", "before"),
            ("arranged", "arranged"),
            ("broken", "arranged"),
        ] {
            handle
                .update(cx, |root, _, cx| {
                    let root = root.downcast::<View>().ok().unwrap();
                    root.update(cx, |it, cx| {
                        it.0 = view;
                        cx.notify();
                    })
                })
                .unwrap();
            settle(cx);
            let layout = scratch.file().load().unwrap().remove(0).layout;
            assert_eq!(layout.as_deref(), Some(saved));
        }
    }

    #[gpui::test]
    fn an_app_without_a_window_forgets_a_server_too(cx: &mut TestAppContext) {
        let scratch = Scratch::new("forget");
        let windows = scratch.windows(cx);
        // It goes on in the tray.
        windows.when_empty(|_, _, _| true);
        let handle = open(&windows, cx);
        let before = "v1 a true\na 0.5 0 L 0 0 1 board/card/7:false:::\nb 0.5 -";
        handle
            .update(cx, |root, _, cx| {
                let root = root.downcast::<View>().ok().unwrap();
                root.update(cx, |it, _| it.0 = before)
            })
            .unwrap();
        close(handle, cx);
        let layout = || scratch.file().load().unwrap().remove(0).layout.unwrap();
        assert_eq!(layout(), before);
        let aside = ["window.old", "window.1.tmp"].map(|name| scratch.0.join(name));
        for path in &aside {
            fs::write(path, before).unwrap();
        }
        cx.update(|cx| {
            windows.forget(&["a".into()], cx);
            // A new window can come before the disk has it.
            let layout = windows.saved().remove(0).layout.unwrap();
            assert_eq!(layout, "v1 - true\nb 0.5 -");
        });
        cx.run_until_parked();
        assert_eq!(layout(), "v1 - true\nb 0.5 -");
        assert!(aside.iter().all(|path| !path.exists()));
    }

    /// Windows calls a minimized window neither maximized nor full screen.
    #[gpui::test]
    fn a_window_out_of_sight_keeps_the_state_it_comes_back_with(cx: &mut TestAppContext) {
        let scratch = Scratch::new("minimized");
        let windows = scratch.windows(cx);
        windows.doubts.set(true);
        let handle = open(&windows, cx);
        let toggle = |cx: &mut TestAppContext, width: f32| {
            handle
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .unwrap();
            cx.simulate_window_resize(handle, size(px(width), px(1080.)));
        };
        let state = |cx: &mut TestAppContext| {
            settle(cx);
            scratch.file().load().unwrap()[0].state
        };
        toggle(cx, 1920.);
        assert_eq!(state(cx), SavedState::FullScreen);
        // The state changes first, and only then is it out of sight.
        toggle(cx, 1000.);
        let view = VisualTestContext::from_window(handle, cx);
        view.simulate_visibility_change(WindowVisibility::Hidden);
        assert_eq!(state(cx), SavedState::FullScreen);
        view.simulate_visibility_change(WindowVisibility::Visible);
        cx.simulate_window_resize(handle, size(px(1001.), px(1080.)));
        assert_eq!(state(cx), SavedState::Windowed);
    }

    #[gpui::test]
    fn a_window_that_closes_right_after_it_was_filled_reopens_filled(cx: &mut TestAppContext) {
        for doubts in [true, false] {
            let scratch = Scratch::new("filled-and-closed");
            let windows = scratch.windows(cx);
            windows.doubts.set(doubts);
            let handle = open(&windows, cx);
            handle
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .unwrap();
            cx.simulate_window_resize(handle, size(px(1920.), px(1080.)));
            close(handle, cx);
            let state = scratch.file().load().unwrap()[0].state;
            assert_eq!(state, SavedState::FullScreen, "doubts: {doubts}");
        }
    }

    /// macOS calls a window hidden as soon as others cover it, or on another Space.
    #[gpui::test]
    fn a_covered_window_is_saved_as_it_is(cx: &mut TestAppContext) {
        let scratch = Scratch::new("covered");
        let windows = scratch.windows(cx);
        windows.doubts.set(false);
        let handle = open(&windows, cx);
        let view = VisualTestContext::from_window(handle, cx);
        view.simulate_visibility_change(WindowVisibility::Hidden);
        for state in [SavedState::FullScreen, SavedState::Windowed] {
            handle
                .update(cx, |_, window, _| window.toggle_fullscreen())
                .unwrap();
            cx.simulate_window_resize(handle, size(px(1920.), px(1080.)));
            settle(cx);
            assert_eq!(scratch.file().load().unwrap()[0].state, state);
        }
    }

    /// Without closing or quitting, as after a crash.
    #[gpui::test]
    fn the_arrangement_is_saved_while_the_app_runs(cx: &mut TestAppContext) {
        let scratch = Scratch::new("running");
        let windows = scratch.windows(cx);
        let handle = open(&windows, cx);
        cx.simulate_window_resize(handle, size(px(1200.), px(800.)));
        settle(cx);
        let saved = arranged(1200, 800, cx);
        assert_eq!(scratch.file().load().unwrap(), std::slice::from_ref(&saved));

        // The same contents aren't written again.
        let show = |layout: &'static str, cx: &mut TestAppContext| {
            handle
                .update(cx, |root, _, cx| {
                    root.downcast::<View>()
                        .ok()
                        .unwrap()
                        .update(cx, |view, cx| {
                            view.0 = layout;
                            cx.notify();
                        })
                })
                .unwrap();
            settle(cx);
        };
        fs::remove_dir_all(&scratch.0).unwrap();
        show("arranged", cx);
        assert!(!scratch.0.exists());
        show("another tab", cx);
        let layout = Some("another tab".into());
        let changed = SavedWindow {
            layout,
            ..saved.clone()
        };
        assert_eq!(scratch.file().load().unwrap(), [changed]);

        // A window that is still opening has to keep its place in the file.
        let default = size(px(1000.), px(700.));
        let place = cx.update(|cx| windows.start_opening(None, &[], default, None, cx).place);
        show("arranged", cx);
        assert_ne!(scratch.file().load().unwrap(), std::slice::from_ref(&saved));
        let second = open(&windows, cx);
        cx.update(|cx| windows.finish_opening(place, cx));
        settle(cx);
        assert_eq!(scratch.file().load().unwrap().len(), 2);
        // One that closes doesn't come back after a crash.
        close(second, cx);
        settle(cx);
        assert_eq!(scratch.file().load().unwrap(), [saved]);
    }

    #[test]
    fn nothing_to_save_leaves_the_file_alone() {
        let scratch = Scratch::new("nothing");
        let writer = Writer {
            file: scratch.file(),
            last: Mutex::default(),
        };
        let window = |width| SavedWindow {
            width,
            height: 700,
            state: SavedState::Windowed,
            place: None,
            layout: None,
        };
        writer.write(vec![window(1000)]);
        assert_eq!(scratch.file().load().unwrap(), [window(1000)]);
        writer.write(vec![]);
        assert_eq!(scratch.file().load().unwrap(), [window(1000)]);
        writer.write(vec![window(900)]);
        writer.write(vec![window(1000)]);
        assert_eq!(scratch.file().load().unwrap(), [window(1000)]);
    }

    /// The disk is busy, or the volume sleeps.
    #[gpui::test]
    fn the_interface_never_waits_for_the_file(cx: &mut TestAppContext) {
        let scratch = Scratch::new("aside");
        let windows = scratch.windows(cx);
        open(&windows, cx);
        let saved = arranged(1000, 700, cx);
        cx.update(|cx| {
            windows.keep(cx);
            assert!(!scratch.0.exists());
            assert_eq!(windows.saved(), std::slice::from_ref(&saved));
        });
        cx.run_until_parked();
        assert_eq!(scratch.file().load().unwrap(), [saved]);
    }

    #[gpui::test]
    fn quitting_with_the_window_open_saves_it(cx: &mut TestAppContext) {
        let scratch = Scratch::new("quit");
        open(&scratch.windows(cx), cx);
        let saved = arranged(1000, 700, cx);
        cx.quit();
        cx.run_until_parked();
        assert_eq!(scratch.file().load().unwrap(), [saved]);
    }

    #[gpui::test]
    fn closing_a_window_before_its_opener_hears_of_it_still_quits(cx: &mut TestAppContext) {
        let scratch = Scratch::new("early-close");
        let windows = scratch.windows(cx);
        let default = size(px(1000.), px(700.));
        let start = |cx: &mut TestAppContext| {
            cx.update(|cx| windows.start_opening(None, &[], default, None, cx).place)
        };
        let (first, second) = (start(cx), start(cx));
        let handle = open(&windows, cx);
        close(handle, cx);
        let saved = arranged(1000, 700, cx);
        assert_eq!(scratch.file().load().unwrap(), [saved]);
        assert!(!cx.update(|cx| windows.is_deserted(cx)));
        let finish =
            |place, cx: &mut TestAppContext| cx.update(|cx| windows.finish_opening(place, cx));
        assert!(!finish(first, cx), "the second is still opening");
        assert!(finish(second, cx));

        let third = start(cx);
        let handle = open(&windows, cx);
        assert!(!finish(third, cx), "a window is open");
        close(handle, cx);
        assert!(cx.update(|cx| windows.is_deserted(cx)));
    }

    #[gpui::test]
    fn a_saved_size_is_kept_within_the_display(cx: &mut TestAppContext) {
        let default = size(px(1440.), px(900.));
        let centered = |wanted: Option<(u32, u32)>| {
            let saved = wanted.map(|(width, height)| SavedWindow {
                width,
                height,
                state: SavedState::Windowed,
                place: None,
                layout: None,
            });
            cx.update(|cx| {
                let windows = Windows::<View>::new(None, |_, _| None, cx);
                windows
                    .start_opening(saved.as_ref(), &[], default, None, cx)
                    .bounds
            })
        };
        let display = area(0., 0., 1920., 1080.);
        assert_eq!(
            centered(None),
            Bounds::centered_at(display.center(), default)
        );
        let restored = centered(Some((1000, 700)));
        assert_eq!(restored.size, size(px(1000.), px(700.)));
        assert_eq!(restored.center(), display.center());
        assert_eq!(centered(Some((10, 10))).size, MIN_SIZE);
        assert_eq!(centered(Some((9000, 9000))), display);
    }

    #[gpui::test]
    fn a_new_window_opens_on_the_display_it_is_asked_for(cx: &mut TestAppContext) {
        let second = DisplayId::new(7);
        cx.simulate_display_added(second, None);
        cx.update(|cx| {
            let primary = cx.primary_display().unwrap().id();
            assert_ne!(primary, second);
            let windows = Windows::<View>::new(None, |_, _| None, cx);
            // One that has gone since is no reason not to open.
            for (on, expected) in [
                (Some(second), second),
                (None, primary),
                (Some(DisplayId::new(99)), primary),
            ] {
                let opening = windows.start_opening(None, &[], MIN_SIZE, on, cx);
                assert_eq!(opening.display, Some(expected));
            }
        });
    }

    #[gpui::test]
    fn new_windows_step_away_from_open_and_opening_ones(cx: &mut TestAppContext) {
        let windows = Scratch::new("cascade").windows(cx);
        cx.update(|cx| {
            let start = || {
                let opening = windows.start_opening(None, &[], size(px(960.), px(760.)), None, cx);
                opening.bounds.origin
            };
            let first = start();
            assert_eq!(start(), first + point(CASCADE, CASCADE));
            assert_eq!(windows.count(), 2);
        });
    }

    #[gpui::test]
    fn displaced_window_leaves_room_for_one_restoring_later(cx: &mut TestAppContext) {
        let original = arranged(960, 760, cx);
        let tag = original.place.unwrap().display;
        let displaced = SavedWindow {
            place: at(0, 0, tag.wrapping_add(1)),
            ..original.clone()
        };
        let windows = Scratch::new("displaced").windows(cx);
        cx.update(|cx| {
            let first = windows.start_opening(
                Some(&displaced),
                std::slice::from_ref(&original),
                MIN_SIZE,
                None,
                cx,
            );
            let second = windows.start_opening(Some(&original), &[], MIN_SIZE, None, cx);
            assert_ne!(first.place, second.place);
            assert_eq!(second.place, original.place);
        });
    }

    const LEFT: u16 = 7;
    const PRIMARY: u16 = 3;
    /// A primary display with a menu bar, and one to its left with a taskbar.
    fn pair() -> [Screen; 2] {
        [
            Screen {
                id: DisplayId::new(1),
                tag: LEFT,
                bounds: area(-1920., -200., 1920., 1080.),
                visible: area(-1920., -200., 1920., 1040.),
            },
            Screen {
                id: DisplayId::new(2),
                tag: PRIMARY,
                bounds: area(0., 0., 2560., 1440.),
                visible: area(0., 25., 2560., 1415.),
            },
        ]
    }
    fn restore(screens: &[Screen], place: Option<SavedPlace>, taken: &[SavedPlace]) -> Opening {
        let wanted = size(px(1000.), px(700.));
        choose(screens, Some(DisplayId::new(2)), place, wanted, taken).unwrap()
    }

    #[test]
    fn a_window_returns_to_its_display() {
        let place = at(100, 50, LEFT);
        let opening = restore(&pair(), place, &[]);
        assert_eq!(opening.bounds, area(-1820., -150., 1000., 700.));
        assert_eq!(opening.display, Some(DisplayId::new(1)));
        assert_eq!(opening.place, place);
        // Being there already doesn't push it away.
        let opening = restore(&pair(), place, &[place.unwrap()]);
        assert_eq!(opening.place, place);
    }

    #[test]
    fn a_window_is_brought_back_into_sight() {
        for (place, x, y) in [
            (at(-300, 900, LEFT), -1920., 140.),
            (at(5000, -5000, LEFT), -1000., -200.),
            (at(20, 0, PRIMARY), 20., 25.),
        ] {
            let opening = restore(&pair(), place, &[]);
            assert_eq!(opening.bounds, area(x, y, 1000., 700.), "{place:?}");
        }
    }

    #[test]
    fn a_missing_display_falls_back_to_the_primary_one() {
        let [left, primary] = pair();
        let opening = restore(&[primary], at(100, 300, LEFT), &[]);
        assert_eq!(opening.bounds, area(100., 300., 1000., 700.));
        assert_eq!(opening.place, at(100, 300, PRIMARY));
        // Another window can already be at the same offset there.
        let opening = restore(&[primary], at(100, 300, LEFT), &[opening.place.unwrap()]);
        assert_eq!(opening.place, at(132, 332, PRIMARY));
        // The primary display itself can be the one that's gone.
        let opening = restore(&[left], at(100, 300, PRIMARY), &[]);
        assert_eq!(opening.display, Some(DisplayId::new(1)));
        let wanted = size(px(1000.), px(700.));
        assert!(choose(&[], None, None, wanted, &[]).is_none());
    }

    #[test]
    fn a_larger_scale_shrinks_the_window_to_fit() {
        let [mut left, primary] = pair();
        left.bounds = area(-960., -100., 960., 540.);
        left.visible = area(-960., -100., 960., 520.);
        let opening = restore(&[left, primary], at(100, 50, LEFT), &[]);
        assert_eq!(opening.bounds, left.visible);
    }

    #[test]
    fn cascading_wraps_inside_the_display() {
        let [_, mut primary] = pair();
        primary.bounds = area(0., 0., 1280., 800.);
        primary.visible = primary.bounds;
        let mut taken = Vec::new();
        for _ in 0..aulora_preferences::MAX_WINDOWS {
            let opening = restore(&[primary], None, &taken);
            let bounds = opening.bounds;
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
            let place = opening.place.unwrap();
            assert!(!taken.contains(&place), "{place:?}");
            taken.push(place);
        }
        // There is no room to move a window that fills the display.
        primary.bounds = area(0., 0., 1000., 700.);
        primary.visible = primary.bounds;
        let first = restore(&[primary], None, &[]);
        let second = restore(&[primary], None, &[first.place.unwrap()]);
        assert_eq!(second.bounds, primary.visible);
    }

    fn normal(width: f32, height: f32, place: Option<SavedPlace>) -> Normal {
        Normal {
            size: size(px(width), px(height)),
            place,
        }
    }

    #[test]
    fn maximizing_keeps_the_bounds_to_return_to() {
        let first = normal(1000., 700., at(40, 40, LEFT));
        let resized = normal(1100., 800., at(90, 60, LEFT));
        let full = normal(1920., 1080., at(0, 0, LEFT));
        let mut tracked = NormalBounds::new(first);
        tracked.changed(resized, resized.size, true);
        tracked.changed(resized, full.size, false);
        assert_eq!(tracked.to_save(), resized, "Wayland and Windows");
        tracked.changed(resized, resized.size, false);
        tracked.changed(full, full.size, false);
        assert_eq!(tracked.to_save(), resized, "X11, state first");
        // X11 reports the new size at the old corner before the new corner.
        let grown = normal(1920., 1080., resized.place);
        tracked.changed(grown, full.size, true);
        tracked.changed(full, full.size, true);
        tracked.changed(full, full.size, false);
        tracked.changed(full, full.size, false);
        assert_eq!(tracked.to_save(), resized, "X11, size first");
        tracked.changed(first, first.size, true);
        assert_eq!(tracked.to_save(), first);
    }

    #[test]
    fn a_window_nobody_moved_does_not_creep() {
        let opened = normal(1000., 700., at(100, 50, LEFT));
        let mut tracked = NormalBounds::new(opened);
        for (place, saved) in [
            (at(102, 50, LEFT), opened.place),
            (at(103, 50, LEFT), at(103, 50, LEFT)),
            (at(102, 50, PRIMARY), at(102, 50, PRIMARY)),
            (None, None),
        ] {
            tracked.changed(normal(1000., 700., place), opened.size, true);
            assert_eq!(tracked.to_save().place, saved);
        }
    }
}
