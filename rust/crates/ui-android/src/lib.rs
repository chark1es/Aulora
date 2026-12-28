//! Builds Android screens from platform views, in Ember Loam's look.
//!
//! An app gives each activity a [`Host`] and shows a [`Screen`] in it. This crate
//! holds what every screen needs: the views and their bindings, a list, text fields,
//! Back, insets, and callbacks that find the right screen or nobody. It knows nothing
//! about any feature. A screen brings its own state.
//!
//! The Java classes that this needs are generated, and an APK has to include them. See
//! `aulora-bridge-generator`.

pub mod android;
mod callbacks;
mod diagnostics;
mod host;
mod insets;
pub mod older;
mod registry;
mod screen;
pub mod widgets;

pub use host::{Host, OVER_BUTTON};
pub use screen::{Base, Goes, Screen};
