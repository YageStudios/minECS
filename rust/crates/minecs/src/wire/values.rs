//! A dynamic slot can alias part of any other slot, including a removed entity's.
//! Comparing only its bytes would miss sharing that starts or ends with an equal copy.
use super::Key;
use super::encode::SendPlan;
use super::tracking::Ids;
use crate::codec::{ObjectTable, ShapeTable};
use crate::{Object, Result, Value, World};
use std::collections::{HashMap, HashSet};

type Slot = (Key, u32);

/// Built lazily for large unchanged slots and discarded after each packet.
pub(super) type HeldPositions = HashMap<Slot, HashMap<usize, usize>>;

struct Graph {
    bytes: Vec<u8>,
    objects: Vec<Object>,
    numbers: Vec<usize>,
    shapes: Vec<usize>,
    count: usize,
}

enum Sent {
    /// A load or failed send invalidated this slot. Even undefined must be sent.
    Lost,
    Primitive(Value),
    Graph(Graph),
}

#[derive(Default)]
pub(super) struct ValueShadows {
    pub shapes: ShapeTable,
    sent: HashMap<Slot, Sent>,
    /// Object identity to current holders, in insertion order. Object numbers in
    /// sent graphs refer to the receiver's copy before any edits in this send.
    holders: HashMap<usize, Vec<Slot>>,
}

#[derive(Default)]
pub(super) struct Changes {
    columns: HashMap<Key, Vec<u32>>,
    seen: HashSet<Slot>,
    pids: HashMap<Key, usize>,
}

impl Changes {
    fn add(&mut self, slot: Slot) {
        if self.seen.insert(slot) {
            self.columns.entry(slot.0).or_default().push(slot.1);
        }
    }

    pub fn ids(&self, key: Key) -> &[u32] {
        self.columns.get(&key).map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
struct Scan {
    changes: Changes,
    queue: Vec<Slot>,
    queued: HashSet<Slot>,
    followed: HashSet<usize>,
    alone: ObjectTable,
    scratch: Vec<u8>,
    resend: bool,
    cached_shape: bool,
    empty_shape_lists: Vec<Slot>,
}

impl Scan {
    fn follow(&mut self, shadows: &ValueShadows, slot: Slot, objects: &[Object]) {
        for object in objects {
            let Some(holders) = shadows.holders.get(&object.id()) else {
                continue;
            };
            if holders.len() < 2 || !self.followed.insert(object.id()) {
                continue;
            }
            for &other in holders {
                if other != slot && self.queued.insert(other) {
                    self.queue.push(other);
                }
            }
        }
    }

    fn visit(
        &mut self,
        shadows: &mut ValueShadows,
        slot: Slot,
        value: &Value,
        forced: bool,
    ) -> Result<()> {
        if !matches!(value, Value::Object(_)) {
            let previous = shadows.sent.get(&slot);
            let same = match previous {
                None => matches!(value, Value::Undefined),
                Some(Sent::Primitive(old)) => old.same(value),
                _ => false,
            };
            if !forced && same {
                return Ok(());
            }
            if let Some(Sent::Graph(before)) = previous {
                self.follow(shadows, slot, &before.objects);
                release(&mut shadows.holders, slot, &before.objects, &[]);
            }
            if matches!(value, Value::Undefined) {
                shadows.sent.remove(&slot);
            } else {
                shadows.sent.insert(slot, Sent::Primitive(value.clone()));
            }
            self.changes.add(slot);
            return Ok(());
        }

        // A value is first encoded in isolation. The persistent shape table makes
        // equal object graphs produce equal bytes, independent of the other slots.
        self.alone.clear();
        self.scratch.clear();
        self.alone
            .write_value(&mut self.scratch, &mut shadows.shapes, value, |_| None)?;
        // TypeScript reuses the scratch shape array when it is empty. After
        // switching from a shaped graph to a shape-less one, cached entries
        // alias that empty array until the next shape is visited, even on a
        // read that turns out to have changed nothing. Preserve the extra
        // shape definitions because they are part of deterministic bytes.
        if !self.alone.used.is_empty() {
            for prior in self.empty_shape_lists.drain(..) {
                if let Some(Sent::Graph(graph)) = shadows.sent.get_mut(&prior) {
                    graph.shapes.clone_from(&self.alone.used);
                }
            }
        }
        let before = match shadows.sent.get(&slot) {
            Some(Sent::Graph(graph)) => Some(graph),
            _ => None,
        };
        let same_bytes = before.is_some_and(|old| old.bytes == self.scratch);
        let same_objects = before.is_some_and(|old| old.objects == self.alone.objects);
        if same_bytes && same_objects {
            if forced {
                if self.resend {
                    self.follow(shadows, slot, &before.expect("same objects").objects);
                }
                self.changes.add(slot);
            }
            return Ok(());
        }

        let mut send = forced || !same_bytes;
        let old = before.map_or(&[][..], |old| old.objects.as_slice());
        if !same_objects {
            let retained = membership(old);
            for object in &self.alone.objects {
                if !retained(object) {
                    shadows.holders.entry(object.id()).or_default().push(slot);
                }
            }
            if !send {
                let shared = |o: &Object| shadows.holders.get(&o.id()).is_some_and(|s| s.len() > 1);
                for i in 0..old.len().max(self.alone.objects.len()) {
                    let (a, b) = (old.get(i), self.alone.objects.get(i));
                    if a != b && (a.is_some_and(shared) || b.is_some_and(shared)) {
                        send = true;
                        break;
                    }
                }
            }
        }
        let objects = self.alone.objects.clone();
        if send {
            self.follow(shadows, slot, old);
            self.follow(shadows, slot, &objects);
            self.changes.add(slot);
        }
        if !same_objects {
            release(&mut shadows.holders, slot, old, &objects);
        }

        if !self.alone.used.is_empty() {
            self.cached_shape = true;
        } else if self.cached_shape {
            self.empty_shape_lists.push(slot);
        }
        let graph = Graph {
            objects,
            bytes: self.scratch.clone(),
            count: self.alone.next,
            numbers: self.alone.numbers.clone(),
            shapes: self.alone.used.clone(),
        };
        shadows.sent.insert(slot, Sent::Graph(graph));
        Ok(())
    }
}

fn membership(objects: &[Object]) -> impl Fn(&Object) -> bool + '_ {
    // Avoid a quadratic walk for a large graph whose root has been replaced.
    let ids = (objects.len() > 8).then(|| objects.iter().map(Object::id).collect::<HashSet<_>>());
    move |o| {
        ids.as_ref()
            .map_or_else(|| objects.contains(o), |ids| ids.contains(&o.id()))
    }
}

fn release(holders: &mut HashMap<usize, Vec<Slot>>, slot: Slot, old: &[Object], kept: &[Object]) {
    let retained = membership(kept);
    for object in old {
        if retained(object) {
            continue;
        }
        if let Some(slots) = holders.get_mut(&object.id()) {
            slots.retain(|s| *s != slot);
            if slots.is_empty() {
                holders.remove(&object.id());
            }
        }
    }
}

impl ValueShadows {
    pub fn scan(&mut self, world: &World, keys: &[Key], plan: &SendPlan<'_>) -> Result<Changes> {
        let resend = plan.resend();
        let everything = plan.resync();
        let force = plan.failed || (resend && everything);
        if everything || force {
            self.holders.clear();
            for item in self.sent.values_mut() {
                *item = Sent::Lost;
            }
        }

        let mut scan = Scan {
            resend,
            ..Scan::default()
        };
        for (pid, &(cid, field)) in keys.iter().enumerate() {
            let Some(column) = world.component(cid)?.store.columns.get(field) else {
                continue;
            };
            if column.kind().is_some() {
                continue;
            }
            let key = (cid, field);
            scan.changes.pids.insert(key, pid);
            // A fresh serializer has no previous values. Later resyncs
            // must also visit absent slots to clear old values on peers.
            if plan.pending.is_none() {
                column.visit_defined(plan.limit, |eid, value| {
                    scan.visit(self, (key, eid), value, false)
                })?;
                continue;
            }
            let mut force_range = force;
            if let Some(pending) = plan.pending.filter(|_| !everything) {
                let dirty = pending.columns.get(&key);
                if let Some(Ids::Some(ids)) = dirty {
                    for &eid in ids {
                        let value = column.raw(eid).unwrap_or(&Value::Undefined);
                        scan.visit(self, (key, eid), value, force || resend)?;
                    }
                }
                let all_dirty = matches!(dirty, Some(Ids::All));
                if !all_dirty && !force {
                    continue;
                }
                force_range = (force || resend) && all_dirty;
            }
            for eid in 0..plan.limit {
                let value = column.raw(eid).unwrap_or(&Value::Undefined);
                scan.visit(self, (key, eid), value, force_range)?;
            }
        }
        // Each visit can discover another holder. Process in insertion order
        // exactly once, including objects that the edited slot has let go of.
        let mut i = 0;
        while i < scan.queue.len() {
            let slot @ ((cid, field), eid) = scan.queue[i];
            let value = world.component(cid)?.store.columns[field]
                .raw(eid)
                .unwrap_or(&Value::Undefined);
            scan.visit(self, slot, value, resend)?;
            i += 1;
        }
        Ok(scan.changes)
    }

    pub fn write(
        &mut self,
        out: &mut Vec<u8>,
        table: &mut ObjectTable,
        changed: &Changes,
        positions: &mut HeldPositions,
        slot: Slot,
        value: &Value,
    ) -> Result<()> {
        // Primitive values cannot refer to a held object. A second shadow
        // lookup after scanning them is unnecessary.
        if !matches!(value, Value::Object(_)) {
            return table.write_value(out, &mut self.shapes, value, |_| None);
        }
        if let Some(Sent::Graph(graph)) = self.sent.get(&slot) {
            let unshared = graph.objects.iter().all(|o| {
                self.holders
                    .get(&o.id())
                    .is_some_and(|slots| slots.len() == 1)
            });
            if unshared {
                out.extend_from_slice(&graph.bytes);
                table.next += graph.count;
                for &id in &graph.shapes {
                    table.add_shape(id);
                }
                return Ok(());
            }
        }
        // Other slots in this frame may point into an unchanged object graph.
        // A HELD reference can point only to a slot absent from the changes.
        let held = |object: &Object| {
            let slots = self.holders.get(&object.id())?;
            let &slot = slots.iter().find(|s| !changed.seen.contains(*s))?;
            let Sent::Graph(graph) = self.sent.get(&slot)? else {
                return None;
            };
            let number = if graph.objects.len() <= 16 {
                let index = graph.objects.iter().rposition(|o| o == object)?;
                graph.numbers[index]
            } else {
                // A frame can attach thousands of aliases into the same
                // unchanged graph. Repeated reverse scans would be quadratic.
                let numbers = positions.entry(slot).or_insert_with(|| {
                    graph
                        .objects
                        .iter()
                        .map(Object::id)
                        .zip(graph.numbers.iter().copied())
                        .collect()
                });
                *numbers.get(&object.id())?
            };
            Some((changed.pids[&slot.0], slot.1, number))
        };
        table.write_value(out, &mut self.shapes, value, held)
    }
}
