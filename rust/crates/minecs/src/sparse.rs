use std::cmp::Ordering;

/// Dense iteration with constant-time membership and swap removal.
/// The all-ones id represents a missing slot in older serialized lists.
#[derive(Clone, Debug, Default)]
pub struct SparseSet {
    pub dense: Vec<u32>,
    sparse: Vec<u32>,
}

impl SparseSet {
    pub fn new(size: usize) -> Self {
        Self {
            dense: Vec::new(),
            sparse: vec![0; size],
        }
    }

    pub fn index(&self, id: u32) -> Option<usize> {
        let at = *self.sparse.get(id as usize)? as usize;
        (self.dense.get(at) == Some(&id)).then_some(at)
    }

    pub fn has(&self, id: u32) -> bool {
        self.index(id).is_some()
    }

    fn set_index(&mut self, id: u32, index: usize) {
        if id == u32::MAX {
            return;
        }
        let at = id as usize;
        if at >= self.sparse.len() {
            self.sparse
                .resize((at + 1).max(self.sparse.len().saturating_mul(2)).max(8), 0);
        }
        self.sparse[at] = index as u32;
    }

    pub fn add(&mut self, id: u32) -> bool {
        if self.has(id) {
            return false;
        }
        self.set_index(id, self.dense.len());
        self.dense.push(id);
        true
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        self.dense.swap_remove(index);
        if index < self.dense.len() {
            self.set_index(self.dense[index], index);
        }
        true
    }

    pub fn sort_by(&mut self, mut compare: impl FnMut(u32, u32) -> Ordering) {
        self.dense.sort_by(|a, b| compare(*a, *b));
        self.reindex();
    }

    pub fn reindex(&mut self) {
        for at in 0..self.dense.len() {
            self.set_index(self.dense[at], at);
        }
    }

    pub fn reset(&mut self, ids: &[u32]) {
        self.dense.clear();
        self.dense.extend_from_slice(ids);
        self.reindex();
    }

    pub fn sync(&mut self, ids: &[u32]) {
        self.dense.truncate(ids.len());
        for (at, &id) in ids.iter().enumerate() {
            if at == self.dense.len() {
                self.dense.push(id);
            } else if self.dense[at] == id && self.index(id) == Some(at) {
                continue;
            } else {
                self.dense[at] = id;
            }
            self.set_index(id, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_remove_and_duplicates() {
        let mut s = SparseSet::new(2);
        for id in [5, 2, 8, 1] {
            assert!(s.add(id));
            assert!(!s.add(id));
        }
        s.sort_by(|a, b| a.cmp(&b));
        assert_eq!(s.dense, [1, 2, 5, 8]);
        assert!(!s.remove(99));
        assert!(!s.has(u32::MAX));
        assert!(s.remove(2));
        assert_eq!(s.index(8), Some(1));
        assert_eq!(s.dense, [1, 8, 5]);
        assert!(!s.has(2));
    }

    #[test]
    fn reset_and_sync_match_including_growth_holes_and_duplicates() {
        let mut a = SparseSet::default();
        let mut b = SparseSet::new(4);
        for ids in [
            &[1, 2, 3][..],
            &[9, 3, 40, 2, 7],
            &[7, 9],
            &[],
            &[5, 5],
            &[5],
            &[40, 5, 1],
            &[u32::MAX, 3],
        ] {
            a.reset(ids);
            b.sync(ids);
            assert_eq!(a.dense, ids);
            assert_eq!(b.dense, ids);
            for id in 0..50 {
                assert_eq!(a.has(id), ids.contains(&id));
                assert_eq!(a.index(id), b.index(id));
            }
            if let Some(&id) = ids.first() {
                a.remove(id);
                b.remove(id);
                assert_eq!(a.dense, b.dense);
            }
        }
    }
}
