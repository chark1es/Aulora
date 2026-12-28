//! Profile, account, workspace settings and administration of the server, for every native
//! app. See the README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Settings`] is told what happened and
//! answers with a [`Step`].

mod acts;
mod asks;
mod form;
mod making;
mod may;
mod page;
mod picture;
mod save;
mod settings;
#[cfg(test)]
mod tests;
pub mod words;

pub use self::{
    acts::{How, Proving},
    asks::{Paged, Seen},
    form::{Field, Grants, Rescued, parse_rights, words_in},
    making::{Enrolling, NewInvite, Reveal, Revealed},
    may::{May, Rights, Why},
    page::{Area, Filter, Page},
    picture::Picture,
    save::{EVERYWHERE, UNCHANGED},
    settings::{Say, Settings, Step, Written},
};
