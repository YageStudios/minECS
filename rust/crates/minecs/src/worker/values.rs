//! Worker-only metadata for shared page objects. A normal network delta can
//! replace every holder of an object. A renderer may still have its original
//! handle, so the page needs to update that handle in place.
use crate::codec::{ObjectTable, ShapeTable};
use crate::{Node, Object, Result, Value, World};
use std::collections::{HashMap, HashSet};

/// Positions in the selected component list survive different registry indices.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot {
    position: usize,
    field: usize,
    eid: u32,
}

impl Slot {
    pub fn read(self, world: &World) -> Value {
        let cid = world.order[self.position];
        world.components[cid].as_ref().unwrap().store.columns[self.field].read(self.eid)
    }

    pub fn write(self, world: &mut World, value: Value) -> Result<()> {
        let cid = world.order[self.position];
        world.components[cid].as_mut().unwrap().store.columns[self.field].replace(self.eid, value)
    }
}

fn objects(world: &World, mut visit: impl FnMut(Slot, &Object)) {
    for (position, &cid) in world.order.iter().enumerate() {
        let store = &world.components[cid].as_ref().unwrap().store;
        for (field, column) in store.columns.iter().enumerate() {
            if column.kind().is_some() {
                continue;
            }
            for eid in 0..world.entity_cursor.min(world.capacity) {
                if let Some(Value::Object(object)) = column.raw(eid) {
                    visit(
                        Slot {
                            position,
                            field,
                            eid,
                        },
                        object,
                    );
                }
            }
        }
    }
}

/// Only used on the error path. Isolate unencodable cells so unrelated
/// mutations can still be shown while their owner gets the original error.
pub(super) fn invalid(world: &World) -> Vec<(Slot, Value)> {
    let mut invalid = Vec::new();
    let mut table = ObjectTable::default();
    let mut shapes = ShapeTable::default();
    let mut bytes = Vec::new();
    objects(world, |slot, object| {
        let value = Value::Object(object.clone());
        table.clear();
        bytes.clear();
        if table
            .write_value(&mut bytes, &mut shapes, &value, |_| None)
            .is_err()
        {
            invalid.push((slot, value));
        }
    });
    invalid
}

#[derive(Clone)]
pub(super) struct Path {
    slot: Slot,
    // Ordinals in Node::visit order, including Map keys and values.
    edges: Vec<usize>,
}

impl Path {
    pub fn get(&self, world: &World) -> Option<Object> {
        let Value::Object(mut object) = self.slot.read(world) else {
            return None;
        };
        for &edge in &self.edges {
            let mut i = 0;
            let mut next = None;
            object.read().visit(|child| {
                if i == edge {
                    if let Value::Object(child) = child {
                        next = Some(child.clone());
                    }
                }
                i += 1;
            });
            object = next?;
        }
        Some(object)
    }
}

/// Keep the prior shared node alive until the next publication. That rules
/// out accidentally pairing a newly allocated node at a reused address.
#[derive(Default)]
pub(super) struct Shared {
    prior: HashMap<usize, (Object, Path)>,
}

impl Shared {
    pub fn publish(&mut self, world: &World) -> Vec<(Path, Path)> {
        let mut seen = HashMap::new();
        let mut current = HashMap::new();
        let mut links = Vec::new();
        let mut edges = Vec::new();
        objects(world, |slot, object| {
            self.record(
                object,
                slot,
                &mut edges,
                &mut seen,
                &mut current,
                &mut links,
            );
        });
        self.prior = current;
        links
    }

    fn record(
        &self,
        object: &Object,
        slot: Slot,
        edges: &mut Vec<usize>,
        seen: &mut HashMap<usize, Slot>,
        current: &mut HashMap<usize, (Object, Path)>,
        links: &mut Vec<(Path, Path)>,
    ) {
        let id = object.id();
        if current.contains_key(&id) {
            return;
        }
        let node = object.read();
        // toJSON can produce a completely different graph each time.
        if matches!(&*node, Node::Projected { .. }) {
            return;
        }
        let first = seen.insert(id, slot);
        let previous = self.prior.get(&id);
        if previous.is_some() || first.is_some_and(|other| other != slot) {
            let path = Path {
                slot,
                edges: edges.clone(),
            };
            if let Some((_, old)) = previous {
                links.push((old.clone(), path.clone()));
            }
            current.insert(id, (object.clone(), path));
        }
        // A second root reaches every child, including a back edge to the
        // first root. Stop on a repeated visit *within* a root.
        if first == Some(slot) {
            return;
        }
        let mut index = 0;
        node.visit(|child| {
            if let Value::Object(child) = child {
                edges.push(index);
                self.record(child, slot, edges, seen, current, links);
                edges.pop();
            }
            index += 1;
        });
    }
}

/// Replace both root and nested references in one traversal. The old page
/// objects receive the new contents with back edges already redirected.
pub(super) fn reconcile(page: &mut World, old: Vec<(Object, Path)>) -> Result<()> {
    let mut replace = HashMap::new();
    for (prior, path) in old {
        if let Some(next) = path.get(page) {
            if prior != next {
                replace.insert(next.id(), prior);
            }
        }
    }
    if replace.is_empty() {
        return Ok(());
    }

    let mut roots = Vec::new();
    let mut pending = Vec::new();
    objects(page, |slot, object| {
        pending.push(object.clone());
        if let Some(target) = replace.get(&object.id()) {
            roots.push((slot, target.clone()));
        }
    });
    let mut seen = HashSet::new();
    while let Some(object) = pending.pop() {
        if !seen.insert(object.id()) {
            continue;
        }
        let target = replace.get(&object.id()).unwrap_or(&object);
        let mut changed = target != &object;
        object.read().visit(|value| {
            if let Value::Object(child) = value {
                changed |= replace.contains_key(&child.id());
                pending.push(child.clone());
            }
        });
        if !changed {
            continue;
        }
        let mut node = object.read().clone();
        node.visit_mut(|value| {
            if let Value::Object(child) = value {
                if let Some(original) = replace.get(&child.id()) {
                    *child = original.clone();
                }
            }
        });
        *target.write() = node;
    }
    for (slot, object) in roots {
        slot.write(page, Value::Object(object))?;
    }
    Ok(())
}
