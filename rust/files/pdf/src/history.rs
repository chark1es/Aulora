//! What any section of the cross-reference ever said of a number. The newest
//! entry decides here; PDFium also remembers the older ones.

use crate::section::Section;
use crate::xref::Location;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct History {
    /// Numbers some section lists as holding an object.
    used: HashSet<u32>,
    /// The highest generation above nought that some section lists, free
    /// entries included.
    highest: HashMap<u32, u16>,
}

impl History {
    pub(crate) fn note(&mut self, section: &Section) {
        for (&number, &location) in &section.entries {
            match location {
                Location::Free => {}
                Location::At { generation, .. } => {
                    self.used.insert(number);
                    self.raise(number, generation);
                }
                Location::In { .. } => {
                    self.used.insert(number);
                }
            }
        }
        for &(number, generation) in &section.freed {
            self.raise(number, generation);
        }
    }

    fn raise(&mut self, number: u32, generation: u16) {
        if generation > 0 {
            let highest = self.highest.entry(number).or_default();
            *highest = (*highest).max(generation);
        }
    }

    /// Whether a number with nothing at it now once had something, which
    /// PDFium can still show: it ignores a free entry of generation nought.
    pub(crate) fn was_used(&self, number: u32) -> bool {
        self.used.contains(&number)
    }

    /// Whether an older section listed a higher generation than `current`.
    /// PDFium keeps the highest, and so never sees what is at a lower one.
    pub(crate) fn outlives(&self, number: u32, current: u16) -> bool {
        self.highest.get(&number).is_some_and(|&top| top > current)
    }
}
