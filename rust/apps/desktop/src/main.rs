mod acting;
#[cfg(test)]
mod board_tests;
mod body;
mod calls;
mod chat;
mod desktop;
mod disk;
#[cfg(test)]
mod drive_tests;
mod earlier;
mod instance;
mod lapsed;
mod licences;
mod motion;
#[cfg(test)]
mod notes;
mod notices;
mod past;
mod people;
#[cfg(test)]
mod people_tests;
mod region;
mod saving;
#[cfg(test)]
mod services;
mod session;
#[cfg(test)]
mod settings_tests;
mod sign_in;
mod spare;
mod tray;
mod trust;
mod undrawn;
mod unsaved;
mod update;
mod window;
mod workspace;

use async_channel::Sender;
use aulora_preferences::{
    MAX_WINDOWS, SavedState, SavedWindow, ThemeFile, WindowFile, diagnostic_run, is_link, run_dir,
    run_in_memory,
};
use aulora_ui_gpui::{
    MoveToWindow, Shell, ThemeChosen,
    diagnostics::{self, Level, record},
    init, use_own_dialogs,
};
use desktop::Desktop;
use gpui::{
    AnyWindowHandle, App, DisplayId, Entity, Pixels, QuitMode, Size, WindowDecorations,
    WindowOptions, px, size,
};
use instance::Handed;
use std::{cell::Cell, path::Path, rc::Rc, sync::Arc};
use window::{Opening, Windows};

/// Names the app to the system, as its desktop entry in `packaging` does.
/// Wayland lets only a window with a name ask to come to the front.
const APP_ID: &str = "dev.spwnd.aulora";

const DEFAULT_SIZE: Size<Pixels> = size(px(1440.), px(900.));

/// What reaches the app from outside its windows, from any thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Started again, so come to the front.
    Show,
    /// A link, as it came. It can hold anything.
    Open(String),
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    TrayPresent(bool),
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Tray(tray::Choice),
    ReducedMotion(bool),
    /// Someone clicked on a notice, by its ID.
    Notice(String),
    /// The system wants the app to end, and something would be lost.
    Quit,
    /// Someone logs out, and the desktop waits for an answer.
    #[cfg(target_os = "linux")]
    SessionEnds,
}

/// Errors go to the terminal and to the Diagnostics screen.
fn report(area: &'static str, message: String) {
    eprintln!("{message}");
    record(Level::Error, area, message);
}

fn remember_theme(
    file: Option<ThemeFile>,
    shell: &Entity<Shell>,
    windows: Rc<Windows<Shell>>,
    cx: &mut App,
) {
    let file = file.map(Arc::new);
    if let Some(file) = &file
        && windows.views().is_empty()
    {
        let theme = file.load().unwrap_or_else(|error| {
            report(
                "theme",
                format!("Could not read the saved theme, using dark: {error}"),
            );
            Default::default()
        });
        shell.update(cx, |shell, cx| shell.restore_theme(theme, cx));
    }
    cx.subscribe(shell, move |source, chosen: &ThemeChosen, cx| {
        for peer in windows.views() {
            if peer != source {
                peer.update(cx, |other, cx| other.restore_theme(chosen.0, cx));
            }
        }
        if let Some(file) = &file {
            let (file, theme) = (file.clone(), chosen.0);
            disk::write("theme", cx, move || {
                if let Err(error) = file.save(theme) {
                    report("theme", format!("Could not save the theme: {error}"));
                }
            });
        }
    })
    .detach();
}

struct Moving {
    /// Where the tab was dropped, or else that of the window it comes from.
    display: Option<DisplayId>,
    window: AnyWindowHandle,
    source: Entity<Shell>,
    request: MoveToWindow,
}

fn window_options(state: SavedState, opening: &Opening) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(window::bounds_for(state, opening.bounds)),
        display_id: opening.display,
        window_min_size: Some(window::MIN_SIZE),
        app_id: Some(APP_ID.into()),
        titlebar: system_buttons().then(|| gpui::TitlebarOptions {
            title: None,
            appears_transparent: true,
            // Centred in the 48 px title bar.
            traffic_light_position: Some(gpui::point(px(18.), px(17.))),
        }),
        app_owns_titlebar_drag: true,
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    }
}

fn open(
    desktop: Rc<Desktop>,
    saved: Option<SavedWindow>,
    remaining: &[SavedWindow],
    default: Size<Pixels>,
    moving: Option<Moving>,
    cx: &mut App,
) {
    let windows = desktop.windows.clone();
    let on = moving.as_ref().and_then(|moving| moving.display);
    let opening = windows.start_opening(saved.as_ref(), remaining, default, on, cx);
    let place = opening.place;
    let state = saved.as_ref().map(|it| it.state).unwrap_or_default();
    let opened_with = saved.as_ref().and_then(|it| it.layout.clone());
    let layout = moving
        .as_ref()
        .map(|m| m.request.layout.clone())
        .or_else(|| saved.and_then(|saved| saved.layout));
    // A window handle alone does not keep its chat alive if it is closed
    // while the platform is still creating the destination window.
    let source = moving.as_ref().map(|m| m.source.clone());
    let request = moving.as_ref().map(|m| m.request.clone());
    let moves = request.is_some();
    let group = desktop.clone();
    let accepted = Rc::new(Cell::new(false));
    let ready = accepted.clone();
    let opened = cx.open_window(window_options(state, &opening), move |window, cx| {
        let shell = Shell::open(window, cx);
        if !group.is_diagnostic() {
            // A test leaves the reader's own choice alone.
            let theme = (!cfg!(test)).then(ThemeFile::for_this_run).flatten();
            remember_theme(theme, &shell, group.windows.clone(), cx);
            let peer = source.or_else(|| group.peer());
            shell.update(cx, |s, cx| s.join_desktop(peer.as_ref(), cx));
            // Before its layout, which names servers.
            group.dress(&shell, peer.is_none(), cx);
        }
        let mut refused = vec![];
        // Now, since the last window can have closed while this one opened.
        if let Some(parked) = group.parked() {
            refused = shell.update(cx, |s, cx| s.take_over(&parked, window, cx));
            // The tab's window has closed, and the tab came with all the others.
            ready.set(true);
        } else if let Some(layout) = layout
            && !shell.update(cx, |s, cx| s.restore_layout(&layout, window, cx))
        {
            report(
                "windows",
                "Could not use the saved layout, using the default".into(),
            );
            // A layout that moves between windows isn't in the file.
            if request.is_none() {
                group.windows.set_aside();
            }
        } else if let Some(request) = request {
            let taken = shell.update(cx, |s, cx| s.receive_move(&request, cx));
            ready.set(taken);
        }
        if moves && !ready.get() {
            // The tab stays where it was, and this window goes again. Nothing may
            // rely on it until then, as closing the other one would.
            return shell;
        }
        if system_buttons() {
            shell.update(cx, |s, cx| s.use_system_buttons(cx));
        }
        group.windows.remember(&shell, opened_with, window, cx);
        group.attach(&shell, refused, window, cx);
        window
            .subscribe(
                &shell,
                cx,
                move |shell, request: &MoveToWindow, window, cx| {
                    if group.windows.count() >= MAX_WINDOWS {
                        shell.update(cx, |s, cx| s.finish_move(request, false, window, cx));
                        return;
                    }
                    open(
                        group.clone(),
                        None,
                        &[],
                        size(px(960.), px(760.)),
                        Some(Moving {
                            display: request.display.or_else(|| Some(window.display(cx)?.id())),
                            window: window.window_handle(),
                            source: shell,
                            request: request.clone(),
                        }),
                        cx,
                    );
                },
            )
            .detach();
        shell
    });
    cx.spawn(async move |cx| {
        let result = opened.await;
        if let Err(error) = &result {
            report("windows", format!("Could not open a window: {error}"));
            if cx.update(undrawn::give_up) {
                return;
            }
        } else {
            undrawn::opened();
        }
        if cx.update(|cx| windows.finish_opening(place, cx)) {
            return;
        }
        if result.is_err() {
            desktop.failed();
        }
        if let Some(moving) = moving {
            // The new window can have been closed again already. Then the tab is
            // nowhere else, so its source keeps it.
            let alive = result
                .as_ref()
                .is_ok_and(|handle| handle.update(cx, |_, _, _| ()).is_ok());
            let opened = alive && accepted.get();
            let _ = moving.window.update(cx, |_, w, cx| {
                moving
                    .source
                    .update(cx, |s, cx| s.finish_move(&moving.request, opened, w, cx));
            });
            if let Ok(handle) = result {
                let _ = handle.update(cx, |_, w, _| {
                    if opened {
                        w.activate_window();
                    } else {
                        // The tab stayed where it was, so this shows nothing.
                        w.remove_window();
                    }
                });
            }
        }
        cx.update(|cx| desktop.opened(cx));
    })
    .detach();
}

/// macOS draws its own window buttons over the title bar. Diagnostic runs keep
/// the layout that the recorded pointer positions were made with.
fn system_buttons() -> bool {
    cfg!(target_os = "macos") && !diagnostic_run()
}

/// The end of a source file's path, from its package on. What comes before says
/// where the app was built, and would be removed together with the rest.
fn in_source(path: &str) -> String {
    let parts: Vec<_> = path.split(['/', '\\']).collect();
    let Some(source) = parts.iter().rposition(|part| *part == "src") else {
        return parts[parts.len() - 1].to_owned();
    };
    // Our own files have a path within the repository, and a dependency's
    // folder ends in its version. Any other folder can have a person's name.
    let own = ["apps", "crates"].contains(&parts[0]);
    let versioned = |folder: &str| {
        let version = folder.rsplit_once('-').map(|(_, version)| version);
        version.is_some_and(|it| it.contains('.') && it.starts_with(|c: char| c.is_ascii_digit()))
    };
    let known = source > 0 && (own || versioned(parts[source - 1]));
    parts[source - usize::from(known)..].join("/")
}

/// Leaves a report of a crash where the next start finds it.
fn keep_crashes() {
    let Some(file) = run_dir().map(|dir| dir.join("crash")) else {
        return;
    };
    if let Ok(crash) = std::fs::read_to_string(&file) {
        // Its last line is the panic itself.
        let last = crash.lines().last().unwrap_or_default();
        record(Level::Error, "last run", last);
        let _ = std::fs::remove_file(&file);
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // The payload can quote private text, so keep only the place. The log
        // stays in memory, since nobody has seen what is in it.
        let place = panic
            .location()
            .map(|it| format!("{}:{}", in_source(it.file()), it.line()));
        let crash = format!("panicked at {}", place.unwrap_or_default());
        let _ = std::fs::write(&file, diagnostics::redact(&crash));
        record(Level::Error, "crash", crash);
        before(panic);
    }));
}

/// Settles which app has the files. [`instance::Start::HandedOver`] means that
/// this one has to end. `None` leaves it without files: another app that didn't
/// answer still has them, and two would undo each other's changes.
fn take_place(dir: &Path, link: Option<&str>, handing: Sender<Handed>) -> Option<instance::Start> {
    match instance::start(dir, link, handing) {
        Ok(start) => Some(start),
        Err(error) => {
            run_in_memory();
            report(
                "instance",
                format!("Could not reach the running app, so this one saves nothing: {error}"),
            );
            None
        }
    }
}

/// What every window relies on. Call this before the first one opens.
fn prepare(cx: &mut App) {
    init(cx);
    // Linux has no dialogs of its own. macOS would put the keyboard on the
    // answer that loses the work, so ask in the same way everywhere.
    use_own_dialogs(cx);
    // By default GPUI quits outside macOS once no window is open, even if
    // one is still opening. `Windows` waits for it instead.
    cx.set_quit_mode(QuitMode::Explicit);
}

fn main() {
    // An update of a Mac app that only an administrator may change. Nothing else runs then.
    if let Some(worked) = aulora_client_update::exchange_only() {
        std::process::exit(i32::from(!worked));
    }
    if aulora_ui_gpui::report_build_info(cfg!(debug_assertions)) {
        return;
    }
    let (events, received) = async_channel::unbounded();
    let (handing, handed) = async_channel::unbounded();
    // Read only links, which `Event::Open` treats as untrusted.
    // nosemgrep: rust.lang.security.args.args
    let link = std::env::args().skip(1).find(|it| is_link(it.as_ref()));
    // Held until the app ends.
    let mut _instance = None;
    let mut saves = true;
    // A Mac brings the running app to the front by itself. But anybody can start the program
    // directly, and two would each write their own list of who is signed in.
    if let Some(dir) = run_dir() {
        _instance = take_place(&dir, link.as_deref(), handing);
        if matches!(_instance, Some(instance::Start::HandedOver)) {
            return;
        }
        // Better a second app than none.
        saves = _instance.is_some();
    }
    keep_crashes();
    if let Some(link) = link {
        let _ = events.try_send(Event::Open(link));
    }
    let application = gpui_platform::application();
    let sent = events.clone();
    application.on_open_urls(move |urls| {
        for url in urls {
            let _ = sent.try_send(Event::Open(url));
        }
    });
    let sent = events.clone();
    application.on_reopen(move |_| {
        let _ = sent.try_send(Event::Show);
    });
    #[cfg(target_os = "macos")]
    session::install();
    application.run(move |cx: &mut App| {
        prepare(cx);
        let (numbers, days) = region::names();
        aulora_drive_gpui::set_region(&numbers, &days, cx);
        let default = if std::env::var_os("M0B_XVFB").is_some()
            && std::env::var_os("M0B_MEASURE").is_some()
        {
            size(px(1440.), px(1800.))
        } else {
            DEFAULT_SIZE
        };
        let file = WindowFile::for_this_run();
        let saved = file
            .as_ref()
            .map(|file| {
                file.load().unwrap_or_else(|error| {
                    report(
                        "windows",
                        format!("Could not read the saved windows, using the default: {error}"),
                    );
                    Vec::new()
                })
            })
            .unwrap_or_default();
        let desktop = Desktop::new(Windows::new(file, Shell::snapshot, cx), events, cx);
        if !saves {
            desktop.warn_unsaved();
        }
        if saved.is_empty() {
            open(desktop.clone(), None, &[], default, None, cx);
        }
        let mut records = saved.into_iter();
        while let Some(record) = records.next() {
            open(
                desktop.clone(),
                Some(record),
                records.as_slice(),
                default,
                None,
                cx,
            );
        }
        // A link that comes now has to start the next app instead.
        let ending = handed.clone();
        cx.on_app_quit(move |_| {
            instance::refuse(&ending);
            async {}
        })
        .detach();
        let taking = desktop.clone();
        cx.spawn(async move |cx| {
            while let Ok(handed) = handed.recv().await {
                cx.update(|cx| taking.take(handed, cx));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(event) = received.recv().await {
                cx.update(|cx| desktop.handle(event, cx));
            }
        })
        .detach();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_preferences::saves_nothing;
    use gpui::{
        Empty, KeyUpEvent, Keystroke, PromptButton, PromptLevel, TestAppContext, VisualTestContext,
    };

    #[test]
    fn the_app_is_named_as_in_its_desktop_entry() {
        let packaging = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging");
        // The file's own name is what Wayland compares with.
        let entry = std::fs::read_to_string(packaging.join(format!("{APP_ID}.desktop"))).unwrap();
        let named = format!("StartupWMClass={APP_ID}");
        assert!(entry.lines().any(|line| line == named));
    }

    #[test]
    fn every_window_asks_for_its_name_and_its_saved_state() {
        let bounds = gpui::Bounds::new(gpui::point(px(10.), px(20.)), DEFAULT_SIZE);
        let opening = Opening {
            bounds,
            display: None,
            place: None,
        };
        let options = window_options(SavedState::Maximized, &opening);
        assert_eq!(options.app_id.as_deref(), Some(APP_ID));
        let maximized = gpui::WindowBounds::Maximized(bounds);
        assert_eq!(options.window_bounds, Some(maximized));
    }

    #[test]
    fn a_crash_says_where_without_saying_who_built_it() {
        let registry = "/home/eli/src/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f";
        let dependency = format!("{registry}/gpui-0.3.0/src/platform/window.rs");
        for (path, kept) in [
            ("crates/ui-gpui/src/lib.rs", "ui-gpui/src/lib.rs"),
            ("src/main.rs", "src/main.rs"),
            (dependency.as_str(), "gpui-0.3.0/src/platform/window.rs"),
            (
                r"C:\Users\Eli Rowan\zbus-5.19.0\src\lib.rs",
                "zbus-5.19.0/src/lib.rs",
            ),
            ("/home/eli/build.rs", "build.rs"),
            ("/home/eli/src/main.rs", "src/main.rs"),
            ("/home/eli-2/src/main.rs", "src/main.rs"),
        ] {
            let place = format!("{}:42", in_source(path));
            assert_eq!(place, format!("{kept}:42"));
            // Reports go through this as well.
            assert_eq!(diagnostics::redact(&place), place);
        }
    }

    /// A trial that isn't in the list would run with the files of whoever started it.
    #[test]
    fn every_trial_of_the_shell_is_known_as_one() {
        let shell = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/ui-gpui/src");
        let mut folders = vec![shell];
        let mut found = std::collections::BTreeSet::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|it| it == "rs") {
                    let text = std::fs::read_to_string(path).unwrap();
                    // A quote within a text neither begins nor ends one.
                    let text = text.replace("\\\"", "");
                    let words = text.split('"').filter(|word| word.starts_with("--"));
                    let is_flag = |word: &&str| {
                        word[2..]
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b == b'-')
                    };
                    let words = words.filter(is_flag).filter(|word| word.len() > 2);
                    found.extend(words.map(str::to_owned));
                }
            }
        }
        // This one prints a line, and no app starts.
        assert!(found.remove("--build-info"));
        let known: std::collections::BTreeSet<String> = aulora_preferences::TRIALS
            .iter()
            .map(|&flag| flag.to_owned())
            .collect();
        assert_eq!(found, known);
    }

    #[test]
    fn a_second_app_that_reaches_nobody_saves_nothing() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/place-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = || take_place(&dir, None, async_channel::unbounded().0);
        // Another app has the files and doesn't answer.
        let deaf = std::fs::File::create(dir.join("instance.lock")).unwrap();
        deaf.lock().unwrap();
        assert!(!saves_nothing());
        assert!(start().is_none());
        assert!(saves_nothing());
        drop(deaf);
        assert!(matches!(start(), Some(instance::Start::First(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn questions_start_at_the_safe_answer_on_every_system(cx: &mut TestAppContext) {
        cx.update(prepare);
        let window = cx.add_window(|_, _| Empty);
        let mut view = VisualTestContext::from_window(window.into(), cx);
        let mut answer = view.update(|window, cx| {
            let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Quit")];
            window.prompt(PromptLevel::Warning, "Quit?", None, &answers, cx)
        });
        view.run_until_parked();
        assert!(!view.has_pending_prompt(), "the system would ask");
        assert_eq!(answer.try_recv(), Ok(None));
        view.simulate_keystrokes("enter");
        view.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        view.run_until_parked();
        assert_eq!(answer.try_recv(), Ok(Some(0)));
    }
}
