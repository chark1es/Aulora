//! Unsent text that every view of a conversation shares, and window layouts.
use crate::{
    Error, Result, Store,
    backend::{Range, Write},
    codec::{Reader, Writer},
    store::{DRAFT, WINDOW},
};

/// Longest draft in bytes. It leaves room for text that is over the send
/// limit, so that nothing the user typed is cut off. The unsaved changes of an
/// open document are a draft as well, and they set the size.
pub const MAX_DRAFT: usize = 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// Grows with every change, including a clear. Zero means never saved.
    pub revision: u64,
    pub text: String,
}

/// All drafts of one stream, from [`Store::drafts`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drafts {
    /// In no order. Those that were cleared aren't among them.
    pub texts: Vec<String>,
    /// Others are there too, and can't be read.
    pub damaged: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use = "a conflict means that the text wasn't saved"]
pub enum DraftSave {
    Saved(u64),
    /// Another view saved first. Nothing changed. Merge or adopt this draft,
    /// then save again with its revision.
    Conflict(Draft),
}

/// Where a tab points. It holds IDs only. Check access again before opening it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    /// Lowercase letters and hyphens, such as `chat` or `drive-file`.
    pub route: String,
    pub resource: String,
    pub anchor: Option<String>,
}

impl Descriptor {
    /// Rejects text that isn't shaped like an ID, such as a URL or a path.
    fn valid(&self) -> bool {
        let route = |b: u8| b.is_ascii_lowercase() || b == b'-';
        let id = |text: &str| {
            (1..=128).contains(&text.len())
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
        };
        (1..=32).contains(&self.route.len())
            && self.route.bytes().all(route)
            && id(&self.resource)
            && self.anchor.as_deref().is_none_or(id)
    }
}

/// One window. `layout` is the versioned tree from `aulora-workspace`, which
/// refers to `tabs` by position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub layout: String,
    pub tabs: Vec<Descriptor>,
}

fn opened(record: &[u8]) -> Result<Draft> {
    let mut input = Reader::new(record);
    let draft = Draft {
        revision: input.u64()?,
        text: input.string()?,
    };
    input.end()?;
    Ok(draft)
}

const MAX_WINDOWS: usize = 32;
const MAX_TABS: usize = 512;
const MAX_LAYOUT: usize = 64 * 1024;

impl Store {
    pub fn draft(&self, stream: &str, slot: &str) -> Result<Draft> {
        self.readable()?;
        self.available(stream)?;
        self.stored_draft(stream, slot)
    }

    fn stored_draft(&self, stream: &str, slot: &str) -> Result<Draft> {
        let at = self.address(DRAFT, self.scope("drafts", stream)?, slot)?;
        let Some((_, record)) = self.read(&at)? else {
            return Ok(Draft::default());
        };
        opened(&record)
    }

    /// The text of every slot of this stream, for a feature that keeps one draft for each thing
    /// that it does and has to find all of them after a restart. The names of the slots aren't
    /// known here, so say in the text what it is.
    pub fn drafts(&self, stream: &str) -> Result<Drafts> {
        const PAGE: usize = 256;
        self.readable()?;
        self.available(stream)?;
        let scope = self.scope("drafts", stream)?;
        let (mut range, mut found) = (Range::first(PAGE), Drafts::default());
        loop {
            let page = self.backend.list(DRAFT, &scope, range)?;
            for cell in &page {
                // One that is damaged doesn't cost the others.
                let draft = self.open_cell(DRAFT, scope, cell);
                match draft.and_then(|record| opened(&record)) {
                    Ok(draft) if draft.text.is_empty() => {}
                    Ok(draft) => found.texts.push(draft.text),
                    Err(_) => found.damaged = true,
                }
            }
            match page.last() {
                Some(last) if page.len() == PAGE => range.from = Some((last.position, last.key)),
                _ => return Ok(found),
            }
        }
    }

    fn draft_write(&self, stream: &str, slot: &str, draft: &Draft) -> Result<Write> {
        let at = self.address(DRAFT, self.scope("drafts", stream)?, slot)?;
        let mut out = Writer::default();
        out.u64(draft.revision);
        out.str(&draft.text);
        self.put(at, 0, &out.finish())
    }

    /// Saves `text` if no other view saved after `base`, the revision this
    /// view last read or saved. `slot` separates the composers of one stream,
    /// such as a thread. Empty text clears the draft and keeps its revision,
    /// so that an old view can't restore it.
    pub fn save_draft(
        &mut self,
        stream: &str,
        slot: &str,
        base: u64,
        text: &str,
    ) -> Result<DraftSave> {
        let saved = self.write_draft(stream, slot, base, text);
        if matches!(saved, Ok(DraftSave::Conflict(_))) {
            // Whoever merges it saves it once more.
            return saved;
        }
        // Without words there is nothing to lose. Where access has ended, the app that purges the
        // stream offers them for copying.
        let is_over = saved.is_ok() || saved == Err(Error::Denied) || text.trim().is_empty();
        let place = (stream.to_owned(), slot.to_owned());
        if is_over {
            self.refused.remove(&place);
        } else {
            self.refused.insert(place);
        }
        saved
    }

    /// Where the last save of a draft failed, such as on a full disk: each stream with its slot.
    /// Only the memory has the newest words of these, so they are lost if the app ends now.
    pub fn refused(&self) -> impl Iterator<Item = (&str, &str)> {
        let all = self.refused.iter();
        all.map(|(stream, slot)| (&**stream, &**slot))
    }

    fn write_draft(
        &mut self,
        stream: &str,
        slot: &str,
        base: u64,
        text: &str,
    ) -> Result<DraftSave> {
        self.readable()?;
        if text.len() > MAX_DRAFT || slot.len() > 256 {
            return Err(Error::Invalid("draft"));
        }
        self.known_stream(stream)?;
        // An uncertain submission may still have to clear this draft.
        if !self.carried.is_empty() {
            self.commit(vec![])?;
        }
        let current = self.stored_draft(stream, slot)?;
        // Repeating a save whose result was lost isn't a conflict.
        if current.text == text {
            return Ok(DraftSave::Saved(current.revision));
        }
        if current.revision != base {
            return Ok(DraftSave::Conflict(current));
        }
        let next = Draft {
            revision: base + 1,
            text: text.into(),
        };
        let write = self.draft_write(stream, slot, &next)?;
        self.commit(vec![write])?;
        Ok(DraftSave::Saved(next.revision))
    }

    /// Empties a slot whatever is in it, also what is damaged and can't be read. **Only somebody
    /// who knows that may choose it:** [`Store::draft`] can give the words back a moment later, such
    /// as after the lease has gone on.
    pub fn give_up_draft(&mut self, stream: &str, slot: &str) -> Result<()> {
        self.readable()?;
        if slot.len() > 256 {
            return Err(Error::Invalid("draft"));
        }
        self.known_stream(stream)?;
        if !self.carried.is_empty() {
            self.commit(vec![])?;
        }
        let revision = match self.stored_draft(stream, slot) {
            Ok(old) => old.revision,
            Err(Error::Damaged(_)) => 0,
            Err(error) => return Err(error),
        };
        let empty = Draft {
            revision: revision + 1,
            text: String::new(),
        };
        let write = self.draft_write(stream, slot, &empty)?;
        self.commit(vec![write])?;
        self.refused.remove(&(stream.to_owned(), slot.to_owned()));
        Ok(())
    }

    /// Forgets a slot with its revision, for a name that is never used again. An old view could
    /// bring back any other: clear those with [`Store::save_draft`].
    pub fn forget_draft(&mut self, stream: &str, slot: &str) -> Result<()> {
        self.readable()?;
        let at = self.address(DRAFT, self.scope("drafts", stream)?, slot)?;
        // Something may still wait to be written there.
        if !self.carried.is_empty() {
            self.commit(vec![])?;
        }
        Ok(self.commit(vec![Write::Delete(at)])?)
    }

    /// Takes a draft that is still at this revision out of its slot, and writes `text` into another
    /// one in the same step. For words that [`Store::enqueue`] had no room for, so that the next ones
    /// don't take their place.
    pub fn set_aside(
        &mut self,
        (from, old, revision): (&str, &str, u64),
        (to, new): (&str, &str),
        text: &str,
    ) -> Result<()> {
        self.readable()?;
        let cleared = self.submitted_draft(from, old, revision)?;
        let cleared = cleared.ok_or(Error::Invalid("draft"))?;
        let kept = self.kept_write(to, new, text);
        let kept = kept.ok_or(Error::Invalid("draft"))?;
        Ok(self.commit(vec![cleared, kept])?)
    }

    /// The write for [`Store::settle`]. Nothing if the slot can't have this.
    pub(crate) fn kept_write(&mut self, stream: &str, slot: &str, text: &str) -> Option<Write> {
        if text.len() > MAX_DRAFT || slot.len() > 256 {
            return None;
        }
        self.known_stream(stream).ok()?;
        let revision = self
            .stored_draft(stream, slot)
            .map_or(0, |old| old.revision);
        let next = Draft {
            revision: revision + 1,
            text: text.into(),
        };
        self.draft_write(stream, slot, &next).ok()
    }

    /// The write that clears a submitted draft, if no other view changed it.
    pub(crate) fn submitted_draft(
        &self,
        stream: &str,
        slot: &str,
        revision: u64,
    ) -> Result<Option<Write>> {
        let current = self.stored_draft(stream, slot)?;
        if current.revision != revision || current.text.is_empty() {
            return Ok(None);
        }
        let cleared = Draft {
            revision: revision + 1,
            text: String::new(),
        };
        self.draft_write(stream, slot, &cleared).map(Some)
    }

    /// Saved windows by ID.
    pub fn windows(&self) -> Result<Vec<(String, Window)>> {
        self.readable()?;
        let mut windows = vec![];
        for (_, record) in self.read_all(WINDOW, self.scope("device", "windows")?)? {
            let mut input = Reader::new(&record);
            let id = input.string()?;
            let layout = input.string()?;
            let mut tabs = vec![];
            for _ in 0..input.u32()? {
                tabs.push(Descriptor {
                    route: input.string()?,
                    resource: input.string()?,
                    anchor: input.option(Reader::string)?,
                });
            }
            input.end()?;
            windows.push((id, Window { layout, tabs }));
        }
        windows.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(windows)
    }

    pub fn save_window(&mut self, id: &str, window: &Window) -> Result<()> {
        let mut windows = self.windows()?;
        windows.retain(|(other, _)| other != id);
        if id.is_empty()
            || id.len() > 64
            || windows.len() >= MAX_WINDOWS
            || window.layout.len() > MAX_LAYOUT
            || window.tabs.len() > MAX_TABS
            || !window.tabs.iter().all(Descriptor::valid)
        {
            return Err(Error::Invalid("window"));
        }
        let mut out = Writer::default();
        out.str(id);
        out.str(&window.layout);
        out.u32(u32::try_from(window.tabs.len()).expect("bounded above"));
        for tab in &window.tabs {
            out.str(&tab.route);
            out.str(&tab.resource);
            out.option(tab.anchor.as_deref(), Writer::str);
        }
        let at = self.address(WINDOW, self.scope("device", "windows")?, id)?;
        let write = self.put(at, 0, &out.finish())?;
        Ok(self.commit(vec![write])?)
    }

    pub fn close_window(&mut self, id: &str) -> Result<()> {
        self.readable()?;
        let at = self.address(WINDOW, self.scope("device", "windows")?, id)?;
        Ok(self.commit(vec![Write::Delete(at)])?)
    }
}
