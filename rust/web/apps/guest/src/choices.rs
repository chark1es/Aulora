//! What the guest chose before they were let in.
use crate::part;
use aulora_client_calls::devices::{BACKGROUNDS, Background};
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

/// What can be behind a guest, besides [`BACKGROUNDS`]. Their own picture would have to be kept
/// somewhere.
pub const FIXED: [(&str, &str); 3] = [
    ("room", "My room, as it is"),
    ("light", "My room, a little blurred"),
    ("strong", "My room, blurred"),
];

/// What can't be read is a blur, and never the room.
pub fn chosen(id: &str) -> Background {
    match id {
        "room" => Background::Room,
        "light" => Background::Blur { strong: false },
        id if BACKGROUNDS.iter().any(|(known, ..)| *known == id) => {
            Background::Picture(id.to_owned())
        }
        _ => Background::Blur { strong: true },
    }
}

pub fn id(background: &Background) -> &str {
    match background {
        Background::Room => "room",
        Background::Blur { strong: false } => "light",
        Background::Blur { strong: true } => "strong",
        Background::Picture(id) => id,
    }
}

impl Choices {
    /// The page was loaded again during a visit, and nobody has said anything here since. So
    /// they come in unheard and unseen, whatever they were before.
    pub fn come_back(&self, background: Option<String>) {
        self.microphone.set(false);
        self.camera.set(false);
        if let Some(background) = background {
            *self.background.borrow_mut() = chosen(&background);
        }
    }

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
