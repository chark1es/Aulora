//! Finding cards on every board that someone may see. The server looks, because a device has
//! only the boards that were open on it.

use aulora_api::{
    Failure, Id,
    board::{CardHit, CardPage, SearchCards},
};

/// One search field and what it found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    /// What the hits belong to. Nothing before the first search.
    pub asked: Option<SearchCards>,
    /// Last changed first.
    pub hits: Vec<CardHit>,
    /// An answer is on its way.
    pub is_busy: bool,
    /// Why there is none.
    pub problem: Option<String>,
    /// The question that the next answer belongs to.
    pub(crate) ask: u64,
    pub(crate) next: Option<aulora_api::access::Cursor>,
    /// Boards that went while the answer was on its way. It can still have cards of them.
    gone: Vec<Id>,
}

impl Search {
    /// There are older cards that nobody has looked at. Offer to go on. Also if nothing was
    /// found so far.
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// The next question. The first page of another search, or more of this one.
    pub(crate) fn begin(&mut self, ask: u64, wanted: Option<SearchCards>) -> Option<SearchCards> {
        let question = match wanted {
            Some(wanted) => {
                self.hits.clear();
                self.next = None;
                self.asked = Some(SearchCards {
                    before: None,
                    ..wanted
                });
                self.asked.clone()?
            }
            // A second click asks for the same page.
            None if self.is_busy => return None,
            None => SearchCards {
                before: Some(self.next.clone()?),
                ..self.asked.clone()?
            },
        };
        (self.ask, self.is_busy, self.problem) = (ask, true, None);
        self.gone.clear();
        Some(question)
    }

    pub(crate) fn answered(&mut self, ask: u64, answer: Result<CardPage, Failure>) {
        // Something else was asked since.
        if self.ask != ask {
            return;
        }
        self.is_busy = false;
        match answer {
            Ok(page) => {
                self.next = page.next;
                // A card that changed meanwhile moves up, and can come twice.
                self.hits
                    .retain(|own| page.hits.iter().all(|hit| hit.card.id != own.card.id));
                let hits = page.hits.into_iter();
                self.hits
                    .extend(hits.filter(|hit| !self.gone.contains(&hit.board)));
            }
            Err(failure) => self.problem = Some(failure.message),
        }
    }

    /// Nothing of this board may be shown any more.
    pub(crate) fn forget(&mut self, board: &Id) -> bool {
        if self.is_busy {
            self.gone.push(board.clone());
        }
        let before = self.hits.len();
        self.hits.retain(|hit| hit.board != *board);
        self.hits.len() != before
    }

    /// Nor of any other.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}
