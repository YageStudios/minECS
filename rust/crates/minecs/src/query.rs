use crate::registry::{compare_names, query_key};
use crate::{Result, SparseSet, World};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// A resolved query. Members include any pending removals until the next commit.
#[derive(Debug, Default)]
pub struct Query {
    pub name: String,
    pub query_key: String,
    pub members: SparseSet,
    pub to_remove: SparseSet,
    pub dirty: bool,
    pub masks: BTreeMap<usize, u32>,
    pub generations: Vec<usize>,
    pub(crate) systems: Vec<usize>,
}

impl Query {
    pub(crate) fn matches(&self, masks: &[Vec<u32>], eid: u32) -> bool {
        self.generations.iter().all(|generation| {
            let needed = self.masks.get(generation).copied().unwrap_or(0);
            needed == 0
                || masks
                    .get(*generation)
                    .and_then(|m| m.get(eid as usize))
                    .is_some_and(|mask| mask & needed == needed)
        })
    }

    pub fn peek(&self) -> Vec<u32> {
        if !self.dirty {
            return self.members.dense.clone();
        }
        let mut set = self.members.clone();
        for &id in self.to_remove.dense.iter().rev() {
            set.remove(id);
        }
        set.dense
    }

    pub fn peek_has(&self, eid: u32) -> bool {
        self.members.has(eid) && !(self.dirty && self.to_remove.has(eid))
    }

    pub(crate) fn commit(&mut self) {
        while let Some(&eid) = self.to_remove.dense.last() {
            if !self.to_remove.remove(eid) {
                self.to_remove.dense.pop();
            }
            self.members.remove(eid);
        }
        self.dirty = false;
    }
}

/// A reusable query definition. Resolving it against a different world does not
/// reuse membership or bit assignments.
#[derive(Clone, Debug)]
pub struct QueryInstance {
    components: Vec<usize>,
    key: String,
}

impl QueryInstance {
    pub fn execute<'a>(&self, world: &'a mut World) -> Result<&'a [u32]> {
        world.execute_query(&self.components, &self.key)
    }
    pub fn peek(&self, world: &World) -> Result<Vec<u32>> {
        world.peek_key(&self.components, &self.key)
    }
    pub fn has(&self, world: &World, eid: u32) -> bool {
        world.has_key(&self.components, &self.key, eid)
    }
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl World {
    pub fn queries(&self) -> &[Query] {
        &self.queries
    }

    pub fn define_query(&self, components: &[usize]) -> Result<QueryInstance> {
        Ok(QueryInstance {
            components: components.to_vec(),
            key: self.key_for(components)?,
        })
    }

    fn key_for(&self, components: &[usize]) -> Result<String> {
        let names = components
            .iter()
            .map(|&cid| {
                self.schemas
                    .get(cid)
                    .map(|s| s.name.as_str())
                    .ok_or_else(|| format!("minECS - unknown component index {cid}"))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(query_key(names))
    }

    pub(crate) fn resolve_masks(&self, components: &[usize], key: &str) -> Result<Query> {
        let mut q = Query {
            name: key.into(),
            query_key: key.into(),
            ..Query::default()
        };
        for &cid in components {
            let c = self.components[cid].as_ref().ok_or_else(|| {
                format!(
                    "minECS - query {key} uses component {}, which is not registered in this world",
                    self.schemas[cid].name
                )
            })?;
            if !q.masks.contains_key(&c.generation) {
                q.generations.push(c.generation);
            }
            *q.masks.entry(c.generation).or_default() |= c.bitflag;
        }
        Ok(q)
    }

    pub(crate) fn ensure_query(&mut self, components: &[usize], key: &str) -> Result<usize> {
        if let Some(index) = self.queries.iter().position(|q| q.name == key) {
            return Ok(index);
        }
        let mut q = self.resolve_masks(components, key)?;
        for eid in 0..self.entity_cursor {
            if self.entities.has(eid) && q.matches(&self.masks, eid) {
                q.members.add(eid);
            }
        }
        let index = self.queries.len();
        self.queries.push(q);
        for &cid in components {
            self.components[cid].as_mut().unwrap().queries.push(index);
        }
        Ok(index)
    }

    pub(crate) fn sort_component_queries(&mut self) {
        for c in self.components.iter_mut().flatten() {
            c.queries.sort_by(|&a, &b| {
                let a = &self.queries[a].query_key;
                let b = &self.queries[b].query_key;
                a.split('|')
                    .count()
                    .cmp(&b.split('|').count())
                    .then_with(|| compare_names(a, b))
            });
        }
    }

    fn peek_key(&self, cids: &[usize], key: &str) -> Result<Vec<u32>> {
        if let Some(q) = self.queries.iter().find(|q| q.name == key) {
            return Ok(q.peek());
        }
        let q = self.resolve_masks(cids, key)?;
        Ok((0..self.entity_cursor)
            .filter(|&eid| self.entities.has(eid) && q.matches(&self.masks, eid))
            .collect())
    }
    pub fn peek(&self, cids: &[usize]) -> Result<Vec<u32>> {
        self.peek_key(cids, &self.key_for(cids)?)
    }

    fn has_key(&self, cids: &[usize], key: &str, eid: u32) -> bool {
        if let Some(q) = self.queries.iter().find(|q| q.name == key) {
            return if self.drawing {
                q.peek_has(eid)
            } else {
                q.members.has(eid)
            };
        }
        self.drawing
            && self.entity_exists(eid)
            && self
                .resolve_masks(cids, key)
                .is_ok_and(|q| q.matches(&self.masks, eid))
    }
    pub fn query_has(&self, cids: &[usize], eid: u32) -> bool {
        self.key_for(cids)
            .is_ok_and(|key| self.has_key(cids, &key, eid))
    }

    fn execute_query(&mut self, cids: &[usize], key: &str) -> Result<&[u32]> {
        if self.drawing {
            self.draw_result = self.peek_key(cids, key)?;
            return Ok(&self.draw_result);
        }
        let index = self.ensure_query(cids, key)?;
        self.commit_removals();
        Ok(&self.queries[index].members.dense)
    }
    pub fn query(&mut self, cids: &[usize]) -> Result<&[u32]> {
        self.execute_query(cids, &self.key_for(cids)?)
    }

    pub fn sort_query(
        &mut self,
        cids: &[usize],
        mut compare: impl FnMut(u32, u32) -> Ordering,
    ) -> Result<()> {
        if self.drawing {
            self.draw_result = self.peek(cids)?;
            self.draw_result.sort_by(|a, b| compare(*a, *b));
        } else {
            let index = self.ensure_query(cids, &self.key_for(cids)?)?;
            self.commit_removals();
            self.queries[index].members.sort_by(compare);
        }
        Ok(())
    }

    pub fn commit_removals(&mut self) {
        for index in self.dirty.drain(..) {
            self.queries[index].commit();
        }
    }

    pub(crate) fn defer_removal(&mut self, index: usize, eid: u32) -> bool {
        let q = &mut self.queries[index];
        if !q.members.has(eid) || !q.to_remove.add(eid) {
            return false;
        }
        if !q.dirty {
            self.dirty.push(index);
            q.dirty = true;
        }
        true
    }

    pub(crate) fn update_queries(&mut self, cid: usize, eid: u32) -> Result<()> {
        let mut cleanup = Vec::new();
        let mut at = 0;
        while let Some(&index) = self.components[cid].as_ref().unwrap().queries.get(at) {
            at += 1;
            // Re-evaluate after every init. Its callback can change any mask.
            let q = &mut self.queries[index];
            q.to_remove.remove(eid);
            if q.matches(&self.masks, eid) {
                if q.members.add(eid) {
                    self.hooks(index, eid, true)?;
                }
            } else if self.defer_removal(index, eid) && !self.queries[index].systems.is_empty() {
                cleanup.push(index);
            }
        }
        for index in cleanup.into_iter().rev() {
            self.hooks(index, eid, false)?;
        }
        Ok(())
    }

    /// Live query iteration follows the reference's index loop. New entries can
    /// be visited this pass. Merely scheduling a removal leaves an entry visible.
    pub fn for_each(
        &mut self,
        index: usize,
        mut run: impl FnMut(&mut Self, u32) -> Result<()>,
    ) -> Result<()> {
        if index >= self.queries.len() {
            return Err("minECS - invalid query".into());
        }
        if self.drawing && self.queries[index].dirty {
            for eid in self.queries[index].peek() {
                run(self, eid)?;
            }
            return Ok(());
        }
        if !self.drawing {
            self.commit_removals();
        }
        let mut at = 0;
        while let Some(&eid) = self
            .queries
            .get(index)
            .and_then(|q| q.members.dense.get(at))
        {
            run(self, eid)?;
            at += 1;
        }
        Ok(())
    }
}
