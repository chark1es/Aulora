//! What Rust does with each callback from a view. The generated bridge calls these,
//! one module for each group of generated classes. They only find out which screen the
//! callback is for and pass it on.
//!
//! Android calls all of them on its main thread. An error or a panic becomes a Java
//! exception.

pub mod back;
pub mod controls;
pub mod list;
