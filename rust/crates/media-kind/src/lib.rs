//! What a player of the system gets to read: which files at all, and copies that are still on their
//! way. The desktop and both phones have the same. It plays nothing, and draws nothing.

mod coming;
mod kind;
mod shelf;

#[cfg(any(test, feature = "fixtures"))]
pub use self::{coming::fixtures::while_it_comes, kind::samples};
pub use self::{
    coming::{Coming, Leash, Reader},
    kind::{Kind, Refused, Turn, look_at},
    shelf::{LocalCopy, clear},
};
