use aulora_ui_gpui::{Shell, init};
use gpui::TaskExt;
use gpui::{App, Bounds, WindowBounds, WindowDecorations, WindowOptions, px, size};

fn main() {
    if aulora_ui_gpui::report_build_info(cfg!(debug_assertions)) {
        return;
    }
    gpui_platform::application().run(|cx: &mut App| {
        init(cx);
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1112.), px(676.))),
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
