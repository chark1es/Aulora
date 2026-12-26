//! Offline Notes for the native shells: one field trip note with an itinerary
//! and a packing list. It lives in memory for one session.

/// Names an entry for as long as its note exists. A removed entry's ID is
/// never used again, so a view that still holds one can't reach another entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Itinerary,
    Packing,
}
impl Section {
    /// Reading order.
    pub const ALL: [Self; 2] = [Self::Itinerary, Self::Packing];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    id: EntryId,
    text: String,
    packed: Option<bool>,
}
impl Entry {
    pub fn id(&self) -> EntryId {
        self.id
    }
    /// Never blank, and never padded with spaces.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Whether a packing item is packed. Itinerary entries have no checkbox.
    pub fn packed(&self) -> Option<bool> {
        self.packed
    }
}

const ITINERARY: [&str; 5] = [
    "Sat July 18, 8:00 · Meet at the north trailhead",
    "Sat 9:30 · Walk the northern loop with offline maps",
    "Sat 17:00 · Set up camp by the river",
    "Sun July 19, 9:00 · Check the switchbacks against the paper map",
    "Sun 14:00 · Drive back",
];
const PACKING: [(&str, bool); 6] = [
    ("Paper map of the northern loop", true),
    ("Spare batteries", true),
    ("Phone with the full map pack", false),
    ("First aid kit", false),
    ("Water filter", false),
    ("Rain jacket", false),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notes {
    itinerary: Vec<Entry>,
    packing: Vec<Entry>,
    next: u64,
}

impl Default for Notes {
    /// The sample field trip.
    fn default() -> Self {
        let mut notes = Self {
            itinerary: vec![],
            packing: vec![],
            next: 0,
        };
        for text in ITINERARY {
            notes.push(Section::Itinerary, text, None);
        }
        for (text, packed) in PACKING {
            notes.push(Section::Packing, text, Some(packed));
        }
        notes
    }
}

impl Notes {
    pub fn entries(&self, section: Section) -> &[Entry] {
        match section {
            Section::Itinerary => &self.itinerary,
            Section::Packing => &self.packing,
        }
    }

    pub fn get(&self, id: EntryId) -> Option<&Entry> {
        self.itinerary
            .iter()
            .chain(&self.packing)
            .find(|entry| entry.id == id)
    }

    pub fn section(&self, id: EntryId) -> Option<Section> {
        Section::ALL
            .into_iter()
            .find(|section| self.entries(*section).iter().any(|entry| entry.id == id))
    }

    /// Adds to the end of a section. Blank text adds nothing.
    pub fn add(&mut self, section: Section, text: &str) -> Option<EntryId> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let packed = (section == Section::Packing).then_some(false);
        Some(self.push(section, text, packed))
    }

    /// Returns whether the text changed. Blank text is refused, so clearing a
    /// field never loses an entry. Use [`Self::remove`] for that.
    pub fn edit(&mut self, id: EntryId, text: &str) -> bool {
        let text = text.trim();
        let Some(entry) = self.get_mut(id) else {
            return false;
        };
        if text.is_empty() || entry.text == text {
            return false;
        }
        entry.text = text.into();
        true
    }

    /// Returns whether a checkbox changed.
    pub fn toggle(&mut self, id: EntryId) -> bool {
        let Some(packed) = self.get_mut(id).and_then(|entry| entry.packed.as_mut()) else {
            return false;
        };
        *packed = !*packed;
        true
    }

    /// Returns whether an entry was removed.
    pub fn remove(&mut self, id: EntryId) -> bool {
        let Some(section) = self.section(id) else {
            return false;
        };
        self.entries_mut(section).retain(|entry| entry.id != id);
        true
    }

    /// The entry after `id` in its section, or the one before the last. This is
    /// where the reader's place moves when `id` is removed.
    pub fn neighbor(&self, id: EntryId) -> Option<EntryId> {
        let entries = self.entries(self.section(id)?);
        let at = entries.iter().position(|entry| entry.id == id)?;
        entries
            .get(at + 1)
            .or_else(|| entries.get(at.checked_sub(1)?))
            .map(Entry::id)
    }

    fn entries_mut(&mut self, section: Section) -> &mut Vec<Entry> {
        match section {
            Section::Itinerary => &mut self.itinerary,
            Section::Packing => &mut self.packing,
        }
    }

    fn get_mut(&mut self, id: EntryId) -> Option<&mut Entry> {
        self.itinerary
            .iter_mut()
            .chain(&mut self.packing)
            .find(|entry| entry.id == id)
    }

    fn push(&mut self, section: Section, text: &str, packed: Option<bool>) -> EntryId {
        let id = EntryId(self.next);
        self.next += 1;
        self.entries_mut(section).push(Entry {
            id,
            text: text.into(),
            packed,
        });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(notes: &Notes, section: Section) -> Vec<EntryId> {
        notes.entries(section).iter().map(Entry::id).collect()
    }

    #[test]
    fn only_packing_items_have_a_checkbox() {
        let mut notes = Notes::default();
        let stop = ids(&notes, Section::Itinerary)[0];
        let item = ids(&notes, Section::Packing)[0];
        assert_eq!(notes.get(stop).unwrap().packed(), None);
        assert_eq!(notes.get(item).unwrap().packed(), Some(true));

        let before = notes.clone();
        assert!(!notes.toggle(stop));
        assert_eq!(notes, before);
        assert!(notes.toggle(item));
        assert_eq!(notes.get(item).unwrap().packed(), Some(false));
        assert!(notes.toggle(item));
        assert_eq!(notes, before);
    }

    #[test]
    fn additions_are_trimmed_unpacked_and_last() {
        let mut notes = Notes::default();
        let before = notes.clone();
        for blank in ["", "  ", "\t\n"] {
            assert_eq!(notes.add(Section::Packing, blank), None);
        }
        assert_eq!(notes, before);

        let item = notes.add(Section::Packing, "  Head torch ").unwrap();
        let entry = notes.entries(Section::Packing).last().unwrap();
        assert_eq!((entry.id(), entry.text()), (item, "Head torch"));
        assert_eq!(entry.packed(), Some(false));
        let stop = notes.add(Section::Itinerary, "Sun 16:00 · Home").unwrap();
        assert_eq!(notes.get(stop).unwrap().packed(), None);
        assert_eq!(notes.section(stop), Some(Section::Itinerary));
        assert_eq!(notes.section(item), Some(Section::Packing));
    }

    #[test]
    fn edits_keep_the_checkbox_and_refuse_blank_text() {
        let mut notes = Notes::default();
        let item = ids(&notes, Section::Packing)[0];
        assert!(notes.edit(item, " Two paper maps "));
        assert_eq!(notes.get(item).unwrap().text(), "Two paper maps");
        assert_eq!(notes.get(item).unwrap().packed(), Some(true));
        assert_eq!(ids(&notes, Section::Packing)[0], item);
        // Nothing changed, so there is nothing to redraw.
        assert!(!notes.edit(item, "Two paper maps  "));
        assert!(!notes.edit(item, "   "));
        assert_eq!(notes.get(item).unwrap().text(), "Two paper maps");
    }

    #[test]
    fn a_removed_id_is_never_reused() {
        let mut notes = Notes::default();
        let last = *ids(&notes, Section::Packing).last().unwrap();
        assert!(notes.remove(last));
        let before = notes.clone();
        assert!(!notes.remove(last));
        assert!(!notes.edit(last, "Tent"));
        assert!(!notes.toggle(last));
        assert_eq!(notes.neighbor(last), None);
        assert_eq!(notes, before);
        assert_ne!(notes.add(Section::Packing, "Tent"), Some(last));
        assert_eq!(notes.get(last), None);
    }

    #[test]
    fn a_removal_moves_to_a_neighbor_in_the_same_section() {
        let mut notes = Notes::default();
        let stops = ids(&notes, Section::Itinerary);
        assert_eq!(notes.neighbor(stops[0]), Some(stops[1]));
        assert_eq!(notes.neighbor(stops[4]), Some(stops[3]));
        for stop in &stops[1..] {
            assert!(notes.remove(*stop));
        }
        assert_eq!(notes.neighbor(stops[0]), None);
        assert!(notes.remove(stops[0]));
        assert!(notes.entries(Section::Itinerary).is_empty());
        assert_eq!(notes.entries(Section::Packing).len(), PACKING.len());
    }
}
