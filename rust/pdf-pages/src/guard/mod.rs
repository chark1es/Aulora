//! What the process gives up after it has loaded PDFium and before it sees a file.
//!
//! Every system has something else for this. [`Setup::examine`](crate::Setup::examine)
//! tries out what holds, and the README says what each system doesn't prevent.
use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

/// What the process has set up for itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guard {
    /// The process can open no file and no connection. False only on a Linux without the seccomp
    /// filter and without all of Landlock: the app must not open a file from a stranger then.
    pub closed: bool,
    /// The system itself limits the memory. Where it doesn't, the app watches it.
    pub memory: bool,
    /// The system ends the process when it tries something that it may not do.
    pub ends: bool,
}

/// Closes this process for good. `memory` is in MiB.
pub(crate) fn close(memory: u64) -> std::io::Result<Guard> {
    system::close(memory)
}

/// How long one file may be worked on in all, in seconds of computing. It matters only if
/// the app crashed while its process was busy: nobody else would end it then.
#[cfg(unix)]
const MOST_SECONDS: u64 = 60 * 60;
