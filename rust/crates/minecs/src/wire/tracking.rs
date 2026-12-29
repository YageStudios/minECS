//! A dirty id occurs once per column between sends. Each serializer sees the batches
//! since its own last send, in write order, even when other serializers run faster.
use super::Key;
use crate::Result;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

#[derive(Default)]
struct Bucket {
    ids: Vec<u32>,
    marks: Vec<u64>,
}

impl Bucket {
    fn mark(&mut self, eid: u32) {
        let word = eid as usize / 64;
        if word >= self.marks.len() {
            self.marks.resize(word + 1, 0);
        }
        let bit = 1_u64 << (eid % 64);
        if self.marks[word] & bit == 0 {
            self.marks[word] |= bit;
            self.ids.push(eid);
        }
    }

    fn clear(&mut self) {
        for eid in self.ids.drain(..) {
            self.marks[eid as usize / 64] = 0;
        }
    }
}

pub(super) enum Ids {
    Some(Vec<u32>),
    All,
}

impl Default for Ids {
    fn default() -> Self {
        Self::Some(Vec::new())
    }
}

impl Ids {
    fn append(&mut self, batch: &[u32], capacity: u32) {
        if let Self::Some(ids) = self {
            if ids.len() + batch.len() > capacity as usize {
                *self = Self::All;
            } else {
                ids.extend_from_slice(batch);
            }
        }
    }

    pub(super) fn slice(&self) -> Option<&[u32]> {
        match self {
            Self::Some(ids) => Some(ids),
            Self::All => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Pending {
    pub masks: Ids,
    pub columns: HashMap<Key, Ids>,
    /// After a load, compare even untouched slots to clear prior state.
    pub resync: bool,
    /// A snapshot may have captured intermediate values that were later changed back.
    pub resend: bool,
}

struct Consumer {
    owner: Weak<()>,
    pending: Pending,
}

/// Allocates nothing until the first delta baseline.
#[derive(Default)]
pub(crate) struct Tracking {
    consumers: Vec<Consumer>,
    capacity: u32,
    masks: Bucket,
    columns: Vec<Vec<Bucket>>,
}

impl Tracking {
    pub(crate) fn mark_mask(&mut self, eid: u32) {
        if eid < self.capacity {
            self.masks.mark(eid);
        }
    }

    #[inline]
    pub(crate) fn mark(&mut self, cid: usize, field: usize, eid: u32) {
        if eid < self.capacity {
            self.mark_column(cid, field, eid);
        }
    }

    fn mark_column(&mut self, cid: usize, field: usize, eid: u32) {
        if cid >= self.columns.len() {
            self.columns.resize_with(cid + 1, Vec::new);
        }
        let fields = &mut self.columns[cid];
        if field >= fields.len() {
            fields.resize_with(field + 1, Bucket::default);
        }
        fields[field].mark(eid);
    }

    pub(crate) fn resync(&mut self) {
        for consumer in &mut self.consumers {
            consumer.pending.resync = true;
        }
    }

    pub(crate) fn resend(&mut self) {
        for consumer in &mut self.consumers {
            consumer.pending.resend = true;
        }
    }

    pub(super) fn subscribe(&mut self, capacity: u32) -> Rc<()> {
        let owner = Rc::new(());
        self.consumers.push(Consumer {
            owner: Rc::downgrade(&owner),
            pending: Pending::default(),
        });
        self.capacity = capacity;
        owner
    }

    pub(super) fn pending_mut(&mut self, owner: &Rc<()>) -> Result<&mut Pending> {
        let key = Rc::as_ptr(owner);
        self.consumers
            .iter_mut()
            .find(|consumer| consumer.owner.as_ptr() == key)
            .map(|consumer| &mut consumer.pending)
            .ok_or_else(|| "minECS - delta serializer belongs to a different world".to_owned())
    }

    /// Skip dropped consumers without requiring a mutable World in DeltaSerializer::drop.
    pub(super) fn publish(&mut self) {
        self.consumers
            .retain(|consumer| consumer.owner.strong_count() != 0);
        for consumer in &mut self.consumers {
            consumer
                .pending
                .masks
                .append(&self.masks.ids, self.capacity);
        }
        self.masks.clear();
        for (cid, fields) in self.columns.iter_mut().enumerate() {
            for (field, bucket) in fields.iter_mut().enumerate() {
                if bucket.ids.is_empty() {
                    continue;
                }
                for consumer in &mut self.consumers {
                    consumer
                        .pending
                        .columns
                        .entry((cid, field))
                        .or_default()
                        .append(&bucket.ids, self.capacity);
                }
                bucket.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_pending_batches_retain_write_order_and_duplicate_writes_across_sends() {
        let mut tracking = Tracking::default();
        tracking.mark(1, 0, 5);
        assert!(tracking.columns.is_empty());
        let slow = tracking.subscribe(4);
        let fast = tracking.subscribe(4);
        tracking.mark(1, 0, 2);
        tracking.mark(1, 0, 2);
        tracking.mark(1, 0, 0);
        tracking.mark_mask(3);
        tracking.mark_mask(3);
        tracking.publish();
        let updates = std::mem::take(tracking.pending_mut(&fast).unwrap());
        assert_eq!(updates.columns[&(1, 0)].slice(), Some(&[2, 0][..]));
        assert_eq!(updates.masks.slice(), Some(&[3][..]));
        tracking.mark(1, 0, 0);
        tracking.publish();
        assert_eq!(
            tracking.pending_mut(&fast).unwrap().columns[&(1, 0)].slice(),
            Some(&[0][..])
        );
        assert_eq!(
            tracking.pending_mut(&slow).unwrap().columns[&(1, 0)].slice(),
            Some(&[2, 0, 0][..])
        );
        tracking.mark(1, 0, 0);
        tracking.mark(1, 0, 1);
        tracking.publish();
        assert_eq!(
            tracking.pending_mut(&slow).unwrap().columns[&(1, 0)].slice(),
            None
        );
        drop(slow);
        tracking.publish();
        assert_eq!(tracking.consumers.len(), 1);
    }
}
