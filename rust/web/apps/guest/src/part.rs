//! The other file: the devices, the engine and the call. `build.sh` cuts the page
//! apart at [`load`]. Reach what it returns from nowhere else, or all of it moves
//! into the first file.
use crate::{choices::Choices, devices, room};
use aulora_web_call::MakeCover;
use aulora_web_client::Http;
use serde_json::Value;
use std::rc::Rc;
use wasm_split_helpers::{SplitLoaderError, wasm_split};
use web_sys::HtmlElement;

/// What ends something that runs.
pub type End = Box<dyn FnOnce()>;
/// Starts the check of the devices, and draws it.
type Check = fn(&HtmlElement, &Rc<Choices>) -> End;

/// Somebody who was let in.
pub struct Entry {
    pub http: Http,
    pub token: String,
    pub choices: Rc<Choices>,
    /// They want to go.
    pub left: Box<dyn Fn()>,
}

/// A call that runs.
pub trait Running {
    /// The newest answer to `watch`.
    fn hear(&self, view: &Value);
    /// It is over. Closes everything.
    fn end(&self);
}

#[derive(Clone, Copy)]
pub struct Part {
    /// Draws the check of the devices, which ends with what it returns.
    pub check: Check,
    /// Shows the call. `None` if the answer can't be read.
    pub enter: fn(Entry, &Value) -> Option<Rc<dyn Running>>,
}

#[wasm_split(call, fallible)]
fn call() -> Result<Part, SplitLoaderError> {
    Ok(Part {
        check: devices::check,
        enter: room::enter,
    })
}

/// `None` if it couldn't be loaded. Asking again tries again.
pub async fn load() -> Option<Part> {
    call().await.ok()
}

#[wasm_split(cover, fallible)]
fn cover() -> Result<MakeCover, SplitLoaderError> {
    Ok(aulora_web_call::cover())
}

/// What covers a room, in a file of its own, for the few who choose that.
pub async fn covers() -> Option<MakeCover> {
    cover().await.ok()
}
