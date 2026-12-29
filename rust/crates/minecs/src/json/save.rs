use super::shared::SharedPaths;
use crate::value::js_number;
use crate::{Node, Object, Query, Result, SparseSet, Value, World};
use std::collections::{BTreeMap, HashMap};

fn ids(list: &[u32]) -> Value {
    Value::array(list.iter().map(|&id| {
        if id == u32::MAX {
            Value::from(-1)
        } else {
            id.into()
        }
    }))
}

fn sparse(set: &SparseSet) -> Value {
    let length = set
        .dense
        .iter()
        .filter(|&&id| id != u32::MAX)
        .max()
        .map_or(0, |&id| id + 1);
    Value::array((0..length).map(|id| Value::Number(set.index(id).map_or(-1.0, |at| at as f64))))
}

fn serialize_set(set: &SparseSet) -> Value {
    Value::object([("dense", ids(&set.dense)), ("sparse", sparse(set))])
}

fn serialize_query(q: &Query) -> Value {
    Value::object([
        ("queryKey", q.query_key.clone().into()),
        (
            "generations",
            Value::array(q.generations.iter().map(|&g| Value::Number(g as f64))),
        ),
        (
            "masks",
            Value::object(q.masks.iter().map(|(k, &m)| (k.to_string(), m.into()))),
        ),
        ("dense", ids(&q.members.dense)),
        ("sparse", sparse(&q.members)),
        ("toRemove", serialize_set(&q.to_remove)),
    ])
}

fn entity(eid: u32, components: Value) -> Value {
    Value::object([("entityId", eid.into()), ("components", components)])
}

impl World {
    fn json_entities(&self, memo: &mut HashMap<usize, Object>) -> Vec<Value> {
        let mut entities = Vec::with_capacity(self.entities.dense.len());
        for &eid in &self.entities.dense {
            let mut components = Vec::new();
            for &cid in &self.order {
                if !self.has_component(cid, eid) {
                    continue;
                }
                let schema = &self.schemas[cid];
                let c = self.components[cid].as_ref().unwrap();
                let fields =
                    c.store
                        .columns
                        .iter()
                        .zip(&schema.fields)
                        .filter_map(|(col, field)| {
                            if eid as usize >= col.capacity() {
                                return None;
                            }
                            let value = col.read(eid);
                            if value == Value::Undefined {
                                return None;
                            }
                            // A fixed view is already an independent copy. Memoizing
                            // that temporary can conflate subsequently reused addresses.
                            let copy = if col.is_fixed() {
                                value
                            } else {
                                value.clone_shared(memo)
                            };
                            Some((field.name.clone(), copy))
                        });
                components.push((schema.name.clone(), Value::object(fields)));
            }
            entities.push(entity(eid, Value::assigned_object(components)));
        }
        entities
    }

    fn leftovers(&self, memo: &mut HashMap<usize, Object>) -> Result<(Vec<Value>, Vec<Value>)> {
        let mut residual = BTreeMap::new();
        let mut unset = Vec::new();
        for &cid in &self.order {
            let schema = &self.schemas[cid];
            let c = self.components[cid].as_ref().unwrap();
            for (col, field) in c.store.columns.iter().zip(&schema.fields) {
                for eid in 0..self.entity_cursor {
                    if self.entity_exists(eid) && self.has_component(cid, eid) {
                        if field.default.is_some() && col.raw(eid) == Some(&Value::Undefined) {
                            unset.push(Value::array([
                                eid.into(),
                                schema.name.clone().into(),
                                field.name.clone().into(),
                            ]));
                        }
                        continue;
                    }
                    let value = if eid as usize >= col.capacity() {
                        Value::Undefined
                    } else if col.is_fixed() {
                        if (0..col.length()).all(|i| col.get(eid, i).to_bits() == 0) {
                            continue;
                        }
                        col.read(eid)
                    } else if col.kind().is_some() {
                        let n = col.number(eid);
                        if n.to_bits() == 0 {
                            continue;
                        }
                        n.into()
                    } else {
                        let value = col.read(eid);
                        if value == Value::Undefined {
                            continue;
                        }
                        value.clone_shared(memo)
                    };
                    let components = residual
                        .entry(eid)
                        .or_insert_with(|| Value::from(Node::Object(vec![])));
                    if schema.name == "__proto__" {
                        continue;
                    }
                    let data = components
                        .get(&schema.name)
                        .unwrap_or_else(|| Node::Object(vec![]).into());
                    data.set(&field.name, value)?;
                    components.set(&schema.name, data)?;
                }
            }
        }
        Ok((
            residual
                .into_iter()
                .map(|(id, components)| entity(id, components))
                .collect(),
            unset,
        ))
    }

    /// Capture a detached world graph. Use Value::stringify only for JSON text transport.
    pub fn serialize_json(&mut self) -> Result<Value> {
        self.tracking.resend();
        let mut memo = HashMap::new();
        let entities = self.json_entities(&mut memo);
        let (residual, unset) = self.leftovers(&mut memo)?;
        let paths = SharedPaths::find(entities.iter().chain(&residual));
        let mut fields = vec![
            ("frame", Value::Number(self.frame)),
            ("entitySparseSet", serialize_set(&self.entities)),
            ("removed", ids(&self.removed)),
            ("entities", Value::from(entities)),
        ];
        if !residual.is_empty() {
            fields.push(("residual", residual.into()));
        }
        if !unset.is_empty() {
            fields.push(("unset", unset.into()));
        }
        if let Some(paths) = paths {
            fields.push(("shared", paths));
        }
        let layout = Value::array(self.order.iter().map(|&cid| {
            let (generation, bitflag) = self.component_layout(cid);
            Value::array([
                self.schemas[cid].name.clone().into(),
                Value::object([
                    ("generationId", Value::Number(generation as f64)),
                    ("bitflag", bitflag.into()),
                ]),
            ])
        }));
        fields.extend([
            ("entityCursor", self.entity_cursor.into()),
            ("size", self.size.into()),
            ("bitflag", self.bitflag.into()),
            ("componentMap", layout),
            (
                "queryMap",
                Value::assigned_object(
                    self.queries
                        .iter()
                        .map(|q| (q.name.clone(), serialize_query(q))),
                ),
            ),
        ]);
        if self
            .queries
            .iter()
            .any(|q| q.name.parse::<f64>().is_ok_and(|n| js_number(n) == q.name))
        {
            fields.push((
                "queryOrder",
                Value::array(self.queries.iter().map(|q| q.name.clone().into())),
            ));
        }
        fields.push((
            "dirtyQueries",
            Value::array(
                self.queries
                    .iter()
                    .filter(|q| q.dirty)
                    .map(|q| q.name.clone().into()),
            ),
        ));
        Ok(Value::object(fields))
    }
}
