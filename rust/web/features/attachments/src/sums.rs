//! Reading a file that somebody has picked, and whether it is still the one that was sent.
//!
//! What a browser does with a file that changes on the disk differs. Chromium refuses to read
//! it. Firefox goes on, and what arrives is half old and half new. The WebKit of the tests on
//! Linux never ends a request that has such a file in it. No page can ask which kind it is on,
//! so this is the same in all of them: a part is read here and sent from memory, it has a sum
//! from then, and before the upload ends the whole file is read once more.
use aulora_web_shell::pause;
use futures_channel::oneshot::{self, Sender};
use js_sys::{Array, ArrayBuffer, Uint8Array};
use leptos::{prelude::window, task::spawn_local};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ops::Range,
    rc::Rc,
    time::Duration,
};
use wasm_bindgen_futures::JsFuture;
use web_sys::Blob;

/// A browser that says nothing for so long doesn't get at the file any more.
const PATIENCE: Duration = Duration::from_secs(30);
/// So many parts are in memory at once, of all files together. No browser sends more to one
/// server at a time either.
const AT_ONCE: usize = 6;

/// All that is in here. Nothing if it can't be read, or not in time.
pub async fn read(part: &Blob) -> Option<ArrayBuffer> {
    let bytes = part.array_buffer();
    let (done, end) = oneshot::channel();
    // Whichever comes first.
    let done = Rc::new(Cell::new(Some(done)));
    let late = done.clone();
    spawn_local(async move {
        let bytes = JsFuture::from(bytes).await.ok().map(ArrayBuffer::from);
        if let Some(done) = done.take() {
            let _ = done.send(bytes);
        }
    });
    spawn_local(async move {
        pause(PATIENCE).await;
        if let Some(done) = late.take() {
            let _ = done.send(None);
        }
    });
    end.await.ok().flatten()
}

thread_local! {
    /// How many parts are in memory, and who waits for room.
    static PARTS: RefCell<(usize, VecDeque<Sender<()>>)> = const { RefCell::new((0, VecDeque::new())) };
}

/// Room for one part, for as long as this is kept.
pub struct Room;

pub async fn room() -> Room {
    let turn = PARTS.with_borrow_mut(|(taken, waiting)| {
        if *taken < AT_ONCE {
            *taken += 1;
            return None;
        }
        let (give, turn) = oneshot::channel();
        waiting.push_back(give);
        Some(turn)
    });
    if let Some(turn) = turn {
        // Whoever goes gives their room to the next one.
        let _ = turn.await;
    }
    Room
}

impl Drop for Room {
    fn drop(&mut self) {
        PARTS.with_borrow_mut(|(taken, waiting)| {
            while let Some(next) = waiting.pop_front() {
                if next.send(()).is_ok() {
                    return;
                }
            }
            *taken -= 1;
        });
    }
}

/// These bytes of a file with their sum, which the browser works out beside the page. Nothing
/// if they can't be read any more, or not all of them.
pub async fn part(whole: &Blob, bytes: &Range<u64>) -> Option<(ArrayBuffer, Vec<u8>)> {
    let part = whole
        .slice_with_f64_and_f64(bytes.start as f64, bytes.end as f64)
        .ok()?;
    let read = read(&part).await?;
    if u64::from(read.byte_length()) != bytes.end - bytes.start {
        return None;
    }
    let subtle = window().crypto().ok()?.subtle();
    let sum = subtle.digest_with_str_and_buffer_source("SHA-256", &read);
    let sum = JsFuture::from(sum.ok()?).await.ok()?;
    Some((read, Uint8Array::new(&sum).to_vec()))
}

/// What was read, for a request. It has nothing to do with the file any more.
pub fn from_memory(bytes: &ArrayBuffer) -> Option<Blob> {
    let all = Array::new();
    all.push(bytes);
    Blob::new_with_buffer_source_sequence(&all).ok()
}

/// The parts that were sent so far, by their bytes.
#[derive(Default)]
pub struct Sums(RefCell<Vec<(Range<u64>, Vec<u8>)>>);

impl Sums {
    /// Before a part is sent, also if it was sent before. False if the file has changed since.
    pub fn note(&self, bytes: &Range<u64>, now: Vec<u8>) -> bool {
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
            let _room = room().await;
            if part(whole, &bytes)
                .await
                .is_none_or(|(_, now)| now != before)
            {
                return false;
            }
        }
        true
    }
}
