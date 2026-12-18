use aulora_ui_gpui::{Shell, init};
use gpui::TaskExt;
use gpui::{App, Bounds, WindowBounds, WindowDecorations, WindowOptions, px, size};

fn main() {
    if aulora_ui_gpui::report_build_info(cfg!(debug_assertions)) {
        return;
    }
    gpui_platform::application().run(|cx: &mut App| {
        init(cx);
        let height = if std::env::var_os("M0B_XVFB").is_some()
            && std::env::var_os("M0B_MEASURE").is_some()
        {
            1800.
        } else {
            900.
        };
        let bounds = Bounds::centered(None, size(px(1440.), px(height)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(640.), px(676.))),
                titlebar: None,
                app_owns_titlebar_drag: true,
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            },
            Shell::open,
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.activate(true);
    });
}
