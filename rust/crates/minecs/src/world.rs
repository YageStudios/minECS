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
    pub(crate) frame: u64,
    pub(crate) entities: SparseSet,
    pub(crate) removed: Vec<u32>,
    pub(crate) masks: Vec<Vec<u32>>,
    pub(crate) bitflag: u32,
    pub(crate) schemas: Vec<Schema>,
    pub(crate) components: Vec<Option<WorldComponent>>,
    pub(crate) order: Vec<usize>,
    pub(crate) definitions: QueryDefinitions,
    pub(crate) queries: Vec<Query>,
    pub(crate) dirty: Vec<usize>,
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
            frame: 0,
            entities: SparseSet::new(size as usize),
            removed: Vec::new(),
            masks: vec![vec![0; size as usize]],
            bitflag: 1,
            components: (0..schemas.len()).map(|_| None).collect(),
            schemas,
            order: Vec::new(),
            definitions,
            queries: Vec::new(),
            dirty: Vec::new(),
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
    /// Simulation step count. Draw passes leave this unchanged.
    pub fn frame(&self) -> u64 {
        self.frame
    }
    /// Replace the simulation count, for example when restoring an external replay.
    pub fn set_frame(&mut self, frame: u64) {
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

    // After loading a packet, TypeScript discovers disabled membership at
    // the first removal. The first pass has already detached queries reached
    // through any active bit of this id, so those do not make it stale.
    fn find_stale(&self, removing: u32) -> HashSet<u32> {
        let mut stale = HashSet::new();
        for q in &self.queries {
            for &eid in &q.members.dense {
                if eid == u32::MAX || q.matches(&self.masks, eid) || q.to_remove.has(eid) {
                    continue;
                }
                if eid == removing
                    && q.masks.iter().any(|(&generation, &bits)| {
                        self.masks
                            .get(generation)
                            .is_some_and(|row| row[eid as usize] & bits != 0)
                    })
                {
                    continue;
                }
                stale.insert(eid);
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
        loop {
            let mut cleanup = Vec::new();
            if self.stale.is_none() {
                self.stale = Some(self.find_stale(eid));
            }
            let stale = self.stale.as_ref().is_some_and(|ids| ids.contains(&eid));
            for index in 0..self.queries.len() {
                let q = &self.queries[index];
                // Empty queries never receive component notifications.
                if !stale && q.generations.is_empty() {
                    continue;
                }
                if self.defer_removal(index, eid) && !self.queries[index].systems.is_empty() {
                    cleanup.push(index);
                }
            }
            if cleanup.is_empty() {
                break;
            }
            for index in cleanup.into_iter().rev() {
                self.hooks(index, eid, false)?;
            }
            if !self.entity_exists(eid) {
                return Ok(());
            }
        }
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
