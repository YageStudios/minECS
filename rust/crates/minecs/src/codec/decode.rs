use super::*;
use crate::{Node, NumericType, Object, Result, TypedArray, Value, wire::Reader};
use std::collections::{HashMap, HashSet};

const TRUNCATED: &str = "minECS - payload is truncated";

// A truncated nested graph can claim all remaining bytes at every level.
// Share one speculative byte budget across open containers. Completed
// children have already justified their own allocations by consuming input.
pub(super) fn container<T>(claimed: usize, budget: usize) -> (Vec<T>, usize) {
    let capacity = claimed.min(budget / size_of::<T>());
    (
        Vec::with_capacity(capacity),
        budget - capacity * size_of::<T>(),
    )
}

/// Objects a recipient already has, numbered in the encoder's preorder.
pub(crate) fn objects_in(value: &Value) -> Vec<Object> {
    let Value::Object(root) = value else {
        return vec![];
    };
    let mut seen = HashSet::new();
    let mut pending = vec![root.clone()];
    let mut objects = Vec::new();
    while let Some(object) = pending.pop() {
        if !seen.insert(object.id()) {
            continue;
        }
        let start = pending.len();
        object.read().visit(|value| {
            if let Value::Object(child) = value {
                pending.push(child.clone());
            }
        });
        pending[start..].reverse();
        objects.push(object);
    }
    objects
}

#[derive(Default)]
pub(crate) struct DecodeTable {
    objects: Vec<Object>,
    shapes: HashMap<usize, Vec<String>>,
}

impl DecodeTable {
    pub fn read_shapes(&mut self, reader: &mut Reader<'_>) -> Result<()> {
        let count = reader.varint()?;
        if count > MAX_SHAPES {
            return Err("minECS - invalid shape count".into());
        }
        for _ in 0..count {
            let id = reader.varint()?;
            let n = reader.varint()?;
            if id >= MAX_SHAPES || n > MAX_SHAPE_KEYS {
                return Err("minECS - invalid shape".into());
            }
            let keys = (0..n).map(|_| reader.text()).collect::<Result<_>>()?;
            self.shapes.insert(id, keys);
        }
        Ok(())
    }

    pub fn read_value(
        &mut self,
        reader: &mut Reader<'_>,
        mut held: impl FnMut(usize, u32, usize) -> Option<Object>,
    ) -> Result<Value> {
        // Four bytes of capacity per remaining byte accommodates dense f64
        // arrays. Sparse arrays grow only after their elements are decoded.
        let remaining = reader.bytes.len().saturating_sub(reader.pos);
        let budget = remaining.saturating_mul(4).min(8 * 1024 * 1024);
        self.decode(reader, &mut held, 0, budget)
    }

    fn decode(
        &mut self,
        reader: &mut Reader<'_>,
        held: &mut impl FnMut(usize, u32, usize) -> Option<Object>,
        depth: usize,
        budget: usize,
    ) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err("minECS - value nesting too deep".into());
        }
        let tag = reader.u8()?;
        match tag {
            UNDEFINED => Ok(Value::Undefined),
            NULL => Ok(Value::Null),
            FALSE | TRUE => Ok(Value::Bool(tag == TRUE)),
            NUMBER => reader.f64().map(Value::Number),
            TEXT => reader.text_value(),
            BIGINT => {
                let text = reader.text()?;
                let digits = text.strip_prefix('-').unwrap_or(&text);
                if digits.is_empty() || !digits.bytes().all(|n| n.is_ascii_digit()) {
                    return Err("minECS - invalid BigInt in payload".into());
                }
                Ok(Value::BigInt(text))
            }
            REF => {
                let back = reader.varint()?;
                if back == 0 || back > self.objects.len() {
                    return Err("minECS - broken object reference in payload".into());
                }
                Ok(Value::Object(
                    self.objects[self.objects.len() - back].clone(),
                ))
            }
            HELD => {
                let column = reader.varint()?;
                let eid =
                    u32::try_from(reader.varint()?).map_err(|_| "minECS - invalid held entity")?;
                let found = held(column, eid, reader.varint()?).ok_or(
                    "minECS - delta refers to an object this world does not have; was one skipped?",
                )?;
                self.objects.push(found.clone());
                Ok(Value::Object(found))
            }
            DATE | TYPED => {
                let node = if tag == DATE {
                    Node::Date(reader.f64()?)
                } else {
                    Node::Typed(read_typed(reader)?)
                };
                let object = Object::new(node);
                self.objects.push(object.clone());
                Ok(Value::Object(object))
            }
            ARRAY | SET | MAP | OBJECT | SHAPED => {
                // Reserve the identity before decoding children: any child
                // may refer back to this very object.
                let object = Object::new(Node::Object(Vec::new()));
                self.objects.push(object.clone());
                let n = reader.varint()?;
                if tag != SHAPED && n > reader.bytes.len() - reader.pos {
                    return Err(TRUNCATED.into());
                }
                let node = match tag {
                    ARRAY | SET => {
                        let (mut items, budget) = container(n, budget);
                        for _ in 0..n {
                            if tag == ARRAY && reader.bytes.get(reader.pos) == Some(&HOLE) {
                                reader.pos += 1;
                                items.push(Value::Hole);
                            } else {
                                items.push(self.decode(reader, held, depth + 1, budget)?);
                            }
                        }
                        if tag == ARRAY {
                            Node::Array(items)
                        } else {
                            Node::Set(items)
                        }
                    }
                    MAP => {
                        let (mut pairs, budget) = container(n, budget);
                        for _ in 0..n {
                            let key = self.decode(reader, held, depth + 1, budget)?;
                            let value = self.decode(reader, held, depth + 1, budget)?;
                            pairs.push((key, value));
                        }
                        Node::Map(pairs)
                    }
                    OBJECT => {
                        let (mut fields, budget) = container(n, budget);
                        for _ in 0..n {
                            let key = reader.text()?;
                            fields
                                .push((key.into(), self.decode(reader, held, depth + 1, budget)?));
                        }
                        Node::Object(fields)
                    }
                    SHAPED => {
                        let keys = self
                            .shapes
                            .get(&n)
                            .ok_or("minECS - broken shape reference in payload")?
                            .clone();
                        let (mut fields, budget) = container(keys.len(), budget);
                        for key in keys {
                            fields
                                .push((key.into(), self.decode(reader, held, depth + 1, budget)?));
                        }
                        Node::Object(fields)
                    }
                    _ => unreachable!("container tag checked above"),
                };
                object.initialize(node);
                Ok(Value::Object(object))
            }
            _ => Err(format!("minECS - unknown value tag {tag} in payload")),
        }
    }
}

fn read_typed(reader: &mut Reader<'_>) -> Result<TypedArray> {
    let kind = *NumericType::TYPES
        .get(reader.u8()? as usize)
        .ok_or("minECS - unknown typed array")?;
    let length = reader.varint()?;
    if length > (reader.bytes.len() - reader.pos) / kind.bytes() {
        return Err(TRUNCATED.into());
    }
    let mut out = TypedArray::new(kind, length);
    match &mut out {
        TypedArray::I64(items) => {
            for item in items {
                *item = reader.u64()? as i64;
            }
        }
        TypedArray::U64(items) => {
            for item in items {
                *item = reader.u64()?;
            }
        }
        _ => {
            for i in 0..length {
                out.set_number(i, reader.number(kind)?);
            }
        }
    }
    Ok(out)
}
