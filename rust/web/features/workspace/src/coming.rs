//! A list that comes in pages, and what is heard of its entries meanwhile.
use aulora_api::Id;
use std::collections::BTreeSet;

/// An entry that is heard of while the pages are asked for can be missing in them, or be
/// older there.
#[derive(Default)]
pub(crate) struct Coming {
    turn: u32,
    is_on: bool,
    heard: BTreeSet<Id>,
}

impl Coming {
    /// Whatever was still on its way counts no more.
    pub fn begin(&mut self) -> u32 {
        self.turn += 1;
        self.is_on = true;
        self.heard.clear();
        self.turn
    }

    /// Nobody waits for it any more.
    pub fn stop(&mut self) {
        self.begin();
        self.is_on = false;
    }

    pub fn hear(&mut self, id: &Id) {
        if self.is_on {
            self.heard.insert(id.clone());
        }
    }

    /// What was heard of since it began. `None` if another one has begun since.
    pub fn end(&mut self, turn: u32) -> Option<BTreeSet<Id>> {
        (self.is_on && self.turn == turn).then(|| {
            self.is_on = false;
            std::mem::take(&mut self.heard)
        })
    }
}
