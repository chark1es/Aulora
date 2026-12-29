//! How the desktop app replaces itself with a newer one. It has no views.
//!
//! [`Updates`] decides what happens when. [`Worker`] does it in a thread of its own: it asks
//! the feed, loads a package, checks its signature and puts it in the place of the app.
#![forbid(unsafe_code)]

mod feed;
mod install;
pub mod links;
mod needs;
#[cfg(test)]
mod room;
mod sign;
mod updates;
mod way;
mod web;
mod worker;

pub use feed::{Offer, Package};
pub use install::{Done, exchange_only, install};
pub use semver::Version;
pub use sign::{KEY, check};
pub use updates::{Order, Phase, Updates};
pub use way::{NoWay, Way};
pub use web::Web;
pub use worker::{Event, Setup, Worker};

use std::{fmt, io, path::PathBuf};

/// Where the apps of 2.x are announced. It is built in and never comes from a server.
/// GitHub's "latest" stays with 1.x: see docs/rust-redesign/releasing-2.md.
pub const FEED: &str =
    "https://github.com/chark1es/Aulora/releases/download/apps-stable/latest.json";
/// The page of the same releases, for people who have to install one by hand.
pub const PAGE: &str = "https://github.com/chark1es/Aulora/releases/tag/apps-stable";

/// Why an update didn't happen. The app that is there goes on in every case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Offline,
    /// What came isn't a feed.
    Unreadable,
    /// There is a newer version, and none for this system.
    NoPackage,
    /// There is a newer version, and it needs at least this system.
    TooOld(String),
    /// The package isn't from us, or was changed on its way, or is one of another version or
    /// for another system.
    Forged,
    /// The system asked for a password, and didn't get one.
    Declined,
    /// A file or folder couldn't be written.
    Unwritable(String),
    /// The system lacks packages that the newer version needs. `dpkg` fetches none, and has
    /// changed nothing.
    Lacks {
        packages: Vec<String>,
        /// The update, for a tool that does fetch them. It is there for as long as the app runs.
        file: PathBuf,
    },
    /// The system's own installer said no.
    Failed(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline => f.write_str("Can’t reach the page with the updates."),
            Self::Unreadable => f.write_str("The list of updates can’t be read. Try again later."),
            Self::NoPackage => f.write_str("The newest version isn’t there for this system."),
            Self::TooOld(needs) => write!(
                f,
                "The newest version needs {needs} or newer. This one stays as it is."
            ),
            Self::Forged => f.write_str(
                "The update isn’t signed by Aulora, so it was deleted. Nothing was changed.",
            ),
            Self::Declined => f.write_str("The update needs your permission. Nothing was changed."),
            Self::Unwritable(why) => write!(f, "The update couldn’t be written: {why}"),
            Self::Lacks { packages, file } => write!(
                f,
                "The update needs {} from your system, and nothing was changed. This command in a \
                 terminal installs all of it: sudo apt install '{}'",
                packages.join(", "),
                file.display()
            ),
            Self::Failed(why) => write!(f, "The update couldn’t be installed: {why}"),
        }
    }
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Self {
        Self::Unwritable(error.to_string())
    }
}
