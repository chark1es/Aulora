//! What is left to do when the client's own code has failed. Nothing of it runs
//! after that, although the page still looks alive and takes what people type.
use std::cell::Cell;
use wasm_bindgen::JsValue;
use web_sys::window;

/// Outside of every view. `_top` keeps the client's own handler for links away
/// from it. An empty address is that of the page.
const NOTICE: &str = r#"<div class="told" role="alert"><p>Aulora has stopped working on this page. Reload it to go on. What you wrote in the last moment may not be saved, so copy it first if you need it.</p><a class="button" href="" target="_top">Reload</a></div>"#;

/// Call it first of all. The place in the code goes to the browser's console,
/// and nothing of what someone wrote.
pub fn notice_crashes() {
    std::panic::set_hook(Box::new(|panic| {
        thread_local! {
            static SAID: Cell<bool> = const { Cell::new(false) };
        }
        let place = panic.location().map(ToString::to_string);
        let place = format!("Aulora stopped at {}", place.unwrap_or_default());
        web_sys::console::error_1(&JsValue::from_str(&place));
        let around = window().and_then(|window| {
            let document = window.document()?;
            // Nothing outside of an open dialog can be read or clicked.
            let dialog = document.query_selector("dialog[open]").ok().flatten();
            dialog.or_else(|| document.body().map(Into::into))
        });
        if let Some(around) = around.filter(|_| !SAID.replace(true)) {
            let _ = around.insert_adjacent_html("beforeend", NOTICE);
        }
    }));
}
