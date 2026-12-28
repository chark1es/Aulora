//! The web client without its views: the page's socket and requests, and where
//! every object is. Nothing here depends on the renderer. Which server can be
//! used and what to say on the socket is the same on every platform, so it comes
//! from `aulora-api-client`.
mod feature;
mod route;
#[cfg(target_family = "wasm")]
mod web;
pub use aulora_api_client::{
    Connection, Effect, Fetch, Gate, Link, News, OLD_SERVER, Reply, check,
};
pub use feature::{Badge, Feature, Owner, mistakes, owner};
pub use route::{Day, Name, Restore, Route, Section};
#[cfg(target_family = "wasm")]
pub use web::{Http, Live, Subscription, Update, new_id};
