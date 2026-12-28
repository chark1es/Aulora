//! Row heights that survive a width change, scrolling away and coming back.
//!
//! A row's height depends on what it says and on how it was laid out, so both
//! are part of the key. An edit, a new width or a new text size never returns
//! a height measured for something else.
use std::collections::HashMap;

/// One version of one row. Raise `revision` whenever its content changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowKey {
    pub id: u64,
    pub revision: u32,
}

impl From<u64> for RowKey {
    fn from(id: u64) -> Self {
        Self { id, revision: 0 }
    }
}

/// Everything outside a row that its height depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowLayout {
    width: u32,
    scale: u32,
    /// Raised to forget every height at once.
    epoch: u32,
}

impl RowLayout {
    /// Compares exact values, since a fraction of a pixel can move a word to
    /// the next line.
    pub fn new(width: f32, scale: f32, epoch: u32) -> Self {
        Self {
            width: width.to_bits(),
            scale: scale.to_bits(),
            epoch,
        }
    }
}

type Heights = HashMap<(RowKey, RowLayout), f32>;

/// Keeps at least the `capacity` heights used last, and at most twice as many.
pub struct HeightCache {
    capacity: usize,
    recent: Heights,
    older: Heights,
}

impl HeightCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            recent: Heights::new(),
            older: Heights::new(),
        }
    }

    pub fn get(&mut self, row: RowKey, layout: RowLayout) -> Option<f32> {
        let key = (row, layout);
        if let Some(height) = self.recent.get(&key) {
            return Some(*height);
        }
        let height = self.older.remove(&key)?;
        self.insert(row, layout, height);
        Some(height)
    }

    pub fn insert(&mut self, row: RowKey, layout: RowLayout, height: f32) {
        // Dropping a whole generation costs nothing per frame and needs no
        // order of use to be kept.
        if self.recent.len() >= self.capacity && !self.recent.contains_key(&(row, layout)) {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert((row, layout), height);
    }

    pub fn len(&self) -> usize {
        self.recent.len() + self.older.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_height_belongs_to_one_message_revision_width_scale_and_epoch() {
        let mut cache = HeightCache::new(8);
        let row = RowKey { id: 7, revision: 1 };
        let layout = RowLayout::new(520., 1., 0);
        cache.insert(row, layout, 64.);
        assert_eq!(cache.get(row, layout), Some(64.));
        for (row, layout) in [
            (RowKey { id: 8, ..row }, layout),
            (RowKey { revision: 2, ..row }, layout),
            (row, RowLayout::new(520.5, 1., 0)),
            (row, RowLayout::new(520., 1.25, 0)),
            (row, RowLayout::new(520., 1., 1)),
        ] {
            assert_eq!(cache.get(row, layout), None, "{row:?} {layout:?}");
        }
    }

    #[test]
    fn returning_to_a_width_finds_its_heights_again() {
        let mut cache = HeightCache::new(8);
        let (wide, narrow) = (RowLayout::new(800., 1., 0), RowLayout::new(520., 1., 0));
        for id in 0..3 {
            cache.insert(id.into(), wide, 40.);
            cache.insert(id.into(), narrow, 60.);
        }
        for id in 0..3 {
            assert_eq!(cache.get(id.into(), wide), Some(40.));
            assert_eq!(cache.get(id.into(), narrow), Some(60.));
        }
    }

    #[test]
    fn a_long_session_stays_bounded_and_keeps_what_it_used_last() {
        let mut cache = HeightCache::new(100);
        let layout = RowLayout::new(520., 1., 0);
        for id in 0..10_000 {
            cache.insert(id.into(), layout, id as f32);
            assert!(cache.get(3.into(), layout).is_some() || id < 3);
            assert!(cache.len() <= 201, "{}", cache.len());
        }
        for id in 9_901..10_000 {
            assert_eq!(cache.get(id.into(), layout), Some(id as f32));
        }
        assert_eq!(cache.get(4.into(), layout), None);
    }
}
