//! Bounded data-URL cache. Lookups do not scan the table. The byte budget
//! includes reserved capacities of the paths and icon strings.
use std::collections::HashMap;

const MAX_ENTRIES: usize = 128;
const MAX_BYTES: usize = 3 * 1024 * 1024;

struct Entry {
    data: String,
    used: u64,
}

#[derive(Default)]
pub struct IconCache {
    items: HashMap<String, Entry>,
    tick: u64,
    bytes: usize,
}

impl IconCache {
    pub fn get(&mut self, path: &str) -> Option<&String> {
        let entry = self.items.get_mut(path)?;
        self.tick = self.tick.saturating_add(1);
        entry.used = self.tick;
        Some(&entry.data)
    }

    pub fn insert(&mut self, path: String, data: String) {
        let cost = path.capacity() + data.capacity();
        if let Some((old, value)) = self.items.remove_entry(&path) {
            self.bytes -= old.capacity() + value.data.capacity();
        }
        if cost > MAX_BYTES {
            return;
        }
        self.tick = self.tick.saturating_add(1);
        self.items.insert(
            path,
            Entry {
                data,
                used: self.tick,
            },
        );
        self.bytes += cost;
        while self.items.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            let Some((path, _)) = self.items.iter().min_by_key(|(_, entry)| entry.used) else {
                break;
            };
            let key = path.clone();
            if let Some((old, value)) = self.items.remove_entry(&key) {
                self.bytes -= old.capacity() + value.data.capacity();
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_icon_survives_capacity_eviction() {
        let mut c = IconCache::default();
        for i in 0..MAX_ENTRIES {
            c.insert(i.to_string(), "png".into());
        }
        assert!(c.get("0").is_some());
        c.insert("extra".into(), "data".into());
        assert_eq!(c.items.len(), MAX_ENTRIES);
        assert!(c.get("0").is_some());
        assert!(c.get("1").is_none());
        assert!(c.get("extra").is_some());
    }

    #[test]
    fn replacement_and_clear_release_capacity() {
        let mut c = IconCache::default();
        c.insert("one".into(), String::with_capacity(MAX_BYTES / 2));
        c.insert("two".into(), String::with_capacity(MAX_BYTES / 2));
        assert!(c.get("one").is_none());
        c.insert("two".into(), "new".into());
        assert!(c.bytes < 128);
        assert_eq!(c.get("two").map(String::as_str), Some("new"));
        c.insert("oversized".into(), String::with_capacity(MAX_BYTES));
        assert!(c.get("oversized").is_none());
        assert!(c.get("two").is_some());
        c.clear();
        assert_eq!(c.bytes, 0);
        assert!(c.items.is_empty());
    }
}
