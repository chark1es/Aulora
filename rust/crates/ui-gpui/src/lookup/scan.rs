//! Looks through long conversations off the main thread, so that typing in
//! Find or in the search field never waits for them.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Up to this many messages are searched at once, within the frame.
pub(super) const SHORT: usize = 2_000;
/// How many messages are searched before looking whether anyone still waits.
const STEP: usize = 1_000;

/// What the search needs of a message.
pub(super) struct Hay {
    pub author: &'static str,
    pub body: SharedString,
    pub file: Option<&'static str>,
}

/// One conversation as it was when a search needed it. A field that is typed in
/// searches it with every key, so all of these share the copy until a message
/// changes.
pub(super) struct Snapshot {
    /// What it was made from. See [`Shell::hays`].
    pub stamp: (usize, Option<usize>, u64),
    pub hays: Arc<Vec<Hay>>,
}

/// The rows that match, for each conversation that was searched.
pub(super) type Hits = Vec<(Tab, Vec<usize>)>;

/// A search that is going on. Dropping it stops it.
pub(super) struct Scan {
    stop: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Scan {
    pub(super) fn start(
        conversations: Vec<(Tab, Arc<Vec<Hay>>)>,
        query: String,
        w: &Window,
        cx: &mut Context<Shell>,
        done: impl FnOnce(&mut Shell, Hits, &mut Window, &mut Context<Shell>) + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let search = cx.background_executor().spawn(async move {
            let mut hits = Hits::new();
            for (route, messages) in conversations {
                hits.push((route, matching(&messages, &query, &stopped)?));
            }
            Some(hits)
        });
        let task = cx.spawn_in(w, async move |shell, cx| {
            if let Some(hits) = search.await {
                let _ = shell.update_in(cx, |shell, w, cx| {
                    done(shell, hits, w, cx);
                    cx.notify();
                });
            }
        });
        Self { stop, _task: task }
    }
}

/// `None` once nobody waits any more.
fn matching(messages: &[Hay], query: &str, stopped: &AtomicBool) -> Option<Vec<usize>> {
    let mut rows = Vec::new();
    for (step, part) in messages.chunks(STEP).enumerate() {
        if stopped.load(Ordering::Relaxed) {
            return None;
        }
        let found = part.iter().enumerate().filter(|(_, hay)| {
            let (author, body, file) = (hay.author, &*hay.body, hay.file);
            Message { author, body, file }.matches(query)
        });
        rows.extend(found.map(|(i, _)| step * STEP + i));
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn rows_keep_their_places_and_a_stopped_search_ends() {
        let messages: Vec<_> = (0..3 * STEP + 5)
            .map(|i| Hay {
                author: "Theo Park",
                body: format!("Lap {}", i % 1003).into(),
                file: (i == 2).then_some("Map.pdf"),
            })
            .collect();
        let find = |query: &str| matching(&messages, query, &AtomicBool::new(false)).unwrap();
        assert_eq!(find("lap 1002"), [1002, 2005]);
        assert_eq!(find("map"), [2]);
        assert_eq!(find("theo").len(), messages.len());
        assert_eq!(matching(&messages, "lap", &AtomicBool::new(true)), None);
    }
}
