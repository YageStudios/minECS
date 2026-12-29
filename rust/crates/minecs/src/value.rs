//! JavaScript values used by logical fields, object columns and in-memory snapshots.
//! Numeric component columns do not store these values.

mod graph;
mod json;
mod number;

pub use graph::{Node, Object, ObjectMut};
pub(crate) use number::{UNDEFINED_NUMBER, js_number};
pub use number::{to_int32, to_uint32};

use crate::Result;
use std::collections::{HashMap, HashSet};

/// `Undefined` is a present JavaScript value. Absence is represented by `None`
/// when looking up an object property, or `Hole` in a sparse array.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Value {
    /// A present undefined value, also used for an unwritten dynamic slot.
    #[default]
    Undefined,
    /// Explicit null, distinct from a missing property.
    Null,
    /// Missing element of a sparse array, distinct from an explicit undefined element.
    Hole,
    /// A JS boolean before physical storage conversion.
    Bool(bool),
    /// IEEE 754 double, including non-finite values and signed zero.
    Number(f64),
    /// Text with a valid Unicode scalar representation.
    String(String),
    /// UTF-16 with an unpaired surrogate. Valid strings use `String`.
    Wtf16(Vec<u16>),
    /// Decimal digits, with an optional leading minus sign. Not a JS number.
    BigInt(String),
    /// Thread-local handle retaining JS reference identity.
    Object(Object),
}

impl Value {
    // The reference builds some dictionaries by assignment to an ordinary
    // object. Assigning __proto__ there does not create an enumerable own
    // property. Data properties in user graphs and binary payloads are distinct.
    pub(crate) fn assigned_object(fields: impl IntoIterator<Item = (String, Value)>) -> Self {
        Self::object(fields.into_iter().filter(|(key, _)| key != "__proto__"))
    }

    /// Decode complete strings and preserve otherwise unrepresentable UTF-16 units.
    pub fn from_utf16(units: Vec<u16>) -> Self {
        match String::from_utf16(&units) {
            Ok(s) => Self::String(s),
            Err(_) => Self::Wtf16(units),
        }
    }

    /// Construct an ordered property bag with JS index ordering and last-write wins.
    pub fn object<K: Into<String>>(fields: impl IntoIterator<Item = (K, Value)>) -> Self {
        // World snapshots supply thousands of integer keys, sometimes out
        // of order after swap-removal. Sort once instead of maintaining the
        // ordered prefix (and scanning it for duplicate keys) on each insert.
        let mut indices = Vec::new();
        let mut names = Vec::new();
        for (key, value) in fields {
            let key = key.into();
            if index_key(&key).is_some() {
                indices.push((key, value));
            } else {
                set_property(&mut names, key, value);
            }
        }
        if indices.is_empty() {
            return Node::Object(names).into();
        }
        indices.sort_by_key(|(key, _)| index_key(key));
        indices.dedup_by(|later, first| {
            if later.0 != first.0 {
                return false;
            }
            std::mem::swap(&mut first.1, &mut later.1);
            true
        });
        indices.append(&mut names);
        Node::Object(indices).into()
    }

    /// Create an array. Include Value::Hole explicitly to make it sparse.
    pub fn array(items: impl IntoIterator<Item = Value>) -> Self {
        Node::Array(items.into_iter().collect()).into()
    }

    /// Nothing is installed in the prototype chain. For example, "__proto__"
    /// is an ordinary data property here and on the wire.
    pub fn get(&self, key: &str) -> Option<Value> {
        let object = match self {
            Self::Object(object) => object,
            Self::String(s) => return string_property(s.encode_utf16(), key),
            Self::Wtf16(s) => return string_property(s.iter().copied(), key),
            _ => return None,
        };
        match &*object.read() {
            Node::Object(entries) => entries
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone()),
            Node::Array(items) => {
                if key == "length" {
                    Some(Self::Number(items.len() as f64))
                } else {
                    items
                        .get(index_key(key)?)
                        .filter(|x| **x != Self::Hole)
                        .cloned()
                }
            }
            Node::Typed(items) => {
                if key == "length" {
                    Some(Self::Number(items.len() as f64))
                } else {
                    let i = index_key(key)?;
                    (i < items.len()).then(|| items.get(i))
                }
            }
            _ => None,
        }
    }

    /// Set a property through any alias. Typed array out-of-range writes are
    /// ignored, ordinary arrays can grow and acquire holes.
    pub fn set(&self, key: &str, value: Value) -> Result<()> {
        let object = match self {
            Self::Object(object) => object,
            Self::Null => return Err(format!("Cannot set properties of null (setting '{key}')")),
            Self::Undefined | Self::Hole => {
                return Err(format!(
                    "Cannot set properties of undefined (setting '{key}')"
                ));
            }
            Self::String(s) => return Err(string_write_error(s, key)),
            Self::Wtf16(s) => return Err(string_write_error(&String::from_utf16_lossy(s), key)),
            Self::Number(n) => {
                return Err(format!(
                    "Cannot create property '{key}' on number '{}'",
                    js_number(*n)
                ));
            }
            Self::Bool(b) => {
                return Err(format!("Cannot create property '{key}' on boolean '{b}'"));
            }
            Self::BigInt(n) => {
                return Err(format!("Cannot create property '{key}' on bigint '{n}'"));
            }
        };
        let index = index_key(key);
        // Coercion can read this same object through a nested reference.
        // Finish it before borrowing the destination exclusively.
        let numeric = match &*object.read() {
            Node::Typed(_) if key == "length" => {
                return Err(
                    "Cannot set property length of [object Object] which has only a getter".into(),
                );
            }
            Node::Typed(items) => !items.kind().is_bigint(),
            Node::Array(_) => key == "length",
            _ => false,
        };
        let value = if numeric {
            Self::Number(value.to_number()?)
        } else {
            value
        };
        match &mut *object.write() {
            Node::Object(entries) => set_property(entries, key.to_owned(), value),
            Node::Array(items) if key == "length" => {
                let n = value.to_number()?;
                if n != n as u32 as f64 {
                    return Err("Invalid array length".into());
                }
                grow_array(items, n as usize)?;
            }
            Node::Array(items) => {
                let i = index.ok_or("minECS - array property must be an index")?;
                if i >= items.len() {
                    grow_array(items, i + 1)?;
                }
                items[i] = value;
            }
            Node::Typed(items) => {
                if let Some(i) = index {
                    items.set(i, &value)?;
                }
            }
            _ => return Err("minECS - expected an object or array".into()),
        }
        Ok(())
    }

    /// Delete a key, keeping array length exactly as JavaScript `delete` does.
    pub fn delete(&self, key: &str) -> bool {
        let Self::Object(object) = self else {
            return false;
        };
        match &mut *object.write() {
            Node::Object(entries) => {
                entries.retain(|(k, _)| k != key);
                true
            }
            Node::Array(items) if key != "length" => {
                if let Some(item) = index_key(key).and_then(|i| items.get_mut(i)) {
                    *item = Self::Hole;
                }
                true
            }
            _ => false,
        }
    }

    /// JavaScript Object.is. NaNs compare equal and the two zeros compare unequal.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => {
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
            }
            _ => self == other,
        }
    }

    /// A copy independent of its source, including for cycles and shared children.
    pub fn deep_clone(&self) -> Self {
        self.clone_shared(&mut HashMap::new())
    }

    /// Use a single memo across the roots of a snapshot. Source objects must
    /// remain alive for the duration of the copy, since keys use object identity.
    pub fn clone_shared(&self, memo: &mut HashMap<usize, Object>) -> Self {
        let Self::Object(source) = self else {
            return self.clone();
        };
        if let Some(copy) = memo.get(&source.id()) {
            return Self::Object(copy.clone());
        }
        let target = Object::new(Node::Object(Vec::new()));
        memo.insert(source.id(), target.clone());
        let mut node = source.read().clone();
        node.visit_mut(|value| *value = value.clone_shared(memo));
        target.initialize(node);
        Self::Object(target)
    }

    /// Compare data recursively, accepting NaN and both signs of zero. Use
    /// [Value::same] when object identity or the sign of zero matters.
    pub fn deep_equal(&self, other: &Self) -> bool {
        self.equal_using(other, &mut HashSet::new(), false)
    }

    fn equal_using(
        &self,
        other: &Self,
        seen: &mut HashSet<(usize, usize)>,
        unordered: bool,
    ) -> bool {
        if self == other || self.same(other) {
            return true;
        }
        let (Self::Object(a), Self::Object(b)) = (self, other) else {
            return false;
        };
        if !seen.insert((a.id(), b.id())) {
            return true;
        }
        match (&*a.read(), &*b.read()) {
            (Node::Object(a), Node::Object(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(key, x)| {
                        b.iter()
                            .find(|(k, _)| k == key)
                            .is_some_and(|(_, y)| x.equal_using(y, seen, unordered))
                    })
            }
            (Node::Array(a), Node::Array(b)) => {
                let indexed = |x: &Value, y: &Value, visited: &mut HashSet<_>| {
                    // fastEqual compares by indexed read, where a hole yields undefined.
                    matches!(
                        (x, y),
                        (Self::Undefined, Self::Hole) | (Self::Hole, Self::Undefined)
                    ) || x.equal_using(y, visited, unordered)
                };
                if unordered {
                    unordered_equal(a.len(), b.len(), |i, j| {
                        indexed(&a[i], &b[j], &mut seen.clone())
                    })
                } else {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| indexed(x, y, seen))
                }
            }
            (Node::Set(a), Node::Set(b)) => unordered_equal(a.len(), b.len(), |i, j| {
                a[i].equal_using(&b[j], &mut seen.clone(), true)
            }),
            (Node::Map(a), Node::Map(b)) => {
                // lodash compares maps as unordered arrays of unordered pairs.
                unordered_equal(a.len(), b.len(), |i, j| {
                    let (x, v) = &a[i];
                    let (y, w) = &b[j];
                    let pair = |key: &Self, value: &Self| {
                        let mut compared = seen.clone();
                        x.equal_using(key, &mut compared, true)
                            && v.equal_using(value, &mut compared, true)
                    };
                    pair(y, w) || pair(w, y)
                })
            }
            (Node::Date(a), Node::Date(b)) => a == b || (a.is_nan() && b.is_nan()),
            (Node::Typed(a), Node::Typed(b)) => {
                if a.kind() != b.kind() || a.len() != b.len() {
                    return false;
                }
                let equal = |i, j| {
                    a.get(i)
                        .equal_using(&b.get(j), &mut seen.clone(), unordered)
                };
                if unordered {
                    unordered_equal(a.len(), b.len(), equal)
                } else {
                    (0..a.len()).all(|i| a.get(i).equal_using(&b.get(i), seen, false))
                }
            }
            (Node::Projected { source: a, .. }, Node::Projected { source: b, .. }) => {
                a.equal_using(b, seen, unordered)
            }
            _ => false,
        }
    }
}

// Distinct object identities can be structurally equal. Each candidate may
// satisfy only one entry, including duplicate values nested under a Set.
fn unordered_equal(a: usize, b: usize, equal: impl Fn(usize, usize) -> bool) -> bool {
    if a != b {
        return false;
    }
    let mut used = vec![false; b];
    for i in 0..a {
        let Some(j) = (0..b).find(|&j| !used[j] && equal(i, j)) else {
            return false;
        };
        used[j] = true;
    }
    true
}

// JS string indices address UTF-16 code units, including individual surrogates.
fn string_property(mut units: impl Iterator<Item = u16>, key: &str) -> Option<Value> {
    if key == "length" {
        return Some(Value::Number(units.count() as f64));
    }
    units
        .nth(index_key(key)?)
        .map(|unit| Value::from_utf16(vec![unit]))
}

fn string_write_error(value: &str, key: &str) -> String {
    if key == "length" || index_key(key).is_some_and(|i| value.encode_utf16().nth(i).is_some()) {
        format!("Cannot assign to read only property '{key}' of string '{value}'")
    } else {
        format!("Cannot create property '{key}' on string '{value}'")
    }
}

fn grow_array(items: &mut Vec<Value>, length: usize) -> Result<()> {
    items
        .try_reserve(length.saturating_sub(items.len()))
        .map_err(|_| "Invalid array length")?;
    items.resize(length, Value::Hole);
    Ok(())
}

/// Canonical array-index keys precede string keys in Object.keys, in ascending order.
pub(crate) fn index_key(key: &str) -> Option<usize> {
    if key.is_empty()
        || !key.as_bytes()[0].is_ascii_digit()
        || (key.starts_with('0') && key.len() > 1)
    {
        return None;
    }
    let i = key.parse::<u32>().ok()?;
    (i != u32::MAX).then_some(i as usize)
}

fn set_property(fields: &mut Vec<(String, Value)>, key: String, value: Value) {
    if let Some((_, v)) = fields.iter_mut().find(|(k, _)| *k == key) {
        *v = value;
    } else if let Some(i) = index_key(&key) {
        let position = fields.partition_point(|(k, _)| index_key(k).is_some_and(|x| x < i));
        fields.insert(position, (key, value));
    } else {
        fields.push((key, value));
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}
impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}
impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}
impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Self::Number(value.into())
    }
}
impl From<u32> for Value {
    fn from(value: u32) -> Self {
        Self::Number(value.into())
    }
}
impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<Node> for Value {
    fn from(value: Node) -> Self {
        Self::Object(Object::new(value))
    }
}
impl From<Vec<Value>> for Value {
    fn from(value: Vec<Value>) -> Self {
        Node::Array(value).into()
    }
}
