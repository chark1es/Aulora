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
    /// What the system was told if it was told to wait.
    told: Cell<Option<Ends>>,
}

/// What the end of the app has to wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Now,
    /// Nobody has to be asked. The disk may not have everything yet, and the app ends by itself as
    /// soon as it has.
    AfterSaving,
    /// Something would be lost, so somebody has to say yes.
    Asks,
}

struct Watch {
    ends: Box<dyn Fn() -> Ends>,
    events: Sender<Event>,
}

thread_local! {
    // The system asks on the interface's thread.
    static SESSION: Session = Session::default();
}

/// Call once the app can answer. `ends` must work at any time, and may take a moment.
pub fn watch(ends: impl Fn() -> Ends + 'static, events: Sender<Event>) {
    #[cfg(target_os = "linux")]
    system::install(events.clone());
    SESSION.with(|session| {
        session.watch.replace(Some(Watch {
            ends: Box::new(ends),
            events,
        }))
    });
    #[cfg(target_os = "windows")]
    system::install();
}

/// Answers the desktop portal, which asked from another thread.
#[cfg(target_os = "linux")]
pub fn answer() {
    match may_end() {
        Ends::Now => system::answer(true),
        Ends::Asks => system::answer(false),
        // It waits a moment for [`agree`], and holds the logout back after that.
        Ends::AfterSaving => {}
    }
}

/// The answer to the system. If it isn't [`Ends::Now`], the app has just begun to quit in the same
/// way as when somebody chooses that in a menu: with a question if there is one, and after the disk
/// has everything.
pub fn may_end() -> Ends {
    SESSION.with(|session| {
        if session.agreed.get() {
            return Ends::Now;
        }
        let watch = session.watch.borrow();
        let Some(watch) = watch.as_ref() else {
            return Ends::Now;
        };
        let ends = (watch.ends)();
        if ends != Ends::Now {
            session.told.set(Some(ends));
            // Fails only once the app is ending.
            let _ = watch.events.try_send(Event::Quit);
        }
        ends
    })
}

/// From here on the app ends without another question, and a system that waits for it may go on.
pub fn agree() {
    SESSION.with(|session| session.agreed.set(true));
    release(true);
}

/// Something would be lost after all, so somebody has to answer in a window. Call it before that
/// window asks. A system that was told that the app only saves something hears of it: macOS would
/// keep the app in a wait for its answer, where nobody can be sure that a window gets their clicks.
pub fn asks() {
    let only_saves = SESSION.with(|session| {
        let only_saves = session.told.get() == Some(Ends::AfterSaving);
        if only_saves {
            session.told.set(Some(Ends::Asks));
        }
        only_saves
    });
    if only_saves {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        system::asks();
    }
}

/// Saving takes so long that a window offers to end the app without it. The same counts for that.
pub fn takes_long() {
    #[cfg(target_os = "macos")]
    system::asks();
}

/// The reader wants the app to stay.
pub fn stay() {
    release(false);
}

fn release(ends: bool) {
    if SESSION.with(|session| session.told.take()).is_some() {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        system::release(ends);
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = ends;
    }
}

/// For a new app on this thread.
#[cfg(test)]
pub fn reset() {
    SESSION.with(|session| {
        session.watch.replace(None);
        session.agreed.set(false);
        session.told.set(None);
    });
}

/// Whether the app is about to end.
pub fn has_agreed() -> bool {
    SESSION.with(|session| session.agreed.get())
}

/// What the system was told if it waits.
#[cfg(test)]
pub fn told() -> Option<Ends> {
    SESSION.with(|session| session.told.get())
}

#[cfg(test)]
fn is_waiting() -> bool {
    told().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[test]
    fn the_system_waits_only_for_something_to_lose() {
        reset();
        assert_eq!(may_end(), Ends::Now, "nothing is open yet");
        let now = Rc::new(Cell::new(Ends::Now));
        let (events, received) = async_channel::unbounded();
        let ends = now.clone();
        watch(move || ends.get(), events);
        assert!(may_end() == Ends::Now && !is_waiting());
        assert!(received.is_empty());
        // Also if nothing is lost once the disk has it: the app quits by itself then.
        for waits in [Ends::AfterSaving, Ends::Asks] {
            now.set(waits);
            assert!(may_end() == waits && is_waiting());
            assert_eq!(received.try_recv(), Ok(Event::Quit));
            stay();
            assert!(!is_waiting() && may_end() == waits);
            assert_eq!(received.try_recv(), Ok(Event::Quit));
        }
        // While it saves, it turns out that somebody has to be asked.
        now.set(Ends::AfterSaving);
        may_end();
        assert_eq!(told(), Some(Ends::AfterSaving));
        asks();
        assert_eq!(told(), Some(Ends::Asks));
        stay();
        asks();
        assert_eq!(told(), None, "no system waits any more");
        may_end();
        agree();
        assert!(may_end() == Ends::Now && !is_waiting());
    }
}
