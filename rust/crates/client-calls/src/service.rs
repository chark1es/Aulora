//! Whether there can be calls at all, and what to say if not. Every client says it
//! in the same words, because people compare them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    /// The server hasn't said it yet. Show nothing: not a button that may not
    /// work, and not that there are no calls.
    Unknown,
    On,
    /// Keep the button, but quiet: it looks as if it can't be used, still takes the
    /// focus, and says [`Off::sentence`] once somebody presses it, and at once to
    /// whoever hears the page. Many servers have no calls on purpose, so a sentence
    /// that always stands there would be in the way.
    Off(Off),
}

impl Service {
    /// `available` is what the calls of the server say, and `switched_on` is
    /// `voice_enabled` of the workspace. Both are `None` until they are known.
    #[must_use]
    pub fn of(available: Option<bool>, switched_on: Option<bool>) -> Self {
        match (available, switched_on) {
            (Some(true), _) => Self::On,
            (Some(false), Some(true)) => Self::Off(Off::NotSetUp),
            (Some(false), Some(false)) => Self::Off(Off::SwitchedOff),
            _ => Self::Unknown,
        }
    }

    #[must_use]
    pub fn off(self) -> Option<Off> {
        match self {
            Self::Off(off) => Some(off),
            Self::Unknown | Self::On => None,
        }
    }
}

/// Why there are no calls. Say it without being asked only where somebody followed a
/// link to a call, or where the server has stopped one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    /// The server has no LiveKit that apps can reach.
    NotSetUp,
    /// Somebody who may has switched them off for the workspace.
    SwitchedOff,
}

impl Off {
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Self::NotSetUp => "Calls aren't set up on this server.",
            Self::SwitchedOff => "Calls are switched off in this workspace.",
        }
    }

    /// Whether the overview of the administration says more. Only owners see it, so
    /// show only them the way there.
    #[must_use]
    pub fn is_explained_to_owners(self) -> bool {
        self == Self::NotSetUp
    }
}

/// What to say about a call that the server stopped, with the reason there is now.
/// Calls can be back by the time that somebody reads it.
#[must_use]
pub fn stopped(off: Option<Off>) -> &'static str {
    match off {
        Some(Off::NotSetUp) => {
            "The call was stopped, because calls don't work on this server any more."
        }
        Some(Off::SwitchedOff) => {
            "The call was stopped, because calls were switched off in this workspace."
        }
        None => "The server stopped the call.",
    }
}
