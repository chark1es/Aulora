//! Small helpers for what the browser takes and gives as plain objects.
use js_sys::{Object, Reflect};
use wasm_bindgen::JsValue;

/// Milliseconds on a clock that nobody sets.
pub fn now() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0.0, |clock| clock.now())
}

pub fn is_hidden() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden())
}

pub fn object(fields: &[(&str, JsValue)]) -> Object {
    let object = Object::new();
    for (name, value) in fields {
        set(&object, name, value);
    }
    object
}

/// Nothing here is frozen, so it can't fail in a way that matters.
pub fn set(object: &JsValue, name: &str, value: &JsValue) {
    let _ = Reflect::set(object, &name.into(), value);
}

pub fn get(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

pub fn text(object: &JsValue, name: &str) -> String {
    get(object, name).as_string().unwrap_or_default()
}

pub fn number(object: &JsValue, name: &str) -> u32 {
    get(object, name).as_f64().unwrap_or_default() as u32
}

/// Whether the browser is built on Chromium, whatever it is called. No other engine has
/// this, and Chrome on an iPhone, which is Safari inside, hasn't either.
pub fn is_chromium() -> bool {
    web_sys::window()
        .is_some_and(|window| !get(&window.navigator(), "userAgentData").is_undefined())
}

/// The browser and the system, as LiveKit knows them. It treats some of them
/// in a different way.
pub fn browser() -> (&'static str, &'static str) {
    let agent = web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .unwrap_or_default();
    let has = |name| agent.contains(name);
    let browser = if has("Firefox/") {
        "firefox"
    } else if has("Chrome/") {
        "chrome"
    } else {
        "safari"
    };
    let system = if has("iPhone") || has("iPad") {
        "ios"
    } else if has("Android") {
        "android"
    } else if has("Linux") {
        "linux"
    } else if has("Windows") {
        "windows"
    } else {
        "macos"
    };
    (browser, system)
}
