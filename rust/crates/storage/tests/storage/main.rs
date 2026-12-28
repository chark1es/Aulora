//! Tests through the public API, on real SQLite files.
#![cfg(not(target_family = "wasm"))]
mod common;
mod crash;
mod deferred;
mod drafts;
mod outbox;
mod platform;
mod projection;
mod search;
mod settings;
mod sign_out;
mod tamper;
