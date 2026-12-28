//! What every client decides in the same way about notes, without network,
//! storage, views or a clock. See the README for how it fits together.
pub mod diff;
pub mod edit;
pub mod library;
pub mod marks;
pub mod rights;

pub use diff::{Kind, Line, Part, folded, lines};
pub use edit::{Editing, Next, Text};
pub use library::{Branch, Order, Retag, Shelves, Since, Which};
pub use marks::{Edit, Mark, mark};
pub use rights::{Refusal, Rights};
