//! What every client of the 2.0 server has to get right, without doing any I/O.
//!
//! [`Origin`] reads the address that someone types. [`SignIn`] walks through signing
//! in: it says which request to send or which page to open, and takes the answers. The
//! app sends requests, opens the browser, draws the [`Step`] and keeps the [`Session`]
//! in the platform's secure storage.
//!
//! Nothing here prints a password, code or token, not even with `Debug`.

mod origin;
mod request;
mod secret;
mod sign_in;
mod visit;

pub use origin::{BadAddress, Origin};
pub use request::{Method, Reply, Request};
pub use secret::Secret;
pub use sign_in::{Effect, Session, SignIn, Step, Ticket};
pub use visit::PendingVisit;
