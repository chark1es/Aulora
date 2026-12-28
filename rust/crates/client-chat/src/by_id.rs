//! Something for each ID. A `BTreeMap` is all of its code once more for every type that is
//! in one, and a client has a dozen: in the browser that was 100 kB before compression.
//! Here the IDs are apart from what belongs to them, so looking for one is there once.
use aulora_api::Id;

/// Sorted by ID, as a `BTreeMap` is. A new one between others moves those behind it, which
/// is quick for the thousands that a workspace has, and wouldn't be for millions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ById<T> {
    ids: Vec<Id>,
    /// Each at the place of its ID.
    values: Vec<T>,
}

/// Where the ID is, or where it belongs.
fn place(ids: &[Id], id: &Id) -> Result<usize, usize> {
    ids.binary_search(id)
}

impl<T> Default for ById<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ById<T> {
    pub const fn new() -> Self {
        Self {
            ids: vec![],
            values: vec![],
        }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn contains_key(&self, id: &Id) -> bool {
        place(&self.ids, id).is_ok()
    }

    pub fn get(&self, id: &Id) -> Option<&T> {
        self.values.get(place(&self.ids, id).ok()?)
    }

    pub fn get_mut(&mut self, id: &Id) -> Option<&mut T> {
        self.values.get_mut(place(&self.ids, id).ok()?)
    }

    /// In place of what was there, which it returns.
    pub fn insert(&mut self, id: Id, value: T) -> Option<T> {
        match place(&self.ids, &id) {
            Ok(at) => Some(std::mem::replace(&mut self.values[at], value)),
            Err(at) => {
                self.ids.insert(at, id);
                self.values.insert(at, value);
                None
            }
        }
    }

    /// Only if there is nothing for this ID yet.
    pub fn add(&mut self, id: &Id, value: impl FnOnce() -> T) {
        if let Err(at) = place(&self.ids, id) {
            self.ids.insert(at, id.clone());
            self.values.insert(at, value());
        }
    }

    pub fn remove(&mut self, id: &Id) -> Option<T> {
        let at = place(&self.ids, id).ok()?;
        self.ids.remove(at);
        Some(self.values.remove(at))
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Id, &mut T) -> bool) {
        let old = std::mem::take(self);
        for (id, mut value) in old.ids.into_iter().zip(old.values) {
            if keep(&id, &mut value) {
                self.ids.push(id);
                self.values.push(value);
            }
        }
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.values.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Id, &T)> {
        self.ids.iter().zip(&self.values)
    }

    pub fn keys(&self) -> std::slice::Iter<'_, Id> {
        self.ids.iter()
    }

    pub fn values(&self) -> std::slice::Iter<'_, T> {
        self.values.iter()
    }

    pub fn into_keys(self) -> std::vec::IntoIter<Id> {
        self.ids.into_iter()
    }

    pub fn into_values(self) -> std::vec::IntoIter<T> {
        self.values.into_iter()
    }
}

/// The last one counts if an ID comes twice.
impl<T> FromIterator<(Id, T)> for ById<T> {
    fn from_iter<I: IntoIterator<Item = (Id, T)>>(all: I) -> Self {
        let mut found = Self::new();
        for (id, value) in all {
            found.insert(id, value);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn id(text: impl ToString) -> Id {
        Id::new(text.to_string()).unwrap()
    }

    /// Does the same to both, in an order that is the same in each run.
    #[test]
    fn it_does_what_a_tree_does() {
        let (mut own, mut tree) = (ById::new(), BTreeMap::new());
        let mut next = 7_u32;
        for round in 0..2_000 {
            next = next.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let key = id((next >> 16) % 97);
            match round % 5 {
                0 | 1 => assert_eq!(own.insert(key.clone(), round), tree.insert(key, round)),
                2 => {
                    own.add(&key, || round);
                    tree.entry(key).or_insert(round);
                }
                3 => assert_eq!(own.remove(&key), tree.remove(&key)),
                _ => {
                    assert_eq!(own.get(&key), tree.get(&key));
                    assert_eq!(own.contains_key(&key), tree.contains_key(&key));
                    if let (Some(a), Some(b)) = (own.get_mut(&key), tree.get_mut(&key)) {
                        (*a, *b) = (*a + 1, *b + 1);
                    }
                }
            }
            if round % 400 == 399 {
                own.retain(|_, value| *value % 3 != 0);
                tree.retain(|_, value| *value % 3 != 0);
            }
            assert!(own.iter().eq(tree.iter()), "round {round}");
            assert_eq!(own.len(), tree.len());
        }
        assert!(own.keys().eq(tree.keys()) && own.values().eq(tree.values()));
        assert!(!own.is_empty());
        assert!(own.clone().into_values().eq(tree.into_values()));
        own.clear();
        assert!(own.is_empty() && own.into_keys().next().is_none());
    }

    #[test]
    fn the_last_one_of_the_same_id_counts() {
        let all = [(id("b"), 1), (id("a"), 2), (id("b"), 3)];
        let found: ById<i32> = all.into_iter().collect();
        assert!(found.iter().eq([(&id("a"), &2), (&id("b"), &3)]));
    }
}
