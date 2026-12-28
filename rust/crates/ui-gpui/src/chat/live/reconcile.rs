//! Committed rows form a sequence-ordered prefix. Only subscription
//! events and snapshots advance head. An Ack can race ahead of either.
use super::*;
use aulora_sync::Row;
use std::collections::HashSet;

pub(super) struct Entry {
    pub(super) id: String,
    pub(super) author: String,
    pub(super) seq: i64,
    pub(super) state: Option<State>,
}

impl Connection {
    pub(super) fn waiting(&self) -> impl Iterator<Item = (usize, State)> {
        self.entries
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, e)| e.seq == 0)
            .filter_map(|(i, e)| Some((i, e.state?)))
    }

    pub(super) fn draft(&self, id: &str) -> Option<(usize, State)> {
        self.waiting().find(|&(i, _)| self.entries[i].id == id)
    }

    fn position(&self, seq: i64) -> usize {
        if seq == 0 {
            self.entries.len()
        } else {
            self.entries.partition_point(|e| e.seq != 0 && e.seq < seq)
        }
    }

    /// The row holding a committed sequence, if it is present.
    pub(super) fn index_of(&self, seq: i64) -> Option<usize> {
        let index = self.position(seq);
        (seq != 0 && self.entries.get(index)?.seq == seq).then_some(index)
    }
}

impl Shell {
    pub(super) fn reset_live(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        let initial = self.live.as_ref().unwrap().head.is_none();
        let pinned = self.pinned_tabs();
        let keep: HashSet<_> = rows.iter().map(|row| row.seq).collect();
        // A splice preserves surviving anchors. If the server has dropped
        // the anchor itself, resume at the first available message.
        let lost: Vec<_> = self
            .views
            .timelines
            .iter()
            .filter_map(|(&tab, view)| {
                let index = view.list.logical_scroll_top().item_ix;
                let seq = self.live.as_ref()?.entries.get(index)?.seq;
                (seq > 0 && !keep.contains(&seq)).then_some(tab)
            })
            .collect();
        self.trim_history(&keep);
        let live = self.live.as_mut().unwrap();
        live.arrivals.retain(&keep);
        for read in live.reads.values_mut() {
            read.retain(&keep, &self.messages);
        }
        if initial {
            // The first subscription establishes the history baseline.
            live.head = Some(keep.iter().copied().max().unwrap_or(0));
        }
        for row in rows {
            self.apply_row(row, &pinned, cx);
        }
        for tab in lost {
            self.views.timelines[&tab]
                .list
                .scroll_to(ListOffset::default());
        }
        self.follow(&pinned);
        cx.notify();
    }

    fn trim_history(&mut self, keep: &HashSet<i64>) {
        let entries = &mut self.live.as_mut().unwrap().entries;
        let mut end = entries.partition_point(|e| e.seq != 0);
        while end > 0 {
            let mut start = end;
            while start > 0 && !keep.contains(&entries[start - 1].seq) {
                start -= 1;
            }
            if start < end {
                entries.drain(start..end);
                self.messages.drain(start..end);
                for view in self.views.timelines.values_mut() {
                    let removed = view.rows.drain(start..end).map(|row| row.focus);
                    view.retired.extend(removed);
                    view.list.splice(start..end, 0);
                }
            }
            end = start.saturating_sub(1);
        }
    }

    pub(super) fn acknowledge(&mut self, id: &str, seq: i64, cx: &mut Context<Self>) {
        // The local save already read what this device had. Events from
        // others committed before `seq`, such as those sent while a queued
        // message waited offline, stay unread until they paint.
        let live = self.live.as_ref().unwrap();
        let Some((old, _)) = live.draft(id) else {
            return; // The echo already placed it.
        };
        let index = live.position(seq);
        let pinned = self.pinned_tabs();
        self.confirm_live(old, index, seq);
        self.relabel(index);
        self.follow(&pinned);
        cx.notify();
    }

    fn confirm_live(&mut self, old: usize, index: usize, seq: i64) {
        let entry = &mut self.live.as_mut().unwrap().entries[old];
        entry.seq = seq;
        entry.state = None;
        self.move_live(old, index);
    }

    pub(super) fn arrival(&mut self, row: Row, cx: &mut Context<Self>) {
        let pinned = self.pinned_tabs();
        self.apply_row(row, &pinned, cx);
        self.follow(&pinned);
    }

    fn apply_row(&mut self, row: Row, pinned: &[Tab], cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let seq = row.seq;
        let fresh = seq > live.head.unwrap_or_default();
        // The signed-in author's rows are never unread. A post from another
        // device, as an event or a snapshot row, reads everything before it.
        // This device's drafts and retries read only what the device had
        // when the draft was saved locally, which `saved` already applied.
        let own = row.author == live.client.author;
        if own && seq == 0 {
            // Only this device holds uncommitted rows.
            live.ours_from_this_device.insert(row.id.clone());
        }
        let ours_from_this_device = own && live.ours_from_this_device.contains(&row.id);
        if fresh {
            live.head = Some(seq);
        }
        if own && !ours_from_this_device && seq > 0 {
            self.caught_up(seq, cx);
        }
        let live = self.live.as_mut().unwrap();
        let index = live.position(seq);
        if row.seq > 0 && live.entries.get(index).is_some_and(|e| e.seq == row.seq) {
            return;
        }
        // A conflict may reuse an operation ID with a different body.
        let existing = if live.known.contains(&row.id) {
            live.entries.iter().zip(&self.messages).rposition(|(e, m)| {
                e.author == row.author && e.id == row.id && m.body.as_ref() == row.body
            })
        } else {
            None
        };
        if let Some(old) = existing {
            if seq == 0 || live.entries[old].seq != 0 {
                return;
            }
            self.confirm_live(old, index, seq);
        } else {
            self.insert_live(row, index, cx);
            if !own && seq > 0 {
                self.others_row(seq, index, fresh, pinned, cx);
            }
        }
        self.relabel(index);
        cx.notify();
    }

    /// A committed row from someone else: a new arrival, or one a snapshot
    /// brought back.
    fn others_row(
        &mut self,
        seq: i64,
        index: usize,
        fresh: bool,
        pinned: &[Tab],
        cx: &mut Context<Self>,
    ) {
        let id = self.messages[index].id;
        if fresh {
            return self.incoming_row(seq, id, pinned, cx);
        }
        for read in self.live.as_mut().unwrap().reads.values_mut() {
            read.rejoin(seq, id);
        }
    }

    fn insert_live(&mut self, row: Row, index: usize, cx: &App) {
        let live = self.live.as_mut().unwrap();
        if live.client.measure {
            eprintln!("insert,{},{index},{}", row.id, row.seq)
        }
        let message = Message {
            id: live.next_id,
            author: usize::from(row.author == "theo"),
            time: "".into(),
            body: row.body.into(),
            attachment: false,
            reactions: false,
        };
        live.next_id += 1;
        live.known.insert(row.id.clone());
        live.entries.insert(
            index,
            Entry {
                state: (row.seq == 0).then_some(State::Queued),
                seq: row.seq,
                author: row.author,
                id: row.id,
            },
        );
        for (&tab, view) in &mut self.views.timelines {
            view.insert(tab, index, &message, cx);
        }
        self.messages.insert(index, message);
    }

    pub(super) fn move_live(&mut self, old: usize, new: usize) {
        if old == new {
            return;
        }
        let entries = &mut self.live.as_mut().unwrap().entries;
        let entry = entries.remove(old);
        entries.insert(new, entry);
        let message = self.messages.remove(old);
        let key = message.key();
        self.messages.insert(new, message);
        for view in self.views.timelines.values_mut() {
            let mut anchor = view.list.logical_scroll_top();
            let row = view.rows.remove(old);
            view.list.splice(old..old + 1, 0);
            view.list
                .splice_rows(new..new, [(key, Some(row.focus.clone()))]);
            view.rows.insert(new, row);
            // Splice adjusts other anchors, but resets one on the moved row.
            if anchor.item_ix == old {
                anchor.item_ix = new;
                view.list.scroll_to(anchor);
            }
        }
    }
}
