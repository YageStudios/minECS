use crate::query::QueryDefinitions;
use crate::{Query, Result, Schema, SparseSet, Store, WorldTiming, system::Instance, wire};
use std::collections::HashSet;

/// Storage and mask location for one component in a particular world.
pub struct WorldComponent {
    /// Index of the mask row assigned by the current world layout.
    pub generation: usize,
    /// Single bit within that row. A generation uses 31 bits.
    pub bitflag: u32,
    /// World-local backing columns, also for slots without current membership.
    pub store: Store,
    pub(crate) queries: Vec<usize>,
}

/// Simulation state. Ids are local to a world. Component indices come from its frozen registry.
pub struct World {
    pub(crate) size: u32,
    pub(crate) capacity: u32,
    pub(crate) entity_cursor: u32,
    pub(crate) frame: f64,
    pub(crate) entities: SparseSet,
    pub(crate) removed: Vec<u32>,
    pub(crate) masks: Vec<Vec<u32>>,
    pub(crate) bitflag: u32,
    pub(crate) bit_table: Vec<[Option<usize>; 31]>,
    pub(crate) schemas: Vec<Schema>,
    pub(crate) components: Vec<Option<WorldComponent>>,
    pub(crate) order: Vec<usize>,
    pub(crate) definitions: QueryDefinitions,
    pub(crate) queries: Vec<Query>,
    pub(crate) dirty: Vec<usize>,
    pub(crate) membership_epoch: u64,
    pub(crate) cleanup_queries: Vec<usize>,
    pub(crate) stale: Option<HashSet<u32>>,
    pub(crate) systems: Vec<Instance>,
    pub(crate) drawing: bool,
    pub(crate) draw_result: Vec<u32>,
    pub(crate) timing: Option<WorldTiming>,
    pub(crate) tracking: wire::Tracking,
    pub(crate) received: Option<wire::Received>,
    pub(crate) worker_events: Option<Vec<(String, u32)>>,
    pub(crate) clock: Option<fn() -> f64>,
}

impl World {
    pub(crate) fn empty(size: u32, schemas: Vec<Schema>, definitions: QueryDefinitions) -> Self {
        Self {
            size,
            capacity: size,
            entity_cursor: 0,
            frame: 0.0,
            entities: SparseSet::new(size as usize),
            removed: Vec::new(),
            masks: vec![vec![0; size as usize]],
            bitflag: 1,
            bit_table: Vec::new(),
            components: (0..schemas.len()).map(|_| None).collect(),
            schemas,
            order: Vec::new(),
            definitions,
            queries: Vec::new(),
            dirty: Vec::new(),
            membership_epoch: 0,
            cleanup_queries: Vec::new(),
            stale: Some(HashSet::new()),
            systems: Vec::new(),
            drawing: false,
            draw_result: Vec::new(),
            timing: None,
            tracking: wire::Tracking::default(),
            received: None,
            worker_events: None,
            clock: None,
        }
    }

    /// Current entity limit. Loading a smaller world can reduce this.
    pub fn size(&self) -> u32 {
        self.size
    }
    /// Creation-time storage limit, retained across loads.
    pub fn capacity(&self) -> u32 {
        self.capacity
    }
    /// First id that has never been allocated in the current world state.
    pub fn entity_cursor(&self) -> u32 {
        self.entity_cursor
    }
    /// Simulation step count, with JS number precision. Draw passes leave
    /// this unchanged. Binary snapshots convert it to an unsigned 32-bit integer.
    pub fn frame(&self) -> f64 {
        self.frame
    }
    /// Replace the simulation count, for example when restoring an external replay.
    pub fn set_frame(&mut self, frame: f64) {
        self.frame = frame;
    }
    /// Next local mask bit. The next generation starts again at one.
    pub fn bitflag(&self) -> u32 {
        self.bitflag
    }
    /// Live entity ids in sparse-set iteration order.
    pub fn entities(&self) -> &[u32] {
        &self.entities.dense
    }
    /// Free ids in removal order. Recycling uses the last entry first.
    pub fn removed(&self) -> &[u32] {
        &self.removed
    }
    /// Per-generation rows indexed by entity id. Disabled membership bits are cleared.
    pub fn entity_masks(&self) -> &[Vec<u32>] {
        &self.masks
    }
    /// Reorder live entity iteration and fix the associated sparse indices.
    pub fn sort_entities(&mut self, compare: impl FnMut(u32, u32) -> std::cmp::Ordering) {
        self.entities.sort_by(compare);
    }
    /// Check liveness independently of component or query membership.
    pub fn entity_exists(&self, eid: u32) -> bool {
        self.entities.has(eid)
    }

    /// Allocate the next id or pop a recycled one when the reuse threshold is exceeded.
    pub fn add_entity(&mut self) -> Result<u32> {
        let threshold = (self.size as usize + 50) / 100;
        let eid = if !self.removed.is_empty()
            && (self.removed.len() > threshold || self.entity_cursor >= self.size)
        {
            self.removed.pop().unwrap()
        } else {
            if self.entity_cursor >= self.size {
                return Err("minECS - max entities reached".into());
            }
            self.entity_cursor += 1;
            self.entity_cursor - 1
        };
        self.entities.add(eid);
        Ok(eid)
    }

    pub(crate) fn require_entity(&self, eid: u32) -> Result<()> {
        if !self.entity_exists(eid) {
            return Err("minECS - entity does not exist in the world.".into());
        }
        Ok(())
    }

    // A restored JSON layout with exactly 31 bits can assign an existing
    // bit to a late registration. Entity removal uses its most recent owner.
    pub(crate) fn index_component_bit(&mut self, cid: usize) {
        let (generation, bit) = self.component_layout(cid);
        if self.bit_table.len() <= generation {
            self.bit_table.resize(generation + 1, [None; 31]);
        }
        self.bit_table[generation][bit.trailing_zeros() as usize] = Some(cid);
    }

    fn find_stale(&self) -> HashSet<u32> {
        let mut stale = HashSet::new();
        for q in &self.queries {
            for &eid in &q.members.dense {
                if eid != u32::MAX && !q.matches(&self.masks, eid) && !q.to_remove.has(eid) {
                    stale.insert(eid);
                }
            }
        }
        stale
    }

    /// Cleanup runs while components are still accessible. Hooks can recursively
    /// remove an entity or join another query, so re-check before releasing the id.
    pub fn remove_entity(&mut self, eid: u32) -> Result<()> {
        if !self.entity_exists(eid) {
            return Ok(());
        }
        // A recursive hook gets its own empty buffer while this one is in use.
        let mut cleanup = std::mem::take(&mut self.cleanup_queries);
        loop {
            for (masks, table) in self.masks.iter().zip(&self.bit_table) {
                let mut active = masks[eid as usize];
                while active != 0 {
                    let bit = active.trailing_zeros() as usize;
                    active &= active - 1;
                    let Some(&Some(cid)) = table.get(bit) else {
                        continue;
                    };
                    let c = self.components[cid].as_ref().unwrap();
                    for &index in &c.queries {
                        self.queries[index].defer_removal(
                            index,
                            eid,
                            &mut self.dirty,
                            &mut cleanup,
                        );
                    }
                }
            }
            // On the first removal after a load, only membership still
            // unresolved by active bits counts as disabled in TypeScript.
            if self.stale.is_none() {
                self.stale = Some(self.find_stale());
            }
            if self.stale.as_ref().is_some_and(|ids| ids.contains(&eid)) {
                for (index, q) in self.queries.iter_mut().enumerate() {
                    q.defer_removal(index, eid, &mut self.dirty, &mut cleanup);
                }
            }
            if cleanup.is_empty() {
                break;
            }
            // Hooks run by reverse creation order, independent of bit order.
            cleanup.sort_unstable();
            let epoch = self.membership_epoch;
            while let Some(index) = cleanup.pop() {
                self.hooks(index, eid, false)?;
            }
            if !self.entity_exists(eid) {
                self.cleanup_queries = cleanup;
                return Ok(());
            }
            // Materializing a lazy query alone does not trigger another pass.
            if epoch == self.membership_epoch {
                break;
            }
        }
        self.cleanup_queries = cleanup;
        self.entities.remove(eid);
        self.removed.push(eid);
        for masks in &mut self.masks {
            masks[eid as usize] = 0;
        }
        self.tracking.mark_mask(eid);
        if let Some(ids) = &mut self.stale {
            ids.remove(&eid);
        }
        Ok(())
    }

    /// Consumes the world. Like deleteWorld this does not invoke destroy hooks.
    pub fn delete_world(self) {}
}
