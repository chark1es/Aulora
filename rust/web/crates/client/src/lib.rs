//! The parts of the web client that decide something, without a browser in
//! them: whether this server can be used, and what to say on the socket.
mod connection;
mod gate;
pub use connection::{Connection, Effect, Link, News};
pub use gate::{Fetch, Gate, OLD_SERVER, Reply, check};
