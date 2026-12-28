//! What every client decides in the same way about settings, rights and administration, without
//! network, storage, views or a clock. See the README.

pub mod amount;
pub mod audit;
pub mod bot;
pub mod features;
mod grants;
mod may;
pub mod secret;
pub mod terms;
pub mod variables;
pub mod words;

pub use self::{
    grants::{Grants, kept_out, parse_rights},
    may::{May, Rights, Why},
};
