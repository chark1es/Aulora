//! A map as a sorted list.
//!
//! The compiler writes the code of a map again for each type that is in one. For a `BTreeMap`
//! that is long, and the rules have a dozen of them, so in a browser they were a tenth of
//! everything that is loaded for notices. These maps have as many entries as a person has
//! channels, and most of them only a few.

use std::vec;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Table<K, V>(Vec<(K, V)>);

impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Self(vec![])
    }
}

impl<K: Ord, V> Table<K, V> {
    fn find(&self, key: &K) -> Result<usize, usize> {
        self.0.binary_search_by(|(own, _)| own.cmp(key))
    }

    pub fn get(&self, key: &K) -> Option<&V> {
        let at = self.find(key).ok()?;
        Some(&self.0[at].1)
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let at = self.find(key).ok()?;
        Some(&mut self.0[at].1)
    }

    pub fn contains_key(&self, key: &K) -> bool {
        self.find(key).is_ok()
    }

    /// What is there for a key, or this, which is there from now on.
    pub fn get_or(&mut self, key: K, new: impl FnOnce() -> V) -> &mut V {
        let at = self.find(&key).unwrap_or_else(|at| {
            self.0.insert(at, (key, new()));
            at
        });
        &mut self.0[at].1
    }

    pub fn insert(&mut self, key: K, value: V) {
        match self.find(&key) {
            Ok(at) => self.0[at].1 = value,
            Err(at) => self.0.insert(at, (key, value)),
        }
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let at = self.find(key).ok()?;
        Some(self.0.remove(at).1)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        self.0.retain(|(key, value)| keep(key, value));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// In the order of the keys, as everything here.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.0.iter().map(|(key, value)| (key, value))
    }

    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.0.iter().map(|(key, _)| key)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, value)| value)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.iter_mut().map(|(_, value)| value)
    }
}

impl<K, V> IntoIterator for Table<K, V> {
    type Item = (K, V);
    type IntoIter = vec::IntoIter<(K, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Sorts a list. What is equal stays in its order. The library's own sort is made for millions,
/// and is 3 kB of code for each type. These lists have some hundred at most.
pub(crate) fn sort<T>(list: &mut Vec<T>, is_before: impl Fn(&T, &T) -> bool) {
    for at in 1..list.len() {
        let one = &list[at];
        let place = list[..at].partition_point(|own| !is_before(one, own));
        // Mostly they are nearly sorted already.
        if place < at {
            let one = list.remove(at);
            list.insert(place, one);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn it_sorts_as_the_standard_library_does() {
        for length in 0_u32..60 {
            let new = (0..length).map(|at| (at * 37 % 23, at));
            let mut own: Vec<(u32, u32)> = new.collect();
            let mut other = own.clone();
            sort(&mut own, |a, b| a.0 < b.0);
            other.sort_by_key(|one| one.0);
            assert_eq!(own, other, "{length}");
        }
    }

    #[test]
    fn it_is_what_a_map_of_the_standard_library_is() {
        let (mut own, mut map) = (Table::default(), BTreeMap::new());
        // Every key comes several times, and in no order.
        for step in 0_u32..400 {
            let key = step * 37 % 23;
            match step % 5 {
                0 | 1 => {
                    own.insert(key, step);
                    map.insert(key, step);
                }
                2 => {
                    *own.get_or(key, || 7) += 1;
                    *map.entry(key).or_insert(7) += 1;
                }
                3 => assert_eq!(own.remove(&key), map.remove(&key)),
                _ => {
                    if let (Some(own), Some(map)) = (own.get_mut(&key), map.get_mut(&key)) {
                        *own += 2;
                        *map += 2;
                    }
                }
            }
            assert_eq!(own.get(&key), map.get(&key));
            assert_eq!(own.contains_key(&key), map.contains_key(&key));
            assert_eq!(own.len(), map.len());
            assert!(own.iter().eq(map.iter()), "{step}");
        }
        assert!(own.len() > 3);
        assert!(own.keys().eq(map.keys()) && own.values().eq(map.values()));
        own.retain(|key, _| key % 2 == 0);
        map.retain(|key, _| key % 2 == 0);
        assert!(own.clone().into_iter().eq(map));
        own.clear();
        assert_eq!(own, Table::default());
    }
}
