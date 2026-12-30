//! Saves of one form, one after the other.
use leptos::{prelude::*, task::spawn_local};

/// For a form that asks the server something before it saves, or doesn't save with a command. The
/// one before could take longer, and then an older text would replace the newer one. While one is
/// on its way, only the last of the others waits.
pub struct Saves<T: 'static>(StoredValue<Line<T>>);

impl<T> Clone for Saves<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Saves<T> {}

impl<T: Send + Sync + 'static> Default for Saves<T> {
    fn default() -> Self {
        Self(StoredValue::new(Line {
            is_busy: false,
            waits: None,
        }))
    }
}

impl<T: Send + Sync + 'static> Saves<T> {
    /// Call it with the click and with what is there then. `save` returns whether one that waits
    /// may still go.
    pub fn run<F>(self, wanted: T, save: impl Fn(T) -> F + 'static)
    where
        F: Future<Output = bool> + 'static,
    {
        let first = self.0.try_update_value(|line| line.begin(wanted));
        let Some(first) = first.flatten() else { return };
        spawn_local(async move {
            let mut wanted = Some(first);
            while let Some(now) = wanted {
                let goes_on = save(now).await;
                // Nothing if the page is gone.
                wanted = self.0.try_update_value(|line| line.next(goes_on)).flatten();
            }
        });
    }
}

struct Line<T> {
    is_busy: bool,
    waits: Option<T>,
}

impl<T> Line<T> {
    /// Returns what to save now.
    fn begin(&mut self, wanted: T) -> Option<T> {
        if self.is_busy {
            self.waits = Some(wanted);
            return None;
        }
        self.is_busy = true;
        Some(wanted)
    }

    fn next(&mut self, goes_on: bool) -> Option<T> {
        let next = self.waits.take().filter(|_| goes_on);
        self.is_busy = next.is_some();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_save_never_comes_after_a_newer_one() {
        let mut line = Line {
            is_busy: false,
            waits: None,
        };
        assert_eq!(line.begin("one"), Some("one"));
        assert_eq!(line.begin("two"), None);
        assert_eq!(line.begin("three"), None);
        assert_eq!(line.next(true), Some("three"));
        assert_eq!(line.next(true), None);
        // The next one goes at once.
        assert_eq!(line.begin("four"), Some("four"));
        assert_eq!(line.begin("five"), None);
        // It would replace something that nobody has read.
        assert_eq!(line.next(false), None);
        assert_eq!(line.begin("six"), Some("six"));
    }
}
