//! What every client decides in the same way about files, without network, storage, views
//! or a clock. See the README for how the parts fit together.
//!
//! No module uses `session` or `save`, so a client that only reads doesn't carry them.
pub mod conflict;
pub mod history;
pub mod link;
pub mod making;
pub mod pages;
pub mod rights;
pub mod save;
pub mod session;
pub mod sharing;
pub mod shelf;
pub mod steps;
pub mod trouble;
pub mod upload;
pub mod view;
pub mod viewer;
pub mod words;

pub use rights::Refusal;
pub use trouble::Trouble;
