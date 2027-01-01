//! The people of a workspace, private notes about them, and conversations with them, for every
//! native app. See the README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`People`] is told what happened and answers
//! with a [`Step`].

mod choosing;
pub mod colors;
mod known;
mod list;
mod notes;
mod people;
mod places;
#[cfg(test)]
mod tests;
pub mod words;

pub use self::{
    choosing::Choosing,
    known::{Picture, name, picture},
    list::{Group, Listed, Of},
    notes::{Noted, keeps_note},
    people::{People, Say, Step},
    places::{Offer, Question, blocked, offers},
};
