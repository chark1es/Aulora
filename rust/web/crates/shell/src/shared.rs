//! State that lives as long as the page.
use leptos::prelude::*;
use std::ops::Deref;

/// A value that its owner changes, and one signal for everyone else.
///
/// Leptos can make such a signal from the value at any time, but it then
/// belongs to whatever runs at that moment. An effect that runs again drops it,
/// and code that is still waiting for an answer would read something that is
/// gone, which ends the whole client. So make this once, before anything is
/// drawn.
pub struct Shared<T: Send + Sync + 'static> {
    own: RwSignal<T>,
    signal: Signal<T>,
}

impl<T: Send + Sync + 'static> Clone for Shared<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for Shared<T> {}

impl<T: Send + Sync + 'static> Deref for Shared<T> {
    type Target = RwSignal<T>;
    fn deref(&self) -> &RwSignal<T> {
        &self.own
    }
}

impl<T: Send + Sync + 'static> Shared<T> {
    pub fn new(value: T) -> Self {
        let own = RwSignal::new(value);
        Self {
            own,
            signal: own.into(),
        }
    }

    pub fn signal(&self) -> Signal<T> {
        self.signal
    }
}
