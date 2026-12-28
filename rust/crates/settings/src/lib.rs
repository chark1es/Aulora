//! Profile, account, workspace settings and administration of the server, for every native
//! app. See the README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Settings`] is told what happened and
//! answers with a [`Step`].

mod acts;
mod asks;
mod careful;
mod form;
mod making;
mod page;
mod picture;
mod save;
mod settings;
#[cfg(test)]
mod tests;
pub mod words;

pub use aulora_client_settings::{
    Grants, May, Rights, Why, bot, features, features::UNCHANGED, kept_out, parse_rights, secret,
    terms, variables,
};

pub use self::{
    acts::{How, Proving},
    asks::{Paged, Seen},
    form::{Field, Rescued, words_in},
    making::{Enrolling, NewBot, NewInvite, Reveal, Revealed},
    page::{Area, Filter, Page},
    picture::Picture,
    save::EVERYWHERE,
    settings::{Comparison, Say, Settings, Step, Written},
};
