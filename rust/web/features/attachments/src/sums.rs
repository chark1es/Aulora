//! Whether a file is still the one that was sent. Firefox goes on reading a file that changed
//! on the disk, and what arrives is half old and half new. No page can ask a browser whether
//! it notices that, so this looks in all of them: each part has a sum from when it was sent,
//! and before the upload ends the whole file is read once more.
use js_sys::{ArrayBuffer, Uint8Array};
use leptos::prelude::window;
use std::{cell::RefCell, ops::Range};
use wasm_bindgen_futures::JsFuture;
use web_sys::Blob;

/// The parts that were sent so far, by their bytes.
#[derive(Default)]
pub struct Sums(RefCell<Vec<(Range<u64>, Vec<u8>)>>);

/// The browser works it out beside the page. Nothing if this part can't be read any more, or
/// not all of it. Only one part is in memory for this.
async fn sum(whole: &Blob, bytes: &Range<u64>) -> Option<Vec<u8>> {
    let part = whole
        .slice_with_f64_and_f64(bytes.start as f64, bytes.end as f64)
        .ok()?;
    let read: ArrayBuffer = JsFuture::from(part.array_buffer()).await.ok()?.into();
    if u64::from(read.byte_length()) != bytes.end - bytes.start {
        return None;
    }
    let subtle = window().crypto().ok()?.subtle();
    let sum = subtle.digest_with_str_and_buffer_source("SHA-256", &read);
    let sum = JsFuture::from(sum.ok()?).await.ok()?;
    Some(Uint8Array::new(&sum).to_vec())
}

impl Sums {
    /// Before a part is sent, also if it was sent before. False if the file has changed.
    pub async fn note(&self, whole: &Blob, bytes: &Range<u64>) -> bool {
        let Some(now) = sum(whole, bytes).await else {
            return false;
        };
        let mut all = self.0.borrow_mut();
        if let Some((_, before)) = all.iter().find(|(own, _)| own == bytes) {
            return *before == now;
        }
        all.push((bytes.clone(), now));
        true
    }

    /// Whether all that was sent still stands in the file.
    pub async fn hold(&self, whole: &Blob) -> bool {
        for at in 0.. {
            let next = self.0.borrow().get(at).cloned();
            let Some((bytes, before)) = next else { break };
            if sum(whole, &bytes).await != Some(before) {
                return false;
            }
        }
        true
    }
}
