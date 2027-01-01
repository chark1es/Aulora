//! Saves of one form, one after the other.
use leptos::{prelude::*, task::spawn_local};

/// For a form that asks the server something before it saves, or doesn't save with a command. The
/// one before could take longer, and then an older text would replace the newer one. While one is
/// on its way, only the last of the others waits.
///
/// What waits is only here. So call `Shell::protect` with [`Saves::is_busy`], or the view can
/// be dropped before that has left.
pub struct Saves<T: 'static> {
    lines: StoredValue<Lines<T>>,
    busy: RwSignal<bool>,
}

impl<T> Clone for Saves<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Saves<T> {}

impl<T: Send + Sync + 'static> Default for Saves<T> {
    fn default() -> Self {
        Self {
            lines: StoredValue::new(Lines(vec![])),
            busy: RwSignal::new(false),
        }
    }
}

impl<T: Send + Sync + 'static> Saves<T> {
    /// Call it with the click and with what is there then. `save` returns whether one that waits
    /// may still go.
    pub fn run<F>(self, wanted: T, save: impl Fn(T) -> F + 'static)
    where
        F: Future<Output = bool> + 'static,
    {
        self.run_for("", wanted, save);
    }

    /// The same for a page that saves several things by themselves. Those about the same thing go
    /// one after the other, and nothing else waits for them.
    pub fn run_for<F>(self, what: &str, wanted: T, save: impl Fn(T) -> F + 'static)
    where
        F: Future<Output = bool> + 'static,
    {
        let what = what.to_owned();
        let first = self
            .lines
            .try_update_value(|lines| lines.of(&what).begin(wanted));
        let Some(first) = first.flatten() else { return };
        self.busy.try_set(true);
        spawn_local(async move {
            let mut wanted = Some(first);
            while let Some(now) = wanted {
                let goes_on = save(now).await;
                // Nothing if the page is gone.
                wanted = self
                    .lines
                    .try_update_value(|lines| lines.of(&what).next(goes_on))
                    .flatten();
            }
            if self.lines.try_with_value(Lines::is_idle) == Some(true) {
                self.busy.try_set(false);
            }
        });
    }

    /// Whether something is on its way or waits for that. Tracks it.
    pub fn is_busy(self) -> bool {
        self.busy.try_get() == Some(true)
    }
}

/// One for each thing that was saved.
struct Lines<T>(Vec<(String, Line<T>)>);

impl<T> Lines<T> {
    fn of(&mut self, what: &str) -> &mut Line<T> {
        let known = self.0.iter().position(|(own, _)| own == what);
        let at = known.unwrap_or_else(|| {
            let line = Line {
                is_busy: false,
                waits: None,
            };
            self.0.push((what.to_owned(), line));
            self.0.len() - 1
        });
        &mut self.0[at].1
    }

    fn is_idle(&self) -> bool {
        self.0.iter().all(|(_, line)| !line.is_busy)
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
    /// A view whose fields look as if nothing had changed goes as soon as this is idle.
    #[test]
    fn it_is_busy_until_the_last_one_that_waits_is_over() {
        let mut lines = Lines(vec![]);
        assert!(lines.is_idle());
        assert_eq!(lines.of("").begin("new"), Some("new"));
        assert_eq!(lines.of("").begin("old"), None);
        assert!(!lines.is_idle());
        // The first is saved, and the field has the same text again as before it.
        assert_eq!(lines.of("").next(true), Some("old"));
        assert!(!lines.is_idle());
        assert_eq!(lines.of("").next(true), None);
        assert!(lines.is_idle());
    }

    #[test]
    fn only_saves_of_the_same_thing_wait_for_each_other() {
        let mut lines = Lines(vec![]);
        assert_eq!(lines.of("id").begin("one"), Some("one"));
        assert_eq!(lines.of("secret").begin("other"), Some("other"));
        assert_eq!(lines.of("id").begin("two"), None);
        // Going back to the value from before waits, too, and takes the place of the correction.
        assert_eq!(lines.of("id").begin("none"), None);
        assert_eq!(lines.of("secret").next(true), None);
        assert!(!lines.is_idle());
        assert_eq!(lines.of("id").next(true), Some("none"));
        assert_eq!(lines.of("id").next(true), None);
        assert!(lines.is_idle());
    }
}
