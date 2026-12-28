//! The process as the app holds it: two pipes, and a way to end it from any thread.
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{Running, start};
#[cfg(windows)]
pub(crate) use windows::{Running, start};

use std::io::{PipeReader, PipeWriter};

pub(crate) struct Started {
    pub running: Running,
    pub input: PipeWriter,
    pub output: PipeReader,
}

/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The system ended it for something that it may not do.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Forbidden,
    Other,
}
