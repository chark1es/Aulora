//! The move from 1.x, on exports that this suite builds itself.
#[path = "../bucket/mod.rs"]
mod bucket;
#[path = "../support/mod.rs"]
mod support;

mod content;
mod damage;
mod decisions;
mod export;
mod files;
// Memory is measured as Linux counts it.
#[cfg(target_os = "linux")]
mod large;
mod resume;
mod rows;
mod sign_in;
mod world;
