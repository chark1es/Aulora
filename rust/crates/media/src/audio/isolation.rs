//! Voice isolation (V12), which stays off.
//!
//! 1.x runs the downloaded Hush model. That needs an inference runtime, and the
//! owner hasn't approved one (decision D5, question Q8). The setting is still
//! read, so a profile keeps the choice, and the engine reports that it runs the
//! enhanced level instead.

use super::suppress::Suppressor;

/// Where an approved model would plug in.
pub trait IsolationProvider: Send + Sync {
    /// `None` while the model isn't ready.
    fn open(&self) -> Option<Box<dyn Suppressor>>;
}

/// The only provider there is.
pub struct Disabled;

impl IsolationProvider for Disabled {
    fn open(&self) -> Option<Box<dyn Suppressor>> {
        None
    }
}
