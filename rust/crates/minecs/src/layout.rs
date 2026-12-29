//! Common layout restoration for JSON, full binary payloads and delta patches.
use crate::{Query, Result, World};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Default, Debug)]
pub(crate) struct LayoutEntry {
    pub name: String,
    pub generation: usize,
    pub bitflag: u32,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct QueryData {
    pub name: String,
    pub query_key: String,
    pub dense: Vec<u32>,
    pub to_remove_dense: Vec<u32>,
    pub generations: Vec<usize>,
    pub masks: BTreeMap<usize, u32>,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Header {
    pub dense: Vec<u32>,
    pub removed: Vec<u32>,
    pub entity_cursor: u32,
    pub size: u32,
    pub frame: f64,
    pub bitflag: u32,
    pub layout: Vec<LayoutEntry>,
    pub queries: Vec<QueryData>,
    pub dirty: Vec<String>,
}

impl World {
    pub(crate) fn header(&self) -> Header {
        Header {
            dense: self.entities.dense.clone(),
            removed: self.removed.clone(),
            entity_cursor: self.entity_cursor,
            size: self.size,
            frame: self.frame,
            bitflag: self.bitflag,
            layout: self
                .order
                .iter()
                .map(|&cid| {
                    let (generation, bitflag) = self.component_layout(cid);
                    LayoutEntry {
                        name: self.schemas[cid].name.clone(),
                        generation,
                        bitflag,
                    }
                })
                .collect(),
            queries: self
                .queries
                .iter()
                .map(|q| QueryData {
                    name: q.name.clone(),
                    query_key: q.query_key.clone(),
                    dense: q.members.dense.clone(),
                    to_remove_dense: q.to_remove.dense.clone(),
                    generations: q.generations.clone(),
                    masks: q.masks.clone(),
                })
                .collect(),
            dirty: self
                .queries
                .iter()
                .filter(|q| q.dirty)
                .map(|q| q.name.clone())
                .collect(),
        }
    }

    pub(crate) fn assert_fits(&self, size: u32) -> Result<()> {
        if self.capacity < size {
            return Err(format!(
                "minECS - the payload is for a world of size {size} but this world was created with size {}; create the target with createWorld({size}) or call deserializeWorld without a world",
                self.capacity
            ));
        }
        Ok(())
    }

    pub(crate) fn clear_entities(&mut self) {
        self.entities.reset(&[]);
        self.removed.clear();
        self.entity_cursor = 0;
        for masks in &mut self.masks {
            masks.fill(0);
        }
        for c in self.components.iter_mut().flatten() {
            c.store.reset();
        }
        for q in &mut self.queries {
            q.members.reset(&[]);
            q.to_remove.reset(&[]);
            q.dirty = false;
        }
        self.dirty.clear();
        self.stale = None;
        self.received = None;
        self.tracking.resync();
    }

    pub(crate) fn apply_header(&mut self, h: &Header, delta: bool) -> Result<()> {
        self.assert_fits(h.size)?;
        let valid_bit = |bit: u32| bit.is_power_of_two() && bit < 1 << 31;
        if !valid_bit(h.bitflag)
            || h.entity_cursor > h.size
            || h.dense.iter().chain(&h.removed).any(|&eid| eid >= h.size)
        {
            return Err("minECS - invalid world header".into());
        }
        let mut order = Vec::with_capacity(self.order.len());
        let mut present = HashSet::new();
        let mut generation = 0;
        for entry in &h.layout {
            let cid = self.component_id(&entry.name)?;
            if !self.is_component_registered(cid) {
                return Err(format!(
                    "minECS - component {} is not registered in this world",
                    entry.name
                ));
            }
            // Allow legacy layouts with gaps but bound allocations by local schema count.
            if !present.insert(cid)
                || entry.generation > self.order.len().max(2)
                || !valid_bit(entry.bitflag)
            {
                return Err("minECS - invalid component layout".into());
            }
            order.push(cid);
            generation = generation.max(entry.generation);
        }
        if self.worker_events.is_some()
            && (order.len() != self.order.len()
                || order.iter().zip(&h.layout).any(|(&cid, entry)| {
                    self.component_layout(cid) != (entry.generation, entry.bitflag)
                }))
        {
            return Err(
                "minECS - a world with a worker can only load worlds with the same components"
                    .into(),
            );
        }
        let mut names = HashSet::new();
        for q in &h.queries {
            if !names.insert(&q.name)
                || q.dense
                    .iter()
                    .chain(&q.to_remove_dense)
                    .any(|&id| id >= h.size && id != u32::MAX)
            {
                return Err("minECS - invalid query header".into());
            }
        }
        self.size = h.size;
        self.frame = h.frame;
        self.bitflag = h.bitflag;
        self.entity_cursor = h.entity_cursor;
        self.removed.clone_from(&h.removed);
        self.stale = None;
        if delta {
            self.entities.sync(&h.dense);
        } else {
            self.entities.reset(&h.dense);
        }
        for (entry, &cid) in h.layout.iter().zip(&order) {
            let c = self.components[cid].as_mut().unwrap();
            c.generation = entry.generation;
            c.bitflag = entry.bitflag;
        }
        // Extra local components follow the sender's columns and must never
        // collide with the bits used by the payload.
        if !h.layout.is_empty() && h.bitflag == 1 {
            generation += 1;
        }
        for &cid in &self.order {
            if present.contains(&cid) {
                continue;
            }
            let c = self.components[cid].as_mut().unwrap();
            c.generation = generation;
            c.bitflag = self.bitflag;
            self.bitflag *= 2;
            if self.bitflag >= 1 << 31 {
                generation += 1;
                self.bitflag = 1;
            }
            order.push(cid);
        }
        self.bit_table.clear();
        for &cid in &order {
            self.index_component_bit(cid);
        }
        self.order = order;
        if !delta {
            for c in self.components.iter_mut().flatten() {
                c.store.reset();
            }
            self.masks.clear();
        }
        let max = self
            .components
            .iter()
            .flatten()
            .map(|c| c.generation)
            .max()
            .unwrap_or(0);
        if self.masks.len() <= max {
            self.masks.resize_with(max + 1, Vec::new);
        }
        for row in &mut self.masks {
            if row.len() < h.size as usize {
                row.resize(h.size as usize, 0);
            }
        }
        Ok(())
    }

    pub(crate) fn restore_queries(&mut self, h: &Header, delta: bool) -> bool {
        let rebuild = !self
            .queries
            .iter()
            .map(|q| &q.name)
            .eq(h.queries.iter().map(|q| &q.name));
        let mut previous = std::mem::take(&mut self.queries);
        self.dirty.clear();
        for data in &h.queries {
            let mut q = previous
                .iter()
                .position(|q| q.name == data.name)
                .map(|index| previous.remove(index))
                .unwrap_or_else(|| Query {
                    name: data.name.clone(),
                    ..Default::default()
                });
            q.query_key.clone_from(&data.query_key);
            q.masks.clone_from(&data.masks);
            q.generations.clone_from(&data.generations);
            if let Some(events) = self.worker_events.as_mut() {
                if q.systems.iter().any(|&i| self.systems[i].descriptor.draw) {
                    for (members, ids) in [
                        (&q.members, &data.dense),
                        (&q.to_remove, &data.to_remove_dense),
                    ] {
                        for &eid in ids {
                            if !delta || !members.has(eid) {
                                events.push((q.name.clone(), eid));
                            }
                        }
                    }
                }
            }
            if delta {
                q.members.sync(&data.dense);
                q.to_remove.sync(&data.to_remove_dense);
            } else {
                q.members.reset(&data.dense);
                q.to_remove.reset(&data.to_remove_dense);
            }
            q.dirty = h.dirty.contains(&data.name);
            if q.dirty {
                self.dirty.push(self.queries.len());
            }
            self.queries.push(q);
        }
        // Only local system bindings survive omission from a payload.
        for mut q in previous {
            if !q.systems.is_empty() {
                q.dirty = false;
                self.queries.push(q);
            }
        }
        for (index, q) in self.queries.iter().enumerate() {
            for &id in &q.systems {
                self.systems[id].query = index;
            }
        }
        rebuild
    }

    pub(crate) fn rebuild_query_links(&mut self) -> Result<()> {
        for c in self.components.iter_mut().flatten() {
            c.queries.clear();
        }
        // Lazily created queries come after the sorted system queries.
        for bound in [true, false] {
            for (index, q) in self.queries.iter().enumerate() {
                if q.systems.is_empty() == bound {
                    continue;
                }
                for name in q.query_key.split('|') {
                    // The reference also splits an empty query key. A new
                    // binding for it fails after the entity data was restored.
                    let component = self
                        .component_id(name)
                        .ok()
                        .and_then(|cid| self.components[cid].as_mut())
                        .ok_or("Cannot read properties of undefined (reading 'queries')")?;
                    component.queries.push(index);
                }
            }
            if bound {
                self.sort_component_queries();
            }
        }
        Ok(())
    }

    pub(crate) fn recompute_unseen_queries(&mut self, h: &Header) {
        for i in h.queries.len()..self.queries.len() {
            let q = &self.queries[i];
            let ids = q
                .query_key
                .split('|')
                .filter_map(|name| self.component_id(name).ok())
                .filter(|&cid| self.is_component_registered(cid))
                .collect::<Vec<_>>();
            let masks = self
                .resolve_masks(&ids, &q.query_key)
                .expect("registered components");
            let q = &mut self.queries[i];
            q.masks = masks.masks;
            q.generations = masks.generations;
            q.members.reset(&[]);
            q.to_remove.reset(&[]);
            for &eid in &self.entities.dense {
                if q.matches(&self.masks, eid) {
                    q.members.add(eid);
                }
            }
        }
    }
}
