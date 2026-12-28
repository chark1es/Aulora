//! The file, as the parsers see it. They are written as if they could read it at once.
//! In truth each read that isn't at hand stops them, until somebody hands in the bytes.
use crate::{Tells, Why};
use std::{
    future::poll_fn,
    ops::Range,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::Poll,
};

/// Neighbouring reads come out of one block.
pub const BLOCK: u64 = 256 * 1024;
/// Tables that have to be in memory as a whole. A film of ten hours stays far below.
const MOST_TABLE: u64 = 16 * 1024 * 1024;

#[derive(Default)]
pub struct Slot {
    pub wanted: Range<u64>,
    pub given: Option<Vec<u8>>,
}

pub fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Source {
    pub size: u64,
    /// What the parsers have found so far among what goes.
    pub tells: Tells,
    slot: Arc<Mutex<Slot>>,
    start: u64,
    block: Vec<u8>,
}

impl Source {
    pub fn new(size: u64, slot: Arc<Mutex<Slot>>) -> Self {
        Self {
            size,
            tells: Tells::default(),
            slot,
            start: 0,
            block: Vec::new(),
        }
    }

    /// Makes sure that `at..at + length` is in the block. `length` is at most [`BLOCK`].
    async fn hold(&mut self, at: u64, length: u64) -> Result<(), Why> {
        let end = at.checked_add(length).filter(|end| *end <= self.size);
        let end = end.ok_or(Why::Damaged)?;
        if at >= self.start && end <= self.start + self.block.len() as u64 {
            return Ok(());
        }
        let wanted = at..self.size.min(at.saturating_add(BLOCK));
        let length = wanted.end - wanted.start;
        {
            let mut slot = lock(&self.slot);
            slot.wanted = wanted;
            slot.given = None;
        }
        let slot = self.slot.clone();
        let given = poll_fn(move |_| match lock(&slot).given.take() {
            Some(bytes) => Poll::Ready(bytes),
            None => Poll::Pending,
        });
        self.block = given.await;
        self.start = at;
        if self.block.len() as u64 != length {
            self.block = Vec::new();
            return Err(Why::Unread);
        }
        Ok(())
    }

    /// Exactly these bytes. A file that ends before is damaged.
    pub async fn read(&mut self, at: u64, length: u64) -> Result<&[u8], Why> {
        if length == 0 {
            return Ok(&[]);
        }
        if length > BLOCK {
            return Err(Why::TooLarge);
        }
        self.hold(at, length).await?;
        let from = (at - self.start) as usize;
        self.block
            .get(from..from + length as usize)
            .ok_or(Why::Unread)
    }

    /// At least one byte from here on, and as many as are at hand.
    pub async fn some(&mut self, at: u64) -> Result<&[u8], Why> {
        self.hold(at, 1).await?;
        let from = (at - self.start) as usize;
        self.block.get(from..).ok_or(Why::Unread)
    }

    pub async fn byte(&mut self, at: u64) -> Result<u8, Why> {
        Ok(self.array::<1>(at).await?[0])
    }

    pub async fn array<const N: usize>(&mut self, at: u64) -> Result<[u8; N], Why> {
        let bytes = self.read(at, N as u64).await?;
        bytes.try_into().map_err(|_| Why::Unread)
    }

    /// A whole table. It can be larger than one block.
    pub async fn load(&mut self, range: Range<u64>) -> Result<Vec<u8>, Why> {
        let length = range.end.checked_sub(range.start).ok_or(Why::Damaged)?;
        if range.end > self.size {
            return Err(Why::Damaged);
        }
        if length > MOST_TABLE {
            return Err(Why::TooLarge);
        }
        let mut all = Vec::with_capacity(length as usize);
        while (all.len() as u64) < length {
            let left = (length - all.len() as u64) as usize;
            let some = self.some(range.start + all.len() as u64).await?;
            all.extend_from_slice(&some[..some.len().min(left)]);
        }
        Ok(all)
    }

    /// Looks for a place and a camera in something that goes.
    pub async fn listen(&mut self, range: Range<u64>) -> Result<(), Why> {
        let length = range.end.saturating_sub(range.start);
        if self.is_blank(range.start, length).await? {
            return Ok(());
        }
        match self.load(range).await {
            Ok(text) => self.tells.words(&text),
            Err(Why::Unread) => return Err(Why::Unread),
            Err(_) => self.tells.unsure(),
        }
        Ok(())
    }

    /// Whether the file has these bytes there.
    pub async fn holds(&mut self, at: u64, bytes: &[u8]) -> Result<bool, Why> {
        let mut done = 0;
        while done < bytes.len() {
            let some = self.some(at + done as u64).await?;
            let count = some.len().min(bytes.len() - done);
            if some[..count] != bytes[done..done + count] {
                return Ok(false);
            }
            done += count;
        }
        Ok(true)
    }

    /// Whether the file has only zeros there.
    pub async fn is_blank(&mut self, at: u64, length: u64) -> Result<bool, Why> {
        let mut done = 0;
        while done < length {
            let some = self.some(at + done).await?;
            let count = (some.len() as u64).min(length - done);
            if some[..count as usize].iter().any(|byte| *byte != 0) {
                return Ok(false);
            }
            done += count;
        }
        Ok(true)
    }
}

pub fn be16(bytes: &[u8], at: usize) -> Result<u16, Why> {
    let two = bytes.get(at..at.saturating_add(2)).ok_or(Why::Damaged)?;
    Ok(u16::from_be_bytes([two[0], two[1]]))
}

pub fn be32(bytes: &[u8], at: usize) -> Result<u32, Why> {
    let four = bytes.get(at..at.saturating_add(4)).ok_or(Why::Damaged)?;
    Ok(u32::from_be_bytes([four[0], four[1], four[2], four[3]]))
}

pub fn be64(bytes: &[u8], at: usize) -> Result<u64, Why> {
    let high = be32(bytes, at)?;
    let low = be32(bytes, at.saturating_add(4))?;
    Ok((u64::from(high) << 32) | u64::from(low))
}
