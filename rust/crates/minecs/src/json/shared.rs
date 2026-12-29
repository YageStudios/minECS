use super::load::{array, entries, number, string};
use crate::{Node, Result, Value, World};
use std::collections::HashMap;

/// JSON text loses object identity. Remember paths in order of the second
/// occurrence, which is also the insertion order of the reference's Map.
#[derive(Default)]
pub(super) struct SharedPaths {
    first: HashMap<usize, Option<Vec<Value>>>,
    indices: HashMap<usize, usize>,
    groups: Vec<Vec<Value>>,
    hit: bool,
}

impl SharedPaths {
    pub fn find<'a>(entities: impl Iterator<Item = &'a Value>) -> Option<Value> {
        let mut paths = Self::default();
        for entity in entities {
            let eid = entity.get("entityId").unwrap();
            for (name, data) in entries(&entity.get("components").unwrap()).unwrap() {
                for (key, value) in entries(&data).unwrap() {
                    if matches!(value, Value::Object(_)) {
                        paths.visit(
                            &value,
                            Some(vec![eid.clone(), name.clone().into(), key.into()]),
                        );
                    }
                }
            }
        }
        paths
            .hit
            .then(|| Value::array(paths.groups.into_iter().map(Value::from)))
    }

    fn visit(&mut self, value: &Value, path: Option<Vec<Value>>) {
        let Value::Object(object) = value else { return };
        let id = object.id();
        if let Some(first) = self.first.get(&id) {
            self.hit = true;
            let Some(current) = &path else { return };
            if let Some(known) = first {
                let index = *self.indices.entry(id).or_insert_with(|| {
                    self.groups.push(vec![Value::array(known.clone())]);
                    self.groups.len() - 1
                });
                self.groups[index].push(Value::array(current.clone()));
                return;
            }
        }
        self.first.insert(id, path.clone());
        let child = |step: Value| {
            path.clone().map(|mut p| {
                p.push(step);
                p
            })
        };
        match &*object.read() {
            Node::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.visit(item, child((i as u32).into()));
                }
            }
            Node::Object(fields) => {
                for (key, item) in fields {
                    self.visit(item, child(key.to_string().into()));
                }
            }
            Node::Set(items) => {
                for item in items {
                    self.visit(item, None);
                }
            }
            Node::Map(pairs) => {
                for (key, item) in pairs {
                    self.visit(key, None);
                    self.visit(item, None);
                }
            }
            Node::Projected { source, .. } => self.visit(source, None),
            Node::Typed(_) | Node::Date(_) => {}
        }
    }
}

impl World {
    pub(super) fn link_shared(&mut self, shared: &Value) -> Result<()> {
        for group in array(shared)? {
            let mut source = None;
            for path in array(&group)? {
                let parts = array(&path)?;
                let [entity, name, key, rest @ ..] = &parts[..] else {
                    return Err("minECS - invalid shared path".into());
                };
                let eid = number(entity)? as u32;
                let Ok(cid) = self.component_id(string(name)?) else {
                    break;
                };
                let Some(field) = self.schema(cid).field_index(string(key)?) else {
                    break;
                };
                let Some(component) = self.components[cid].as_mut() else {
                    break;
                };
                let col = &mut component.store.columns[field];
                let mut value = col.read(eid);
                if let Some((last, parents)) = rest.split_last() {
                    let step = |v: &Value| match v {
                        Value::Number(n) => Ok(n.to_string()),
                        _ => string(v).map(str::to_owned),
                    };
                    for part in parents {
                        value = value.get(&step(part)?).unwrap_or_default();
                    }
                    let last = step(last)?;
                    if let Some(here) = value.get(&last) {
                        if let Some(source) = &source {
                            value.set(&last, Value::clone(source))?;
                        } else {
                            source = Some(here);
                        }
                    } else if source.is_none() {
                        break;
                    }
                } else if let Some(source) = &source {
                    col.replace(eid, source.clone())?;
                } else if value != Value::Undefined {
                    source = Some(value);
                } else {
                    break;
                }
            }
        }
        Ok(())
    }
}
