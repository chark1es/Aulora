//! What the reader has and hasn't seen of one conversation.
use super::*;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    rc::Rc,
};

#[derive(Default)]
pub(in crate::chat) struct Reading {
    pub(in crate::chat) first: Option<usize>,
    pub(super) unread: BTreeMap<i64, usize>,
    pub(super) showing: bool,
    // Automatic following is a scroll request, not evidence of presentation.
    pub(super) following: BTreeMap<i64, usize>,
    pub(super) needs_paint: HashSet<i64>,
    pub(super) painted: Rc<RefCell<HashSet<i64>>>,
    pub(super) rendered: bool,
    /// Read through this sequence by the signed-in author posting: the head
    /// at a local save, or a post from another device. Arrivals at or below
    /// it are never unread.
    pub(super) through: i64,
    /// The first arrival followed while the window was unfocused. Following
    /// stops before it would scroll above the viewport, so the reader lands
    /// on it when focus returns.
    pub(super) hold: Option<i64>,
    /// Following has not applied the hold yet. The row it holds was just
    /// inserted, so it cannot be one the reader scrolled past.
    pub(super) hold_new: bool,
    /// A manual mark. While set, painting reads nothing here, so rows that
    /// are still on screen stay unread until the reader leaves and returns,
    /// presses Esc or posts.
    pub(super) marked: Option<Mark>,
}

#[derive(Clone, Copy)]
pub(super) struct Mark {
    /// The head when the reader marked.
    head: i64,
    /// The chosen message's sequence, where the run starts.
    from: i64,
    /// A send was submitted after the mark, so its save ends it.
    sending: bool,
}

impl Reading {
    pub(super) fn watch(&self, seq: i64) -> Option<Rc<RefCell<HashSet<i64>>>> {
        self.needs_paint
            .contains(&seq)
            .then(|| self.painted.clone())
    }

    /// Only a painted message body is evidence that a message was seen, so
    /// every arrival from others is watched until enough of it paints.
    pub(super) fn arrive(&mut self, seq: i64, id: usize, following: bool, active: bool) {
        if seq <= self.through {
            return;
        }
        self.needs_paint.insert(seq);
        if following {
            // Wait one frame before showing a count. Most followed arrivals
            // paint immediately, but a burst can push them above the mask.
            self.following.insert(seq, id);
            self.rendered = false;
            if !active && self.hold.is_none() {
                self.hold = Some(seq);
                self.hold_new = true;
            }
        } else {
            self.unseen(seq, id);
        }
    }

    pub(super) fn unseen(&mut self, seq: i64, id: usize) {
        let new_run = self.unread.is_empty();
        self.unread.insert(seq, id);
        if new_run || self.first.is_none() {
            self.first = self.unread.values().next().copied();
        }
    }

    /// Replaces the unread run with `run`, the rows from others at and after
    /// the chosen one, oldest first. Rows at or below `through` count too.
    pub(super) fn mark_unread(&mut self, run: BTreeMap<i64, usize>, head: i64) {
        let from = run.keys().next().copied().unwrap_or_default();
        self.first = run.values().next().copied();
        self.needs_paint = run.keys().copied().collect();
        self.unread = run;
        self.following.clear();
        self.painted.borrow_mut().clear();
        self.hold = None;
        self.marked = Some(Mark {
            head,
            from,
            sending: false,
        });
    }

    /// Whether a manual mark holds.
    pub(super) fn holding(&self) -> bool {
        self.marked.is_some()
    }

    /// A row a snapshot brought back inside a marked run rejoins it.
    pub(super) fn rejoin(&mut self, seq: i64, id: usize) {
        if self.marked.is_none_or(|mark| seq < mark.from) {
            return;
        }
        self.unread.insert(seq, id);
        self.needs_paint.insert(seq);
        self.first = self.unread.values().next().copied();
    }

    /// Reading requires window focus. While the window is inactive, paint
    /// evidence is discarded and followed arrivals become unread. They keep
    /// their paint watch, so the first focused paint reads the visible ones.
    /// Scrolling, End and the jump control never read rows by themselves.
    pub(super) fn consume(&mut self, active: bool) -> bool {
        let before = (self.unread.len(), self.first);
        let painted = std::mem::take(&mut *self.painted.borrow_mut());
        if active && self.marked.is_none() {
            for seq in painted {
                self.needs_paint.remove(&seq);
                self.following.remove(&seq);
                self.unread.remove(&seq);
            }
        }
        if self.rendered || !self.showing || !active {
            for (seq, id) in std::mem::take(&mut self.following) {
                self.unseen(seq, id);
            }
        }
        if self.hold.is_some_and(|seq| {
            !self.unread.contains_key(&seq) && !self.following.contains_key(&seq)
        }) {
            self.hold = None;
        }
        before != (self.unread.len(), self.first)
    }

    /// A post from another device at `seq`. Posting implies the reader has
    /// caught up on everything before it, including events that arrive late.
    /// One that predates a manual mark, as a reconnect replays it, does not
    /// undo the mark.
    pub(super) fn caught_up(&mut self, seq: i64) {
        if seq <= self.through || self.marked.is_some_and(|mark| seq <= mark.head) {
            return;
        }
        self.read_through(seq);
    }

    /// A send or retry is being saved.
    pub(super) fn submitted(&mut self) {
        if let Some(mark) = &mut self.marked {
            mark.sending = true;
        }
    }

    /// The save of a send from this device, with the head it had. It ends a
    /// mark that existed when the send was submitted, even if an earlier send
    /// already read this far. A newer mark stands and only the watermark
    /// moves.
    pub(super) fn sent(&mut self, head: i64) {
        match self.marked {
            Some(mark) if !mark.sending => self.through = self.through.max(head),
            Some(_) => self.read_through(head.max(self.through)),
            None if head > self.through => self.read_through(head),
            None => {}
        }
    }

    pub(super) fn read_through(&mut self, seq: i64) {
        self.marked = None;
        self.through = seq;
        self.unread.retain(|&s, _| s > seq);
        self.following.retain(|&s, _| s > seq);
        self.needs_paint.retain(|&s| s > seq);
        self.hold = self.hold.filter(|&s| s > seq);
        self.first = self.unread.values().next().copied();
    }

    pub(super) fn has_unread_state(&self) -> bool {
        !self.unread.is_empty() || !self.following.is_empty() || self.first.is_some()
    }

    /// Esc: the reader declares the conversation read. Watched arrivals stop
    /// waiting for paint and the New line goes until the next run.
    pub(super) fn mark_read(&mut self) {
        self.unread.clear();
        self.following.clear();
        self.needs_paint.clear();
        self.hold = None;
        self.first = None;
        self.marked = None;
    }

    pub(super) fn retain(&mut self, keep: &HashSet<i64>, messages: &[Message]) {
        self.unread.retain(|seq, _| keep.contains(seq));
        self.needs_paint.retain(|seq| keep.contains(seq));
        self.following.retain(|seq, _| keep.contains(seq));
        // With the whole marked run gone, nothing shows why painted rows
        // would stay unread, so the mark ends.
        if self.unread.is_empty() && self.following.is_empty() {
            self.marked = None;
        }
        self.hold = self.hold.filter(|seq| keep.contains(seq));
        if self
            .first
            .is_some_and(|id| !messages.iter().any(|m| m.id == id))
        {
            self.first = self.unread.values().next().copied();
        }
    }
}
