//! The web client without its views: which server can be used, what to say on
//! the socket and where every object is. Nothing here depends on the renderer.
mod connection;
mod feature;
mod gate;
mod route;
#[cfg(target_family = "wasm")]
mod web;
pub use connection::{Connection, Effect, Link, News};
pub use feature::{Badge, Feature, Owner, mistakes, owner};
pub use gate::{Fetch, Gate, OLD_SERVER, Reply, check};
pub use route::{Day, Name, Restore, Route, Section};
#[cfg(target_family = "wasm")]
pub use web::{Http, Live, Subscription, Update, new_id};
