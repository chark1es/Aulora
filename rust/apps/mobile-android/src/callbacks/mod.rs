//! What Rust does with each Android callback. The generated bridge calls these,
//! one module for each group of generated classes. They only find out who the
//! callback is for and pass it on.
//!
//! Android calls all of them on its main thread. An error or a panic becomes a
//! Java exception.

pub mod activity;
pub mod back;
pub mod controls;
pub mod list;
pub mod service;
