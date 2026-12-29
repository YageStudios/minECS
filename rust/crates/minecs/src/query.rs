use crate::registry::{compare_names, query_key};
use crate::{Result, SparseSet, World};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

/// A resolved query. Members include any pending removals until the next commit.
#[derive(Debug, Default)]
pub struct Query {
    /// Lookup name in the world's serialized query map.
    pub name: String,
    /// Sorted component names joined by a vertical bar.
    pub query_key: String,
    /// Live iteration order, including pending exits.
    pub members: SparseSet,
    /// Deferred removals in request order. Commits consume this list in reverse.
    pub to_remove: SparseSet,
    /// Whether this query is scheduled for the next global commit.
    pub dirty: bool,
    /// Required bits for each referenced entity-mask generation.
    pub masks: BTreeMap<usize, u32>,
    /// First encounter order, which is observable in serialized bytes.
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

    /// Return the post-commit order without modifying either sparse set.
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

    /// Test logical membership after pending removals without committing them.
    pub fn peek_has(&self, eid: u32) -> bool {
        self.members.has(eid) && !(self.dirty && self.to_remove.has(eid))
    }

    pub(crate) fn defer_removal(
        &mut self,
        index: usize,
        eid: u32,
        dirty: &mut Vec<usize>,
        cleanup: &mut Vec<usize>,
    ) {
        if !self.members.has(eid) || !self.to_remove.add(eid) {
            return;
        }
        if !self.dirty {
            dirty.push(index);
            self.dirty = true;
        }
        if !self.systems.is_empty() {
            cleanup.push(index);
        }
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

/// The reference memoizes defineQuery by sorted key. The first argument
/// order determines generation order even in a different world. Only
/// definitions are shared, never the sets, masks or pending removals.
#[derive(Clone, Default)]
pub(crate) struct QueryDefinitions(Rc<RefCell<BTreeMap<String, QueryInstance>>>);

impl QueryDefinitions {
    pub(crate) fn define(&self, names: &[&str]) -> QueryInstance {
        let key = query_key(names.to_vec());
        self.0
            .borrow_mut()
            .entry(key)
            .or_insert_with_key(|key| {
                QueryInstance(Rc::new(Definition {
                    names: names.iter().map(|s| (*s).to_owned()).collect(),
                    key: key.clone(),
                }))
            })
            .clone()
    }
}

#[derive(Debug)]
struct Definition {
    names: Vec<String>,
    key: String,
}

/// A reusable definition. Resolving it against another world does not
/// reuse membership or bit assignments.
#[derive(Clone, Debug)]
pub struct QueryInstance(Rc<Definition>);

impl QueryInstance {
    /// The registry cache key, independent of the original argument order.
    pub fn key(&self) -> &str {
        &self.0.key
    }

    fn ids(&self, world: &World) -> Result<Vec<usize>> {
        self.0
            .names
            .iter()
            .map(|name| world.component_id(name))
            .collect()
    }

    /// Create membership on first use and commit all pending exits, except during draw.
    pub fn execute<'a>(&self, world: &'a mut World) -> Result<&'a [u32]> {
        if world.drawing {
            world.draw_result = self.peek(world)?;
            return Ok(&world.draw_result);
        }
        let index = world.ensure_query(self)?;
        world.commit_removals();
        Ok(&world.queries[index].members.dense)
    }

    /// Iterate with mutable access to the world. The simulation follows
    /// changes to the live list, while draw queries operate on a copy.
    pub fn for_each(
        &self,
        world: &mut World,
        mut run: impl FnMut(&mut World, u32) -> Result<()>,
    ) -> Result<()> {
        if world.drawing {
            for eid in self.peek(world)? {
                run(world, eid)?;
            }
            return Ok(());
        }
        let index = world.ensure_query(self)?;
        world.for_each(index, run)
    }

    /// Compute logical results without creating membership or modifying the simulation.
    pub fn peek(&self, world: &World) -> Result<Vec<u32>> {
        if let Some(q) = world.queries.iter().find(|q| q.name == self.key()) {
            return Ok(q.peek());
        }
        let q = world.resolve_masks(&self.ids(world)?, self.key())?;
        Ok((0..world.entity_cursor)
            .filter(|&eid| world.entities.has(eid) && q.matches(&world.masks, eid))
            .collect())
    }

    /// Check existing membership, returning false for an unavailable component.
    /// Use [Self::try_has] to propagate a draw-time mask resolution error.
    #[inline]
    pub fn has(&self, world: &World, eid: u32) -> bool {
        self.try_has(world, eid).unwrap_or(false)
    }

    /// Match the TypeScript membership lookup, including pending exits during
    /// simulation. A draw can resolve an unmaterialized query for a live id.
    #[inline]
    pub fn try_has(&self, world: &World, eid: u32) -> Result<bool> {
        if let Some(q) = world.queries.iter().find(|q| q.name == self.key()) {
            return Ok(if world.drawing {
                q.peek_has(eid)
            } else {
                q.members.has(eid)
            });
        }
        if !world.drawing || !world.entity_exists(eid) {
            return Ok(false);
        }
        self.draw_has(world, eid)
    }

    // Keep fallible mask resolution off the materialized membership path.
    fn draw_has(&self, world: &World, eid: u32) -> Result<bool> {
        let q = world.resolve_masks(&self.ids(world)?, self.key())?;
        Ok(q.matches(&world.masks, eid))
    }
}

impl World {
    /// All materialized queries in hook and serialization order.
    pub fn queries(&self) -> &[Query] {
        &self.queries
    }

    /// Resolve the registry's canonical definition without populating a membership set.
    pub fn define_query(&self, components: &[usize]) -> Result<QueryInstance> {
        let names = components
            .iter()
            .map(|&cid| {
                self.schemas
                    .get(cid)
                    .map(|s| s.name.as_str())
                    .ok_or_else(|| format!("minECS - unknown component index {cid}"))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(self.definitions.define(&names))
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

    pub(crate) fn ensure_query(&mut self, definition: &QueryInstance) -> Result<usize> {
        let key = definition.key();
        if let Some(index) = self.queries.iter().position(|q| q.name == key) {
            return Ok(index);
        }
        let components = definition.ids(self)?;
        let mut q = self.resolve_masks(&components, key)?;
        for eid in 0..self.entity_cursor {
            if self.entities.has(eid) && q.matches(&self.masks, eid) {
                q.members.add(eid);
            }
        }
        let index = self.queries.len();
        self.queries.push(q);
        for cid in components {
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

    /// Like `define_query(cids)?.peek(self)`. Does not commit removals.
    pub fn peek(&self, cids: &[usize]) -> Result<Vec<u32>> {
        self.define_query(cids)?.peek(self)
    }

    /// Test existing membership. Returns false for an unknown component id.
    pub fn query_has(&self, cids: &[usize], eid: u32) -> bool {
        self.define_query(cids)
            .is_ok_and(|query| query.has(self, eid))
    }

    /// Execute a definition by component ids. Retain a QueryInstance for repeated calls.
    pub fn query(&mut self, cids: &[usize]) -> Result<&[u32]> {
        self.define_query(cids)?.execute(self)
    }

    /// Sort the dense list and rebuild its sparse index. Draws sort only their copy.
    pub fn sort_query(
        &mut self,
        cids: &[usize],
        mut compare: impl FnMut(u32, u32) -> Ordering,
    ) -> Result<()> {
        if self.drawing {
            self.draw_result = self.peek(cids)?;
            self.draw_result.sort_by(|a, b| compare(*a, *b));
        } else {
            let index = self.ensure_query(&self.define_query(cids)?)?;
            self.commit_removals();
            self.queries[index].members.sort_by(compare);
        }
        Ok(())
    }

    /// Apply every pending query exit, swapping in the last dense id at each removal.
    pub fn commit_removals(&mut self) {
        for index in self.dirty.drain(..) {
            self.queries[index].commit();
        }
    }

    pub(crate) fn update_queries(&mut self, cid: usize, eid: u32) -> Result<()> {
        let mut cleanup = std::mem::take(&mut self.cleanup_queries);
        let mut at = 0;
        while let Some(&index) = self.components[cid].as_ref().unwrap().queries.get(at) {
            at += 1;
            // Re-evaluate after every init. Its callback can change any mask.
            let q = &mut self.queries[index];
            q.to_remove.remove(eid);
            if q.matches(&self.masks, eid) {
                // Rejoining can cancel an exit without appending a new member.
                self.membership_epoch = self.membership_epoch.wrapping_add(1);
                if q.members.add(eid) {
                    self.hooks(index, eid, true)?;
                }
            } else {
                q.defer_removal(index, eid, &mut self.dirty, &mut cleanup);
            }
        }
        while let Some(index) = cleanup.pop() {
            self.hooks(index, eid, false)?;
        }
        self.cleanup_queries = cleanup;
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
