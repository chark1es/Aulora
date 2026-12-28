//! What the guest chose before they were let in.
use crate::part;
use aulora_client_calls::devices::Background;
use aulora_web_call::{Covering, MakeCover, Told, behind, uncovered};
use std::{
    cell::{Cell, RefCell},
    pin::Pin,
};
use wasm_bindgen::JsValue;

pub struct Choices {
    pub microphone: Cell<bool>,
    pub camera: Cell<bool>,
    /// The names that the browser has for the devices. Empty is its own choice.
    pub microphone_id: RefCell<String>,
    pub camera_id: RefCell<String>,
    pub background: RefCell<Background>,
    /// Loads what covers it, for whoever wants that.
    covers: Covers,
}

/// `None` if it couldn't be loaded.
type Covers = fn() -> Pin<Box<dyn Future<Output = Option<MakeCover>>>>;

impl Default for Choices {
    fn default() -> Self {
        Self {
            microphone: Cell::new(true),
            // Nobody is shown who hasn't asked for it.
            camera: Cell::new(false),
            microphone_id: RefCell::default(),
            camera_id: RefCell::default(),
            background: RefCell::new(Background::Room),
            covers: || Box::pin(part::covers()),
        }
    }
}

impl Choices {
    /// What is put behind the guest, or nothing if they show their room. After an error their
    /// camera stays off.
    pub async fn covering(&self, told: Told) -> Result<Option<Covering>, JsValue> {
        // A guest has no picture of their own here.
        let behind = behind(&self.background.borrow(), || None);
        let Some(behind) = behind else {
            return Ok(None);
        };
        let make = (self.covers)().await.ok_or_else(uncovered)?;
        Ok(Some(make(behind, told)))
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
