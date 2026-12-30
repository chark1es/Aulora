//! What every client does with a 2.0 server, on any platform. No network code, no
//! views and no storage: the caller passes in what happened and does what it is told.
//! See the README for a client that drives it.
mod address;
mod again;
mod connection;
mod gate;
mod origin;
mod request;
mod route;
mod secret;
pub mod sign_in;
mod visit;
pub use address::{
    NOT_A_PAGE, is_authenticator, is_link, is_page, is_written_as_page, may_lead, page_of,
};
pub use again::Again;
pub use connection::{
    Connection, Effect, Link, MAX_WAITING, MAX_WAITING_BYTES, News, Reader, WINDOW,
};
pub use gate::{Fetch, Gate, OLD_SERVER, Reply, check, is_newer};
pub use origin::{BadAddress, Origin};
pub use route::{Day, Name, Restore, Route, Section};
pub use secret::Secret;

/// Keeps the example in the README working.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct Readme;
