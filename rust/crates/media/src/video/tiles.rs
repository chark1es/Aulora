//! The newest picture of each visible tile, ready for the screen.
//!
//! A tile that nobody looks at converts nothing. A visible one keeps only its
//! latest picture, and each picture is written once, into memory that is used
//! again: at most three buffers per tile, however slowly the window draws.

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use super::BgraFrame;

/// One on screen, one waiting, one being written.
const BUFFERS: usize = 3;

/// A decoded picture that can write itself out for the screen.
pub trait DecodedPicture {
    fn size(&self) -> (u32, u32);
    /// `out` holds exactly `width * height * 4` bytes.
    fn write_bgra(&self, out: &mut [u8]);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TilesStats {
    pub converted: u64,
    /// Replaced before the window drew it, or skipped because it still held all
    /// the buffers.
    pub dropped: u64,
    pub hidden: u64,
}

#[derive(Default)]
struct Tile {
    visible: bool,
    pool: Vec<Arc<BgraFrame>>,
    latest: Option<(u64, Arc<BgraFrame>)>,
    taken: u64,
}

pub struct Tiles<K> {
    tiles: Mutex<HashMap<K, Arc<Mutex<Tile>>>>,
    changed: Box<dyn Fn(&K) + Send + Sync>,
    sequence: AtomicU64,
    converted: AtomicU64,
    dropped: AtomicU64,
    hidden: AtomicU64,
}

impl<K: Clone + Eq + Hash> Tiles<K> {
    /// `changed` is told when a tile has a new picture. It runs on a media
    /// thread, so it should only ask the window to draw.
    pub fn new(changed: impl Fn(&K) + Send + Sync + 'static) -> Self {
        Self {
            tiles: Mutex::default(),
            changed: Box::new(changed),
            sequence: AtomicU64::new(0),
            converted: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            hidden: AtomicU64::new(0),
        }
    }

    fn tile(&self, key: &K) -> Arc<Mutex<Tile>> {
        let mut tiles = lock(&self.tiles);
        Arc::clone(tiles.entry(key.clone()).or_default())
    }

    /// Hiding a tile frees its memory.
    pub fn set_visible(&self, key: &K, visible: bool) {
        let tile = self.tile(key);
        let mut tile = lock(&tile);
        tile.visible = visible;
        if !visible {
            tile.pool.clear();
            tile.latest = None;
        }
    }

    pub fn is_visible(&self, key: &K) -> bool {
        lock(&self.tiles)
            .get(key)
            .is_some_and(|tile| lock(tile).visible)
    }

    /// Converts `picture` if its tile is visible and a buffer is free.
    pub fn push(&self, key: &K, picture: &dyn DecodedPicture) {
        let tile = self.tile(key);
        // Only this tile waits while its picture is written.
        let mut tile = lock(&tile);
        if !tile.visible {
            self.hidden.fetch_add(1, Ordering::Relaxed);
            return;
        }
        // A picture that was never drawn gives its buffer back first.
        if let Some((sequence, _)) = &tile.latest
            && *sequence > tile.taken
        {
            tile.latest = None;
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        let free = tile
            .pool
            .iter()
            .position(|buffer| Arc::strong_count(buffer) == 1);
        let mut buffer = match free {
            Some(index) => tile.pool.swap_remove(index),
            None if tile.pool.len() < BUFFERS => Arc::default(),
            None => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let (width, height) = picture.size();
        if let Some(frame) = Arc::get_mut(&mut buffer) {
            (frame.width, frame.height) = (width, height);
            frame.data.resize(width as usize * height as usize * 4, 0);
            picture.write_bgra(&mut frame.data);
        }
        tile.pool.push(Arc::clone(&buffer));
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        tile.latest = Some((sequence, buffer));
        drop(tile);
        self.converted.fetch_add(1, Ordering::Relaxed);
        (self.changed)(key);
    }

    /// The newest picture. Keep it only while it is on screen.
    pub fn latest(&self, key: &K) -> Option<Arc<BgraFrame>> {
        let tile = Arc::clone(lock(&self.tiles).get(key)?);
        let mut tile = lock(&tile);
        let (sequence, frame) = tile.latest.clone()?;
        tile.taken = sequence;
        Some(frame)
    }

    pub fn remove(&self, key: &K) {
        lock(&self.tiles).remove(key);
    }

    /// Forgets the picture but not that the tile is visible: its stream ended
    /// and may come back.
    pub fn blank(&self, key: &K) {
        let tile = lock(&self.tiles).get(key).cloned();
        if let Some(tile) = tile {
            lock(&tile).latest = None;
            (self.changed)(key);
        }
    }

    pub fn clear(&self) {
        lock(&self.tiles).clear();
    }

    pub fn stats(&self) -> TilesStats {
        TilesStats {
            converted: self.converted.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            hidden: self.hidden.load(Ordering::Relaxed),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Solid(u32, u32, u8);
    impl DecodedPicture for Solid {
        fn size(&self) -> (u32, u32) {
            (self.0, self.1)
        }
        fn write_bgra(&self, out: &mut [u8]) {
            assert_eq!(out.len(), (self.0 * self.1 * 4) as usize);
            out.fill(self.2);
        }
    }

    fn tiles() -> Tiles<u8> {
        let tiles = Tiles::new(|_| {});
        tiles.set_visible(&1, true);
        tiles
    }

    #[test]
    fn a_hidden_tile_costs_nothing() {
        let tiles = tiles();
        tiles.push(&2, &Solid(4, 4, 1));
        assert!(tiles.latest(&2).is_none());
        tiles.push(&1, &Solid(4, 4, 1));
        tiles.set_visible(&1, false);
        assert!(tiles.latest(&1).is_none());
        let stats = tiles.stats();
        assert_eq!((stats.converted, stats.hidden), (1, 1));
    }

    #[test]
    fn only_the_newest_picture_is_kept() {
        let tiles = tiles();
        for value in 1..=5 {
            tiles.push(&1, &Solid(4, 4, value));
        }
        assert_eq!(tiles.latest(&1).unwrap().data[0], 5);
        assert_eq!(tiles.stats().dropped, 4);
        assert_eq!(
            tiles.latest(&1).unwrap().data[0],
            5,
            "a window may draw the same picture again"
        );
    }

    #[test]
    fn a_window_that_holds_pictures_cannot_make_memory_grow() {
        let tiles = tiles();
        let mut held = vec![];
        for value in 1..=10 {
            tiles.push(&1, &Solid(4, 4, value));
            held.extend(tiles.latest(&1));
        }
        let mut buffers: Vec<_> = held.iter().map(Arc::as_ptr).collect();
        buffers.sort();
        buffers.dedup();
        assert_eq!(buffers.len(), BUFFERS);
        assert_eq!(held[0].data[0], 1, "a held picture never changes");
        held.clear();
        tiles.push(&1, &Solid(2, 2, 99));
        let frame = tiles.latest(&1).unwrap();
        assert_eq!((frame.width, frame.data.len(), frame.data[0]), (2, 16, 99));
    }

    #[test]
    fn an_ended_stream_leaves_its_tile_visible() {
        let tiles = tiles();
        tiles.push(&1, &Solid(4, 4, 1));
        tiles.blank(&1);
        assert!(tiles.latest(&1).is_none());
        assert!(tiles.is_visible(&1));
    }
}
