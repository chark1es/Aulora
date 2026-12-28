//! The rules for GitHub, Google Calendar and planned meetings that every client shares. See
//! the README.
//!
//! Nothing here has a network, a store, a view or a clock. Times are Unix milliseconds, and
//! whoever calls says what time it is and how far its clocks are from UTC.

pub mod calendar;
pub mod card;
pub mod connect;
pub mod day;
pub mod event;
pub mod github;
pub mod invite;
pub mod meeting;
pub mod patch;
pub mod words;
