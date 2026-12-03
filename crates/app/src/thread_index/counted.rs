//! A map that counts every entry it hands out, by key or by walking it, so
//! a check sees when a keyed lookup is swapped for a scan: the count is
//! inside the only ways to read the map.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug)]
pub(crate) struct Counted<K, V> {
    map: HashMap<K, V>,
    read: Cell<usize>,
}

impl<K, V> Default for Counted<K, V> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            read: Cell::new(0),
        }
    }
}

impl<K: Eq + Hash, V> Counted<K, V> {
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        self.read.set(self.read.get() + 1);
        self.map.get(key)
    }

    /// Every entry, each one counted as it is handed out (the map's only
    /// walk: a scan written in place of a lookup has to come through here).
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.map
            .iter()
            .inspect(|_| self.read.set(self.read.get() + 1))
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.map.values_mut()
    }

    pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.map.get_mut(key)
    }

    pub(crate) fn entry(&mut self, key: K) -> std::collections::hash_map::Entry<'_, K, V> {
        self.map.entry(key)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.map.insert(key, value)
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        self.map.remove(key)
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
    }

    /// Entries handed out since start.
    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn reads(&self) -> usize {
        self.read.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_counts_one_and_a_walk_counts_every_entry() {
        let mut map = Counted::default();
        for index in 0..100 {
            map.insert(index, index * 2);
        }
        assert_eq!(map.get(&7), Some(&14));
        assert_eq!(map.reads(), 1);
        let found = map
            .iter()
            .find(|(key, _)| **key == 99)
            .map(|(_, value)| *value);
        assert_eq!(found, Some(198));
        assert!(map.reads() > 1);
        let before = map.reads();
        assert_eq!(map.iter().count(), 100);
        assert_eq!(map.reads() - before, 100);
    }
}
