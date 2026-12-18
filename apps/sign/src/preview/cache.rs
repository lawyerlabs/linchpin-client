//! Byte-bounded least-recently-used cache.
//!
//! Page textures are large; the budget is tracked in bytes rather than entry count.
//! An entry larger than the whole budget is refused without flushing the cache.
use std::collections::VecDeque;

/// A cache with a fixed byte budget. Oldest entries are evicted when the budget is exceeded.
pub struct ByteLru<K, V> {
    budget: usize,
    used: usize,
    /// Entries in insertion order, oldest first.
    entries: VecDeque<(K, V, usize)>,
}

impl<K: PartialEq, V> ByteLru<K, V> {
    pub fn new(budget: usize) -> Self {
        Self { budget, used: 0, entries: VecDeque::new() }
    }

    pub fn used(&self) -> usize {
        self.used
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Look up `key` and promote it to most-recently-used position.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let at = self.entries.iter().position(|(k, ..)| k == key)?;
        let entry = self.entries.remove(at)?;
        self.entries.push_back(entry);
        self.entries.back().map(|(_, v, _)| v)
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.iter().any(|(k, ..)| k == key)
    }

    /// Insert `value` costing `bytes`. Returns `false` and leaves the cache unchanged if
    /// `bytes` exceeds the whole budget; otherwise evicts old entries as needed.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) -> bool {
        // Remove an existing entry for this key so its old cost is not double-counted.
        if let Some(at) = self.entries.iter().position(|(k, ..)| *k == key)
            && let Some((.., old)) = self.entries.remove(at)
        {
            self.used -= old;
        }
        if bytes > self.budget {
            return false;
        }
        while self.used + bytes > self.budget {
            match self.entries.pop_front() {
                Some((.., old)) => self.used -= old,
                None => break,
            }
        }
        self.used += bytes;
        self.entries.push_back((key, value, bytes));
        true
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.used = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::ByteLru;

    #[test]
    fn evicts_least_recently_used_and_stays_within_budget() {
        let mut c = ByteLru::new(100);
        assert!(c.insert(1, "a", 40));
        assert!(c.insert(2, "b", 40));
        assert!(c.get(&1).is_some());
        assert!(c.insert(3, "c", 40));
        assert!(c.used() <= c.budget());
        assert!(c.contains(&1) && c.contains(&3), "recently used entries survive");
        assert!(!c.contains(&2), "the stale entry is evicted");
    }

    #[test]
    fn refuses_entry_larger_than_budget_without_flushing() {
        let mut c = ByteLru::new(100);
        c.insert(1, "a", 60);
        assert!(!c.insert(2, "huge", 101));
        assert!(c.contains(&1));
        assert_eq!(c.used(), 60);
    }

    #[test]
    fn replacing_a_key_does_not_double_count_cost() {
        let mut c = ByteLru::new(100);
        c.insert(1, "a", 60);
        c.insert(1, "b", 30);
        assert_eq!(c.used(), 30);
        assert_eq!(c.len(), 1);
    }
}
