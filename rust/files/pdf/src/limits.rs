//! Bounds on one call. None of them relies on a size the file declares.

use crate::Refusal;
use std::cell::Cell;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The file as given.
    pub input: u64,
    /// The bytes inflated from one stream, and from all of them together.
    pub stream: u64,
    pub inflated: u64,
    /// How deeply arrays and dictionaries may nest, and how many values one
    /// object may hold.
    pub depth: usize,
    pub values: usize,
    /// Objects the cross-reference may list.
    pub objects: usize,
    pub pages: usize,
    pub tree_depth: usize,
    /// Cross-reference sections in a `/Prev` chain.
    pub sections: usize,
    /// Highlights in one call, and quadrilaterals in all of them.
    pub highlights: usize,
    pub quads: usize,
    /// What one call may append to the file.
    pub appended: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input: 100 << 20,
            stream: 64 << 20,
            inflated: 256 << 20,
            depth: 100,
            values: 2_000_000,
            objects: 1_000_000,
            pages: 200_000,
            tree_depth: 256,
            sections: 1024,
            highlights: 10_000,
            quads: 100_000,
            appended: 64 << 20,
        }
    }
}

pub(crate) const TOO_MUCH: Refusal = Refusal("the file is too complex to edit");

/// What one call has used. Bytes parsed are counted as well as bytes inflated,
/// so that objects which overlap can't be read over and over.
pub(crate) struct Budget {
    parsed: Cell<u64>,
    inflated: Cell<u64>,
    most_parsed: u64,
}

impl Budget {
    pub(crate) fn new(input: usize, limits: &Limits) -> Self {
        let most_parsed = (input as u64)
            .saturating_add(limits.inflated)
            .saturating_mul(2)
            .saturating_add(16 << 20);
        Self {
            parsed: Cell::new(0),
            inflated: Cell::new(0),
            most_parsed,
        }
    }

    pub(crate) fn reset(&self) {
        self.parsed.set(0);
    }

    pub(crate) fn parse(&self, bytes: usize) -> Result<(), Refusal> {
        let used = self.parsed.get().saturating_add(bytes as u64);
        self.parsed.set(used);
        if used > self.most_parsed {
            return Err(TOO_MUCH);
        }
        Ok(())
    }

    /// The most the next stream may inflate to.
    pub(crate) fn room(&self, limits: &Limits) -> u64 {
        limits.stream.min(limits.inflated - self.inflated.get())
    }

    pub(crate) fn inflate(&self, bytes: usize) {
        self.inflated.set(self.inflated.get() + bytes as u64);
    }
}
