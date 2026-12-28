//! The pages of a PDF, for a message, a card or a file in Drive. The server draws them, so this
//! computer never opens the file itself. See the README.

mod pages;
mod select;
mod view;

pub use self::{
    pages::{Pages, Sheet, State},
    select::Area,
    view::{Leaf, Part, PdfView, Selected, Selection},
};
