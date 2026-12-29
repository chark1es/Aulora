//! Texts that can outgrow one draft, such as everything that a phone knows of a large workspace.
use crate::{Draft, DraftSave, Error, MAX_DRAFT, Result, Store, backend::Write, store::DRAFT};

/// Begins a draft that only says in how many parts the text is. No other text begins with it.
const PARTS: char = '\u{1}';
/// 64 MiB in all. Every save goes through the memory as a whole.
const MOST_PARTS: usize = 64;

/// In how many parts it is. Nothing if the draft is the text itself.
fn count(draft: &str) -> Option<usize> {
    draft.strip_prefix(PARTS)?.parse().ok()
}

fn part(slot: &str, at: usize) -> String {
    format!("{slot}/part {at}")
}

fn pieces(mut text: &str) -> Vec<&str> {
    let mut all = vec![];
    while !text.is_empty() {
        let (one, rest) = text.split_at(text.floor_char_boundary(MAX_DRAFT));
        all.push(one);
        text = rest;
    }
    all
}

impl Store {
    /// What [`Store::save_long_draft`] has saved there. Empty if nothing is.
    pub fn long_draft(&self, stream: &str, slot: &str) -> Result<String> {
        let first = self.draft(stream, slot)?.text;
        let Some(count) = count(&first) else {
            return Ok(first);
        };
        let mut text = String::new();
        for at in 0..count {
            let one = self.stored_draft(stream, &part(slot, at))?.text;
            if one.is_empty() {
                return Err(Error::Damaged("a part of a draft"));
            }
            text.push_str(&one);
        }
        Ok(text)
    }

    /// The same as [`Store::save_draft`] for a text of any length up to 64 MiB, and for a slot that
    /// only one view writes to: nobody is asked for a revision, and the last one wins. All of it is
    /// saved in one step. If that fails, the text from before is still whole. Never use
    /// [`Store::save_draft`] for the same slot.
    pub fn save_long_draft(&mut self, stream: &str, slot: &str, text: &str) -> Result<()> {
        let saved = self.write_long_draft(stream, slot, text);
        // It has no revision, and nobody else writes there.
        let noted = saved.clone().map(|()| DraftSave::Saved(0));
        self.note_draft(stream, slot, text, &noted);
        saved
    }

    fn write_long_draft(&mut self, stream: &str, slot: &str, text: &str) -> Result<()> {
        self.readable()?;
        let is_one = text.len() <= MAX_DRAFT && !text.starts_with(PARTS);
        let parts = if is_one { vec![] } else { pieces(text) };
        if parts.len() > MOST_PARTS || slot.len() > 200 {
            return Err(Error::Invalid("draft"));
        }
        self.known_stream(stream)?;
        // An uncertain submission may still have to clear a draft.
        if !self.carried.is_empty() {
            self.commit(vec![])?;
        }
        let old = self.stored_draft(stream, slot)?;
        let revision = old.revision + 1;
        let mut writes = vec![];
        for (at, one) in parts.iter().enumerate() {
            let slot = part(slot, at);
            // Most of a long list is the same as before.
            let there = self.stored_draft(stream, &slot);
            if !there.is_ok_and(|there| there.text == *one) {
                let text = (*one).to_owned();
                writes.push(self.draft_write(stream, &slot, &Draft { revision, text })?);
            }
        }
        let scope = self.scope("drafts", stream)?;
        for at in parts.len()..count(&old.text).unwrap_or_default().min(MOST_PARTS) {
            writes.push(Write::Delete(self.address(
                DRAFT,
                scope,
                &part(slot, at),
            )?));
        }
        let text = if is_one {
            text.to_owned()
        } else {
            format!("{PARTS}{}", parts.len())
        };
        if old.text != text {
            writes.push(self.draft_write(stream, slot, &Draft { revision, text })?);
        }
        if !writes.is_empty() {
            self.commit(writes)?;
        }
        Ok(())
    }
}
