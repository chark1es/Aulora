//! What every client does with a 2.0 server, on any platform. No network code, no
//! views and no storage: the caller passes in what happened and does what it is told.
//! See the README for a client that drives it.
mod connection;
mod gate;
pub use connection::{Connection, Effect, Link, News, Reader};
pub use gate::{Fetch, Gate, OLD_SERVER, Reply, check};

/// Keeps the example in the README working.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct Readme;
