//! Private TypeScript createStore layouts. Ordinary @type decorators use
//! [Store::new] and store nested schema values in one dynamic column.

use super::{Column, NumericType, Store};
use crate::{Node, Result, Value};
use std::collections::HashSet;

/// Position and low-level typed key of one flattened property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawField {
    /// Property names from the raw layout root down to the column.
    pub path: Vec<String>,
    /// Internal store key. Both `ui32` and `eid` have a u32 representation.
    pub key: String,
}

impl RawField {
    /// Distinguish raw entity references from ordinary u32 columns.
    pub fn is_eid(&self) -> bool {
        self.key == "eid"
    }
}

/// Nested raw declarations have a different representation from public
/// component descriptors. Non-column leaves remain accessible on `schema`.
#[derive(Clone, Debug)]
pub struct RawLayout {
    /// Original low-level layout including nested objects.
    pub schema: Value,
    /// Flattened property descriptors in backing-column order.
    pub fields: Vec<RawField>,
    pub(super) tag: bool,
}

impl RawLayout {
    /// Resolve a nested path to its flattened column index.
    pub fn index(&self, path: &[&str]) -> Option<usize> {
        self.fields.iter().position(|field| field.path == path)
    }

    fn collect(
        &mut self,
        value: &Value,
        path: &mut Vec<String>,
        capacity: usize,
        columns: &mut Vec<Column>,
        visiting: &mut HashSet<usize>,
    ) -> Result<()> {
        let (key, width) = match value {
            Value::String(key) if !path.is_empty() => (key.clone(), None),
            Value::Object(object) => match &*object.read() {
                Node::Object(properties) => {
                    if !visiting.insert(object.id()) {
                        return Err("minECS - cyclic store layout".into());
                    }
                    for (key, child) in properties {
                        path.push(key.to_string());
                        self.collect(child, path, capacity, columns, visiting)?;
                        path.pop();
                    }
                    visiting.remove(&object.id());
                    return Ok(());
                }
                Node::Array(items) => {
                    let [Value::String(key), Value::Number(width), ..] = items.as_slice() else {
                        return Ok(());
                    };
                    if *width != *width as usize as f64 {
                        return Err("minECS - invalid array length".into());
                    }
                    (key.clone(), Some(*width as usize))
                }
                _ => return Ok(()),
            },
            _ => return Ok(()),
        };
        let kind = NumericType::from_key(&key).ok_or_else(|| {
            if width.is_some() {
                format!("minECS - Invalid component array property type {key}")
            } else {
                "Cannot read properties of undefined (reading 'BYTES_PER_ELEMENT')".into()
            }
        })?;
        self.fields.push(RawField {
            path: path.clone(),
            key,
        });
        columns.push(Column::typed(kind, width, capacity)?);
        Ok(())
    }

    /// TS copies the old per-kind parent buffer wholesale, then reslices
    /// fixed columns at their new offsets. This intentionally retains the
    /// surprising shift of data between columns when a store grows.
    pub(super) fn resize(&self, columns: &mut [Column], capacity: usize) -> Result<()> {
        let mut resized = HashSet::new();
        for (i, field) in self.fields.iter().enumerate() {
            if field.path.len() > 1 {
                return Err("Cannot read properties of undefined (reading 'push')".into());
            }
            if !columns[i].is_fixed() {
                columns[i].resize(capacity);
                continue;
            }
            if !resized.insert(&field.key) {
                continue;
            }
            let group = self
                .fields
                .iter()
                .enumerate()
                .filter_map(|(j, other)| {
                    (field.key == other.key && columns[j].is_fixed()).then_some(j)
                })
                .collect::<Vec<_>>();
            if group.len() == 1 {
                columns[i].resize(capacity);
                continue;
            }
            let mut flat = Vec::new();
            for &j in &group {
                let column = &columns[j];
                for eid in 0..column.capacity() {
                    for k in 0..column.length() {
                        flat.push(column.get(eid as u32, k));
                    }
                }
            }
            let mut old = flat.into_iter();
            for j in group {
                let column = &mut columns[j];
                column.resize(capacity);
                for eid in 0..capacity {
                    for k in 0..column.length() {
                        column.set(eid as u32, k, old.next().unwrap_or(0.0));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Store {
    /// Construct a typed store from low-level JS keys such as "i16", "eid"
    /// and ["f32", 3], including nested property paths. Use `columns` for
    /// direct reads and writes; these raw layouts do not carry validators.
    pub fn from_layout(schema: &Value, capacity: usize) -> Result<Self> {
        let tag = match schema {
            Value::Object(o) => match &*o.read() {
                Node::Object(fields) => fields.is_empty(),
                Node::Array(items) if items.is_empty() => true,
                _ => return Err("minECS - expected a store layout object".into()),
            },
            Value::String(s) if !s.is_empty() => {
                return Err("minECS - expected a store layout object".into());
            }
            _ => true,
        };
        let mut layout = RawLayout {
            schema: schema.deep_clone(),
            fields: vec![],
            tag,
        };
        let mut columns = Vec::new();
        layout.collect(
            schema,
            &mut Vec::new(),
            capacity,
            &mut columns,
            &mut HashSet::new(),
        )?;
        Ok(Self {
            columns,
            capacity,
            defaults: None,
            layout: Some(layout),
        })
    }

    /// Return path metadata only for stores created from raw layouts.
    pub fn raw_layout(&self) -> Option<&RawLayout> {
        self.layout.as_ref()
    }
}
