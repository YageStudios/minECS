use crate::Value;

// A large page wastes space when only every thousandth id is used. Small
// pages fit those workloads without a separate allocation per name.
const PAGE: usize = 16;

/// Page numbers start at one, leaving zero to represent a whole page of undefined.
#[derive(Clone, Debug)]
pub(super) struct DynamicSlots {
    capacity: usize,
    index: Vec<u32>,
    pages: Vec<[Value; PAGE]>,
    // Accessors can assign beyond capacity. A stray id must never allocate
    // the intervening slots or the corresponding page index.
    extra: Vec<(u32, Value)>,
}

impl DynamicSlots {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            index: vec![0; capacity.div_ceil(PAGE)],
            pages: Vec::new(),
            extra: Vec::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    #[inline]
    pub fn get(&self, eid: u32) -> Option<&Value> {
        let i = eid as usize;
        if i >= self.capacity {
            return self.extra.iter().find(|(id, _)| *id == eid).map(|(_, v)| v);
        }
        let page = self.index[i / PAGE];
        Some(if page == 0 {
            &Value::Undefined
        } else {
            &self.pages[page as usize - 1][i % PAGE]
        })
    }

    pub fn put(&mut self, eid: u32, value: Value) {
        let i = eid as usize;
        if i >= self.capacity {
            if let Some((_, v)) = self.extra.iter_mut().find(|(id, _)| *id == eid) {
                *v = value;
            } else {
                self.extra.push((eid, value));
            }
            return;
        }
        let page = &mut self.index[i / PAGE];
        if *page == 0 {
            if matches!(value, Value::Undefined) {
                return;
            }
            self.pages.push([const { Value::Undefined }; PAGE]);
            // At most one page per group of 16 u32 ids, so this always fits.
            *page = self.pages.len() as u32;
        }
        self.pages[*page as usize - 1][i % PAGE] = value;
    }

    pub fn reset_for(&mut self, eid: u32) {
        if eid as usize >= self.capacity {
            self.extra.retain(|(id, _)| *id != eid);
        } else {
            self.put(eid, Value::Undefined);
        }
    }

    pub fn reset_indices(&mut self) {
        self.index.fill(0);
        self.pages.clear();
        self.discard_overflow_indices();
    }

    pub fn discard_overflow_indices(&mut self) {
        // JavaScript array indices end at 2^32 - 2. The last u32 is an
        // ordinary property unaffected by Array.fill or setting length.
        self.extra.retain(|(id, _)| *id == u32::MAX);
    }

    pub fn resize(&mut self, capacity: usize) {
        self.index.resize(capacity.div_ceil(PAGE), 0);
        self.capacity = capacity;
        // Only growth is allowed by Store::resize. Keep still-distant
        // properties out of the table, even if the final page has space.
        let mut extra = std::mem::take(&mut self.extra);
        extra.retain_mut(|(eid, value)| {
            if *eid as usize >= capacity {
                return true;
            }
            self.put(*eid, std::mem::take(value));
            false
        });
        self.extra = extra;
    }
}
