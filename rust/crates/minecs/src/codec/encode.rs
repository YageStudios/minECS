use super::*;
use crate::wire::{write_number, write_text, write_varint, write_wtf16};
use crate::{Node, Object, Result, TypedArray, Value};
use std::collections::HashMap;

/// Shape numbers persist across the deltas of one serializer. Each payload
/// sends the definitions it used, in order of first use in that payload.
#[derive(Clone, Default)]
pub(crate) struct ShapeTable {
    keys: Vec<Vec<crate::PropertyName>>,
}

impl ShapeTable {
    fn intern(&mut self, pairs: &[(crate::PropertyName, Value)]) -> Option<usize> {
        if pairs.is_empty() || pairs.len() > MAX_SHAPE_KEYS {
            return None;
        }
        for (id, keys) in self.keys.iter().enumerate() {
            if keys.len() == pairs.len() && keys.iter().zip(pairs).all(|(a, (b, _))| a == b) {
                return Some(id);
            }
        }
        if self.keys.len() >= MAX_SHAPES {
            return None;
        }
        let id = self.keys.len();
        self.keys
            .push(pairs.iter().map(|(k, _)| k.clone()).collect());
        Some(id)
    }
}

#[derive(Clone, Default)]
pub(crate) struct ObjectTable {
    ids: HashMap<usize, usize>,
    pub objects: Vec<Object>,
    pub numbers: Vec<usize>,
    pub used: Vec<usize>,
    pub next: usize,
}

impl ObjectTable {
    pub fn clear(&mut self) {
        self.ids.clear();
        self.objects.clear();
        self.numbers.clear();
        self.used.clear();
        self.next = 0;
    }

    pub fn add_shape(&mut self, id: usize) {
        if !self.used.contains(&id) {
            self.used.push(id);
        }
    }

    pub fn write_shapes(&self, out: &mut Vec<u8>, shapes: &ShapeTable) {
        write_varint(out, self.used.len());
        for &id in &self.used {
            write_varint(out, id);
            let keys = &shapes.keys[id];
            write_varint(out, keys.len());
            for key in keys {
                write_text(out, key);
            }
        }
    }

    fn remember(&mut self, object: &Object, id: usize) {
        self.ids.insert(object.id(), id);
        self.objects.push(object.clone());
        self.numbers.push(id);
    }

    pub fn write_value(
        &mut self,
        out: &mut Vec<u8>,
        shapes: &mut ShapeTable,
        value: &Value,
        mut held: impl FnMut(&Object) -> Option<(usize, u32, usize)>,
    ) -> Result<()> {
        self.encode(out, shapes, value, &mut held, 0)
    }

    fn encode(
        &mut self,
        out: &mut Vec<u8>,
        shapes: &mut ShapeTable,
        value: &Value,
        held: &mut impl FnMut(&Object) -> Option<(usize, u32, usize)>,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err("minECS - value nesting too deep".into());
        }
        match value {
            Value::Undefined | Value::Hole => out.push(UNDEFINED),
            Value::Null => out.push(NULL),
            Value::Bool(b) => out.push(if *b { TRUE } else { FALSE }),
            Value::Number(n) => {
                out.push(NUMBER);
                out.extend_from_slice(&n.to_be_bytes());
            }
            Value::String(text) => {
                out.push(TEXT);
                write_text(out, text);
            }
            Value::Wtf16(units) => {
                out.push(TEXT);
                write_wtf16(out, units);
            }
            Value::BigInt(digits) => {
                out.push(BIGINT);
                write_text(out, digits);
            }
            Value::Object(object) => {
                if let Some(&number) = self.ids.get(&object.id()) {
                    out.push(REF);
                    write_varint(out, self.next - number);
                    return Ok(());
                }
                if let Some((column, eid, id)) = held(object) {
                    self.remember(object, self.next);
                    self.next += 1;
                    out.push(HELD);
                    write_varint(out, column);
                    write_varint(out, eid as usize);
                    write_varint(out, id);
                    return Ok(());
                }
                let node = object.read();
                if let Node::Projected { source, to_json } = &*node {
                    let result = to_json(source)?;
                    self.encode(out, shapes, &result, held, depth + 1)?;
                    // The instance and its projected object share one number.
                    if let Value::Object(projected) = result {
                        if let Some(&number) = self.ids.get(&projected.id()) {
                            self.remember(object, number);
                        }
                    }
                    return Ok(());
                }
                self.remember(object, self.next);
                self.next += 1;
                match &*node {
                    Node::Array(items) | Node::Set(items) => {
                        let array = matches!(&*node, Node::Array(_));
                        out.push(if array { ARRAY } else { SET });
                        write_varint(out, items.len());
                        for value in items {
                            if array && *value == Value::Hole {
                                out.push(HOLE);
                            } else {
                                self.encode(out, shapes, value, held, depth + 1)?;
                            }
                        }
                    }
                    Node::Map(items) => {
                        out.push(MAP);
                        write_varint(out, items.len());
                        for (key, value) in items {
                            self.encode(out, shapes, key, held, depth + 1)?;
                            self.encode(out, shapes, value, held, depth + 1)?;
                        }
                    }
                    Node::Date(ms) => {
                        out.push(DATE);
                        out.extend_from_slice(&ms.to_be_bytes());
                    }
                    Node::Typed(items) => write_typed(out, items),
                    Node::Object(fields) => {
                        let shape = shapes.intern(fields);
                        if let Some(id) = shape {
                            self.add_shape(id);
                            out.push(SHAPED);
                            write_varint(out, id);
                        } else {
                            out.push(OBJECT);
                            write_varint(out, fields.len());
                        }
                        for (key, child) in fields {
                            if shape.is_none() {
                                write_text(out, key);
                            }
                            self.encode(out, shapes, child, held, depth + 1)?;
                        }
                    }
                    Node::Projected { .. } => unreachable!("projection handled before numbering"),
                }
            }
        }
        Ok(())
    }
}

fn write_typed(out: &mut Vec<u8>, items: &TypedArray) {
    let kind = items.kind();
    out.extend_from_slice(&[TYPED, kind as u8]);
    write_varint(out, items.len());
    match items {
        TypedArray::I64(values) => {
            for n in values {
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
        TypedArray::U64(values) => {
            for n in values {
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
        _ => {
            for i in 0..items.len() {
                write_number(out, kind, items.number(i));
            }
        }
    }
}
