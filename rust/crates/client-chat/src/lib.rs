//! What every client decides in the same way about messages, without network,
//! storage, views or a clock. See the README for how the parts fit together.
pub mod markup;
pub mod mentions;
pub mod rights;
pub mod text;
pub mod track;
pub mod typing;
pub mod unread;

pub use markup::{Block, Span};
pub use mentions::{Names, Token};
pub use rights::{Refusal, Rights};
pub use track::Track;
pub use typing::{Announcer, Typists};
