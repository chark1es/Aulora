use crate::{View, bind};
use aulora_web_trial::{Screen, Trial};
use gpui::{App, ListState, ScrollHandle, WindowOptions, prelude::*};
use std::{borrow::Cow, cell::RefCell};
use wasm_bindgen::prelude::*;

struct Published {
    probe: Box<dyn Fn(f64) -> String>,
    list: ListState,
    page: ScrollHandle,
    screen: Screen,
}
thread_local! {
    static LATEST: RefCell<Option<Published>> = const { RefCell::new(None) };
}

/// Keeps what was drawn last for the tests' probe.
pub fn publish(view: &View, cx: &App) {
    let composer = view.composer.read(cx);
    let draft = composer.content.to_string();
    let composing = composer.marked_range.is_some();
    let template = view.trial.probe(&draft, composing, -1.);
    LATEST.set(Some(Published {
        probe: Box::new(move |top| {
            template.replace("\"scrollTop\":-1.0", &format!("\"scrollTop\":{top}"))
        }),
        list: view.list.clone(),
        page: view.page.clone(),
        screen: view.trial.screen,
    }));
}

fn probe() -> String {
    LATEST.with_borrow(|latest| {
        latest.as_ref().map_or_else(String::new, |latest| {
            let top = match latest.screen {
                Screen::Document => -latest.page.offset().y.as_f32(),
                _ => -latest.list.scroll_px_offset_for_scrollbar().y.as_f32(),
            };
            (latest.probe)(f64::from(top))
        })
    })
}

const FONTS: [&[u8]; 6] = [
    include_bytes!("../../../../crates/ui-gpui/assets/fonts/dmsans-400.ttf"),
    include_bytes!("../../../../crates/ui-gpui/assets/fonts/dmsans-500.ttf"),
    include_bytes!("../../../../crates/ui-gpui/assets/fonts/dmsans-600.ttf"),
    include_bytes!("../../../../crates/ui-gpui/assets/fonts/dmsans-700.ttf"),
    include_bytes!("../../../../crates/ui-gpui/assets/fonts/spacegrotesk-400.ttf"),
    include_bytes!("../../../../crates/ui-gpui/assets/fonts/spacegrotesk-600.ttf"),
];

#[wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    let window = web_sys::window().expect("a browser window");
    let place = window.location();
    let trial = Trial::new(
        &place.search().unwrap_or_default(),
        &place.hash().unwrap_or_default(),
    );
    let probe = Closure::<dyn Fn() -> String>::new(probe);
    let _ = js_sys::Reflect::set(
        &window,
        &JsValue::from_str("auloraProbe"),
        &probe.into_js_value(),
    );
    // One thread: the shared memory that more would need asks for
    // cross-origin isolation, which the pages can't have next to sign-in
    // redirects and embedded files.
    gpui_platform::single_threaded_web().run(move |cx: &mut App| {
        let fonts = FONTS.into_iter().map(Cow::Borrowed).collect();
        cx.text_system()
            .add_fonts(fonts)
            .expect("the bundled fonts");
        bind(cx);
        cx.open_window(WindowOptions::default(), |window, cx| {
            cx.new(|cx| View::new(trial, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
