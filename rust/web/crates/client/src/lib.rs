//! The web client without its views: the page's socket and requests, and what a
//! feature is. Nothing here depends on the renderer. Which server can be used,
//! what to say on the socket and where every object is are the same on every
//! platform, so they come from `aulora-api-client`.
#[cfg(target_family = "wasm")]
mod crash;
mod feature;
#[cfg(any(target_family = "wasm", test))]
pub mod log;
#[cfg(target_family = "wasm")]
mod web;
pub use aulora_api::decode;
pub use aulora_api_client::{
    Connection, Day, Effect, Fetch, Gate, Link, NOT_A_PAGE, Name, News, OLD_SERVER, Origin, Reply,
    Restore, Route, Section, check, may_lead, sign_in,
};
#[cfg(target_family = "wasm")]
pub use crash::notice_crashes;
pub use feature::{Badge, Feature, Owner, mistakes, owner};
#[cfg(target_family = "wasm")]
pub use web::{Http, Live, Order, StreamUpdate, Subscription, new_id, page_of};
