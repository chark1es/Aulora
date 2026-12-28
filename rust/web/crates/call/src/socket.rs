//! The signalling connection.
use crate::mail::{Event, Mail};
use js_sys::Uint8Array;
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{BinaryType, MessageEvent, WebSocket};

pub struct Socket {
    raw: WebSocket,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut()>,
}

impl Socket {
    /// `turn` marks what comes from this connection and not from an older one.
    pub fn open(url: &str, mail: &Rc<Mail>, turn: u32) -> Option<Self> {
        let raw = WebSocket::new(url).ok()?;
        raw.set_binary_type(BinaryType::Arraybuffer);
        let inbox = Rc::clone(mail);
        let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let bytes = Uint8Array::new(&event.data()).to_vec();
            inbox.push(Event::Message { turn, bytes });
        });
        let inbox = Rc::clone(mail);
        let close = Closure::<dyn FnMut()>::new(move || inbox.push(Event::Closed { turn }));
        raw.set_onmessage(Some(message.as_ref().unchecked_ref()));
        raw.set_onclose(Some(close.as_ref().unchecked_ref()));
        Some(Self {
            raw,
            _message: message,
            _close: close,
        })
    }

    /// Whether it arrives shows in what the server does next.
    pub fn send(&self, bytes: &[u8]) {
        if self.raw.ready_state() == WebSocket::OPEN {
            let _ = self.raw.send_with_u8_array(bytes);
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.raw.set_onmessage(None);
        self.raw.set_onclose(None);
        let _ = self.raw.close();
    }
}
