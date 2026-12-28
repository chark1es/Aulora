//! What the guest chose before they were let in.
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsValue;

pub struct Choices {
    pub microphone: Cell<bool>,
    pub camera: Cell<bool>,
    /// The names that the browser has for the devices. Empty is its own choice.
    pub microphone_id: RefCell<String>,
    pub camera_id: RefCell<String>,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            microphone: Cell::new(true),
            // Nobody is shown who hasn't asked for it.
            camera: Cell::new(false),
            microphone_id: RefCell::default(),
            camera_id: RefCell::default(),
        }
    }
}

/// As `getUserMedia` takes it.
pub fn device(id: &str) -> JsValue {
    if id.is_empty() {
        return JsValue::TRUE;
    }
    let (wanted, exact) = (js_sys::Object::new(), js_sys::Object::new());
    let _ = js_sys::Reflect::set(&exact, &"exact".into(), &id.into());
    let _ = js_sys::Reflect::set(&wanted, &"deviceId".into(), &exact);
    wanted.into()
}
