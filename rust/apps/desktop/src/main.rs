mod desktop;
mod instance;
mod motion;
mod session;
mod tray;
mod window;

use aulora_preferences::{
    MAX_WINDOWS, SavedWindow, ThemeFile, WindowFile, diagnostic_run, is_link, run_dir,
    run_in_memory,
};
use aulora_ui_gpui::{
    MoveToWindow, Shell, ThemeChosen,
    diagnostics::{self, Level, record},
    init, use_own_dialogs,
};
use desktop::Desktop;
use gpui::{
    AnyWindowHandle, App, Entity, Pixels, QuitMode, Size, WindowDecorations, WindowOptions, px,
    size,
};
use std::{cell::Cell, rc::Rc};
use window::Windows;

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
    /// The system wants the app to end, and something would be lost.
    Quit,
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
        if let Some(file) = &file
            && let Err(error) = file.save(chosen.0)
        {
            report("theme", format!("Could not save the theme: {error}"));
        }
    })
    .detach();
}

struct Moving {
    window: AnyWindowHandle,
    source: Entity<Shell>,
    request: MoveToWindow,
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
    let opening = windows.start_opening(saved.as_ref(), remaining, default, cx);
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
    let parked = desktop.parked();
    let request = moving.as_ref().map(|m| m.request.clone());
    let group = desktop.clone();
    let accepted = Rc::new(Cell::new(false));
    let ready = accepted.clone();
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(window::bounds_for(state, opening.bounds)),
            display_id: opening.display,
            window_min_size: Some(window::MIN_SIZE),
            titlebar: system_buttons().then(|| gpui::TitlebarOptions {
                title: None,
                appears_transparent: true,
                // Centred in the 48 px title bar.
                traffic_light_position: Some(gpui::point(px(18.), px(17.))),
            }),
            app_owns_titlebar_drag: true,
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        },
        move |window, cx| {
            let shell = Shell::open(window, cx);
            if !group.is_diagnostic() {
                // A test leaves the reader's own choice alone.
                let theme = (!cfg!(test)).then(ThemeFile::for_this_run).flatten();
                remember_theme(theme, &shell, group.windows.clone(), cx);
                let peer = source.or_else(|| group.peer());
                shell.update(cx, |s, cx| s.join_desktop(peer.as_ref(), cx));
            }
            let mut complete = true;
            if let Some(parked) = parked {
                complete = shell.update(cx, |s, cx| s.take_over(&parked, window, cx));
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
            if system_buttons() {
                shell.update(cx, |s, cx| s.use_system_buttons(cx));
            }
            group.windows.remember(&shell, opened_with, window, cx);
            group.attach(&shell, complete, window, cx);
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
        },
    );
    cx.spawn(async move |cx| {
        let result = opened.await;
        if let Err(error) = &result {
            report("windows", format!("Could not open a window: {error}"));
        }
        if cx.update(|cx| windows.finish_opening(place, cx)) {
            return;
        }
        if let Some(moving) = moving {
            let opened = result.is_ok() && accepted.get();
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
            .map(|it| format!("{}:{}", it.file(), it.line()));
        let crash = format!("panicked at {}", place.unwrap_or_default());
        let _ = std::fs::write(&file, diagnostics::redact(&crash));
        record(Level::Error, "crash", crash);
        before(panic);
    }));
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
    if aulora_ui_gpui::report_build_info(cfg!(debug_assertions)) {
        return;
    }
    let (events, received) = async_channel::unbounded();
    // Read only links, which `Event::Open` treats as untrusted.
    // nosemgrep: rust.lang.security.args.args
    let link = std::env::args().skip(1).find(|it| is_link(it.as_ref()));
    // Held until the app ends.
    let mut _instance = None;
    if !cfg!(target_os = "macos")
        && let Some(dir) = run_dir()
    {
        match instance::start(&dir, link.as_deref(), events.clone()) {
            Ok(instance::Start::HandedOver) => return,
            Ok(first) => _instance = Some(first),
            // Better a second app than none, but the files belong to the one
            // that has the lock.
            Err(error) => {
                run_in_memory();
                report(
                    "instance",
                    format!("Could not reach the running app, so this one saves nothing: {error}"),
                );
            }
        }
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
        let ending = received.clone();
        cx.on_app_quit(move |_| {
            ending.close();
            async {}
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
    use gpui::{
        Empty, KeyUpEvent, Keystroke, PromptButton, PromptLevel, TestAppContext, VisualTestContext,
    };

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
