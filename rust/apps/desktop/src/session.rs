//! The end of the app when the system asks for it: Quit in the Dock, logging out
//! or shutting down. GPUI agrees to all of that by itself, so ask first here as
//! well when something would be lost. On Linux the desktop portal asks, where there is
//! one.
use crate::Event;
use async_channel::Sender;
use std::cell::{Cell, RefCell};

#[cfg(target_os = "macos")]
#[path = "session/macos.rs"]
mod system;
#[cfg(target_os = "windows")]
#[path = "session/windows.rs"]
mod system;
#[cfg(target_os = "linux")]
#[path = "session/linux.rs"]
mod system;
#[cfg(target_os = "macos")]
pub use system::install;

#[derive(Default)]
struct Session {
    /// Whether anything would be lost now, and who asks about it.
    watch: RefCell<Option<Watch>>,
    /// The reader has agreed to end the app.
    agreed: Cell<bool>,
    /// The system was told to wait.
    waiting: Cell<bool>,
}

struct Watch {
    loses: Box<dyn Fn() -> bool>,
    events: Sender<Event>,
}

thread_local! {
    // The system asks on the interface's thread.
    static SESSION: Session = Session::default();
}

/// Call once the app can answer. `loses` must work at any time.
pub fn watch(loses: impl Fn() -> bool + 'static, events: Sender<Event>) {
    #[cfg(target_os = "linux")]
    system::install(events.clone());
    SESSION.with(|session| {
        session.watch.replace(Some(Watch {
            loses: Box::new(loses),
            events,
        }))
    });
    #[cfg(target_os = "windows")]
    system::install();
}

/// Answers the desktop portal, which asked from another thread.
#[cfg(target_os = "linux")]
pub fn answer() {
    system::answer(may_end());
}

/// The answer to the system. If it is no, the question is on its way.
pub fn may_end() -> bool {
    SESSION.with(|session| {
        if session.agreed.get() {
            return true;
        }
        let watch = session.watch.borrow();
        let Some(watch) = watch.as_ref().filter(|watch| (watch.loses)()) else {
            return true;
        };
        session.waiting.set(true);
        // Fails only once the app is ending.
        let _ = watch.events.try_send(Event::Quit);
        false
    })
}

/// From here on the app ends without another question.
pub fn agree() {
    SESSION.with(|session| session.agreed.set(true));
}

/// The reader has answered, either way.
pub fn settle() {
    if SESSION.with(|session| session.waiting.replace(false)) {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        system::settle();
    }
}

/// For a new app on this thread.
#[cfg(test)]
pub fn reset() {
    SESSION.with(|session| {
        session.watch.replace(None);
        session.agreed.set(false);
        session.waiting.set(false);
    });
}

/// Whether the app is about to end.
pub fn has_agreed() -> bool {
    SESSION.with(|session| session.agreed.get())
}

#[cfg(test)]
fn is_waiting() -> bool {
    SESSION.with(|session| session.waiting.get())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn the_system_waits_only_for_something_to_lose() {
        reset();
        assert!(may_end(), "nothing is open yet");
        let work = Rc::new(Cell::new(false));
        let (events, received) = async_channel::unbounded();
        let loses = work.clone();
        watch(move || loses.get(), events);
        assert!(may_end() && !is_waiting());
        assert!(received.is_empty());
        work.set(true);
        assert!(!may_end() && is_waiting());
        assert_eq!(received.try_recv(), Ok(Event::Quit));
        settle();
        assert!(!is_waiting() && !may_end());
        agree();
        assert!(may_end());
    }
}
