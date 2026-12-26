mod window;

use aulora_preferences::{MAX_WINDOWS, SavedWindow, ThemeFile, WindowFile, diagnostic_run};
use aulora_ui_gpui::{MoveToWindow, Shell, ThemeChosen, init};
use gpui::{
    AnyWindowHandle, App, Entity, Pixels, QuitMode, Size, WindowBounds, WindowDecorations,
    WindowOptions, px, size,
};
use std::{cell::Cell, rc::Rc};
use window::Windows;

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
            eprintln!("Could not read the saved theme, using dark: {error}");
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
            eprintln!("Could not save the theme: {error}");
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
    windows: Rc<Windows<Shell>>,
    saved: Option<SavedWindow>,
    remaining: &[SavedWindow],
    default: Size<Pixels>,
    moving: Option<Moving>,
    cx: &mut App,
) {
    let opening = windows.start_opening(saved.as_ref(), remaining, default, cx);
    let place = opening.place;
    let layout = moving
        .as_ref()
        .map(|m| m.request.layout.clone())
        .or_else(|| saved.and_then(|saved| saved.layout));
    // A window handle alone does not keep its chat alive if it is closed
    // while the platform is still creating the destination window.
    let source = moving.as_ref().map(|m| m.source.clone());
    let request = moving.as_ref().map(|m| m.request.clone());
    let group = windows.clone();
    let accepted = Rc::new(Cell::new(false));
    let ready = accepted.clone();
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(opening.bounds)),
            display_id: opening.display,
            window_min_size: Some(window::MIN_SIZE),
            titlebar: None,
            app_owns_titlebar_drag: true,
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        },
        move |window, cx| {
            let shell = Shell::open(window, cx);
            if !diagnostic_run() {
                remember_theme(ThemeFile::for_this_run(), &shell, group.clone(), cx);
                let peer = source.or_else(|| group.views().into_iter().next());
                shell.update(cx, |s, cx| s.join_desktop(peer.as_ref(), cx));
            }
            if let Some(layout) = layout
                && !shell.update(cx, |s, cx| s.restore_layout(&layout, window, cx))
            {
                eprintln!("Could not use the saved layout, using the default");
            } else {
                if let Some(request) = request {
                    shell.update(cx, |s, cx| s.receive_move(&request, cx));
                }
                ready.set(true);
            }
            group.remember(&shell, window, cx);
            window
                .subscribe(
                    &shell,
                    cx,
                    move |shell, request: &MoveToWindow, window, cx| {
                        if group.count() >= MAX_WINDOWS {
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
            eprintln!("Could not open a window: {error}");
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
                let _ = handle.update(cx, |_, w, _| w.activate_window());
            }
        }
    })
    .detach();
}

fn main() {
    if aulora_ui_gpui::report_build_info(cfg!(debug_assertions)) {
        return;
    }
    gpui_platform::application().run(|cx: &mut App| {
        init(cx);
        // By default GPUI quits outside macOS once no window is open, even if
        // one is still opening. `Windows` waits for it instead.
        cx.set_quit_mode(QuitMode::Explicit);
        let height = if std::env::var_os("M0B_XVFB").is_some()
            && std::env::var_os("M0B_MEASURE").is_some()
        {
            1800.
        } else {
            900.
        };
        let file = WindowFile::for_this_run();
        let saved = file
            .as_ref()
            .map(|file| {
                file.load().unwrap_or_else(|error| {
                    eprintln!("Could not read the saved windows, using the default: {error}");
                    Vec::new()
                })
            })
            .unwrap_or_default();
        let windows = Windows::new(file, Shell::snapshot, cx);
        let default = size(px(1440.), px(height));
        if saved.is_empty() {
            open(windows.clone(), None, &[], default, None, cx);
        }
        let mut records = saved.into_iter();
        while let Some(record) = records.next() {
            open(
                windows.clone(),
                Some(record),
                records.as_slice(),
                default,
                None,
                cx,
            );
        }
        cx.activate(true);
    });
}
