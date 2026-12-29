use super::Value;
use crate::{Result, TypedArray};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

/// Heap object content. Arrays, maps, sets and property pairs keep their JS
/// iteration order. Use [Value::object] to apply JavaScript index-key ordering.
#[derive(Clone, Debug)]
pub enum Node {
    /// Elements in index order. A missing index holds Value::Hole.
    Array(Vec<Value>),
    /// Enumerable property pairs in JS key order.
    Object(Vec<(crate::PropertyName, Value)>),
    /// Insertion-ordered entries, including object keys.
    Map(Vec<(Value, Value)>),
    /// Insertion-ordered set elements.
    Set(Vec<Value>),
    /// Milliseconds since the Unix epoch, or NaN for an invalid date.
    Date(f64),
    /// An owned JS typed array or a live fixed-array view.
    Typed(TypedArray),
    /// Handwritten or generated native equivalent of `toJSON`. Source state
    /// is explicit so the graph still owns every edge, including cycles.
    Projected {
        /// Explicit source data kept reachable for the lifetime of this projection.
        source: Value,
        /// Native projection invoked where JS would call toJSON.
        to_json: fn(&Value) -> Result<Value>,
    },
}

impl Node {
    pub(crate) fn visit(&self, mut f: impl FnMut(&Value)) {
        match self {
            Self::Array(values) | Self::Set(values) => values.iter().for_each(f),
            Self::Object(pairs) => pairs.iter().for_each(|(_, value)| f(value)),
            Self::Map(items) => {
                for (k, v) in items {
                    f(k);
                    f(v);
                }
            }
            Self::Projected { source, .. } => f(source),
            Self::Date(_) | Self::Typed(_) => {}
        }
    }

    pub(crate) fn visit_mut(&mut self, mut f: impl FnMut(&mut Value)) {
        match self {
            Self::Array(values) | Self::Set(values) => values.iter_mut().for_each(f),
            Self::Object(pairs) => pairs.iter_mut().for_each(|(_, value)| f(value)),
            Self::Map(items) => {
                for (k, v) in items {
                    f(k);
                    f(v);
                }
            }
            Self::Projected { source, .. } => f(source),
            Self::Date(_) | Self::Typed(_) => {}
        }
    }
}

/// Restrictions on own data properties of an ordinary JavaScript object.
/// They are shallow and do not travel with serialized field values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PropertyIntegrity {
    /// Object.preventExtensions permits updates and deletions of existing keys.
    NonExtensible,
    /// Object.seal retains write access but blocks additions and deletions.
    Sealed,
    /// Object.freeze also protects existing values from assignment.
    Frozen,
}

impl Value {
    /// Restrict the data properties of an ordinary property bag through all
    /// aliases. Reapplying a weaker restriction leaves the stronger one intact.
    pub fn restrict_properties(&self, level: PropertyIntegrity) -> Result<()> {
        if let Self::Object(object) = self {
            if matches!(&*object.read(), Node::Object(_)) {
                let integrity = &object.0.integrity;
                integrity.set(integrity.get().max(Some(level)));
                return Ok(());
            }
        }
        Err("minECS - property restrictions require a plain object".into())
    }
}

struct Entry {
    node: RefCell<Node>,
    cyclic: Cell<bool>,
    integrity: Cell<Option<PropertyIntegrity>>,
}

/// A shared JS object. Cloning a handle preserves identity. Only dynamic
/// objects have this representation. Numeric stores have no reference counts.
#[derive(Clone)]
pub struct Object(Rc<Entry>);

impl Object {
    /// Allocate a fresh identity for a node. Cloning the handle shares that identity.
    pub fn new(node: Node) -> Self {
        Self(Rc::new(Entry {
            node: RefCell::new(node),
            cyclic: Cell::new(false),
            integrity: Cell::new(None),
        }))
    }

    /// Stable while this object lives. Never use in wire data or sort order.
    pub fn id(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }

    /// Borrow the node. End the borrow before mutating the object through an alias.
    pub fn read(&self) -> Ref<'_, Node> {
        self.0.node.borrow()
    }

    /// Read the shared property restrictions, if any.
    pub fn integrity(&self) -> Option<PropertyIntegrity> {
        self.0.integrity.get()
    }

    /// Borrow the raw node exclusively. This bypasses property restrictions.
    /// Use [Value::set] or [Value::delete] to perform JavaScript writes.
    /// Do not borrow the node twice through aliases.
    pub fn write(&self) -> ObjectMut<'_> {
        ObjectMut {
            parent: self,
            node: self.0.node.borrow_mut(),
        }
    }

    /// A decoder registers an empty placeholder before handling descendants
    /// so back references can already point here. Two owners (caller and
    /// decoder table) are expected. A third might be a back reference.
    pub(crate) fn initialize(&self, node: Node) {
        if Rc::strong_count(&self.0) > 2 {
            self.check_cycle(&node);
        }
        *self.0.node.borrow_mut() = node;
    }

    fn check_cycle(&self, node: &Node) {
        if Rc::strong_count(&self.0) == 1 {
            return;
        }
        let mut pending = Vec::new();
        let enqueue = |v: &Value, pending: &mut Vec<Rc<Entry>>| {
            if let Value::Object(child) = v {
                pending.push(Rc::clone(&child.0));
            }
        };
        node.visit(|value| enqueue(value, &mut pending));
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        let mut cycle = false;
        while let Some(child) = pending.pop() {
            if Rc::ptr_eq(&child, &self.0) {
                cycle = true;
                continue;
            }
            if !seen.insert(Rc::as_ptr(&child)) {
                continue;
            }
            // A concurrent mutable borrow on the same thread will check
            // its own outgoing edges when its ObjectMut guard is released.
            if let Ok(content) = child.node.try_borrow() {
                content.visit(|value| enqueue(value, &mut pending));
            }
            members.push(child);
        }
        if cycle {
            self.0.cyclic.set(true);
            for member in members {
                member.cyclic.set(true);
            }
        }
    }

    /// Trial deletion is confined to graphs in which a back edge has been
    /// observed. Count graph-internal owners, mark nodes reachable from any
    /// other live handle, then sever only edges of unreachable nodes.
    fn collect_cycle(&self) {
        let mut nodes = vec![Rc::clone(&self.0)];
        let mut positions = HashMap::from([(self.id(), 0)]);
        // The handle inside drop is no longer an external root.
        let mut incoming = vec![1];
        let mut i = 0;
        while i < nodes.len() {
            let entry = Rc::clone(&nodes[i]);
            if let Ok(node) = entry.node.try_borrow() {
                node.visit(|value| {
                    let Value::Object(child) = value else { return };
                    if !child.0.cyclic.get() {
                        return;
                    }
                    let index = *positions.entry(child.id()).or_insert_with(|| {
                        nodes.push(Rc::clone(&child.0));
                        incoming.push(0);
                        nodes.len() - 1
                    });
                    incoming[index] += 1;
                });
            }
            i += 1;
        }

        let mut live = vec![false; nodes.len()];
        let mut work = Vec::new();
        for (i, node) in nodes.iter().enumerate() {
            // One temporary strong reference per node in the nodes vector.
            if Rc::strong_count(node) > incoming[i] + 1 {
                live[i] = true;
                work.push(i);
            }
        }
        while let Some(i) = work.pop() {
            if i == 0 {
                return;
            }
            if let Ok(node) = nodes[i].node.try_borrow() {
                node.visit(|value| {
                    if let Value::Object(child) = value {
                        if let Some(&j) = positions.get(&child.id()) {
                            if !live[j] {
                                live[j] = true;
                                work.push(j);
                            }
                        }
                    }
                });
            }
        }

        // Clearing flags before severing edges prevents recursive collection.
        for (i, node) in nodes.iter().enumerate() {
            if !live[i] {
                node.cyclic.set(false);
            }
        }
        for (i, node) in nodes.into_iter().enumerate() {
            if !live[i] {
                *node.node.borrow_mut() = Node::Object(Vec::new());
            }
        }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        if self.0.cyclic.get() && Rc::strong_count(&self.0) > 1 {
            self.collect_cycle();
        }
    }
}

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Recursing into the node here would overflow on a self-reference.
        f.debug_tuple("Object").field(&self.id()).finish()
    }
}

impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Object {}

impl Hash for Object {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id().hash(state);
    }
}

/// Exclusive borrow of a dynamic node. A graph can acquire a cycle through a
/// mutation, so inspect the changed edges once when this borrow ends.
pub struct ObjectMut<'a> {
    parent: &'a Object,
    node: RefMut<'a, Node>,
}

impl Deref for ObjectMut<'_> {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.node
    }
}

impl DerefMut for ObjectMut<'_> {
    fn deref_mut(&mut self) -> &mut Node {
        &mut self.node
    }
}

impl Drop for ObjectMut<'_> {
    fn drop(&mut self) {
        self.parent.check_cycle(&self.node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_outlive_a_root_and_dead_cycles_release_their_children() {
        let a = Object::new(Node::Array(Vec::new()));
        let b = Object::new(Node::Array(vec![Value::Object(a.clone())]));
        let weak = Rc::downgrade(&a.0);
        let outside = Object::new(Node::Date(7.0));
        *a.write() = Node::Set(vec![
            Value::Object(b.clone()),
            Value::Object(outside.clone()),
        ]);
        drop(a);
        assert!(weak.upgrade().is_some());
        assert!(matches!(&*b.read(), Node::Array(x) if x.len()==1));
        drop(b);
        assert!(weak.upgrade().is_none());
        assert!(matches!(&*outside.read(), Node::Date(7.0)));
    }

    #[test]
    fn self_reference_in_both_map_positions() {
        let root = Object::new(Node::Map(vec![]));
        let weak = Rc::downgrade(&root.0);
        let alias = Value::Object(root.clone());
        *root.write() = Node::Map(vec![(alias.clone(), alias)]);
        drop(root);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn random_cyclic_graphs_keep_live_aliases_and_release_all_after_drop() {
        // Use weak witnesses for the entire graph. This checks liveness
        // without creating additional roots that would mask a leak.
        let mut seed = 0x8492_17d6u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize
        };
        for _ in 0..32 {
            let count = 4 + next() % 12;
            let mut roots: Vec<_> = (0..count)
                .map(|i| Object::new(Node::Array(vec![Value::Number(i as f64)])))
                .collect();
            let weak: Vec<_> = roots.iter().map(|obj| Rc::downgrade(&obj.0)).collect();
            for _ in 0..count * 2 {
                let (target, child) = (next() % count, next() % count);
                let item = Value::Object(roots[child].clone());
                if let Node::Array(links) = &mut *roots[target].write() {
                    links.push(item);
                }
            }
            while !roots.is_empty() {
                roots.swap_remove(next() % roots.len());
                for root in &roots {
                    let node = root.read();
                    let Node::Array(items) = &*node else {
                        panic!("live root was collected")
                    };
                    for item in &items[1..] {
                        let Value::Object(child) = item else { panic!() };
                        assert!(matches!(&*child.read(), Node::Array(_)));
                    }
                }
            }
            assert!(weak.iter().all(|node| node.upgrade().is_none()));
        }
    }
}
