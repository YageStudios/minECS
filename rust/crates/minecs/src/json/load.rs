use crate::{Header, LayoutEntry, Node, QueryData, Result, Value, World};
use std::collections::HashMap;

pub(super) fn array(value: &Value) -> Result<Vec<Value>> {
    if let Value::Object(o) = value {
        if let Node::Array(items) = &*o.read() {
            return Ok(items.clone());
        }
    }
    Err("minECS - expected array in JSON payload".into())
}

pub(super) fn entries(value: &Value) -> Result<Vec<(String, Value)>> {
    if let Value::Object(o) = value {
        if let Node::Object(fields) = &*o.read() {
            return Ok(fields
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect());
        }
    }
    Err("minECS - expected object in JSON payload".into())
}

pub(super) fn string(value: &Value) -> Result<&str> {
    if let Value::String(s) = value {
        return Ok(s);
    }
    Err("minECS - expected string in JSON payload".into())
}

pub(super) fn number(value: &Value) -> Result<f64> {
    if let Value::Number(n) = value {
        return Ok(*n);
    }
    Err("minECS - expected number in JSON payload".into())
}

pub(super) fn uint(value: &Value, key: &str) -> Result<u32> {
    let n = number(&required(value, key)?)?;
    if n != n as u32 as f64 {
        return Err(format!("minECS - invalid {key}"));
    }
    Ok(n as u32)
}

fn required(value: &Value, key: &str) -> Result<Value> {
    value
        .get(key)
        .ok_or_else(|| format!("minECS - missing {key} in JSON payload"))
}

fn ids(value: &Value, key: &str) -> Result<Vec<u32>> {
    array(&required(value, key)?)?
        .iter()
        .map(|v| {
            let n = number(v)?;
            if n == -1.0 {
                return Ok(u32::MAX);
            }
            if n != n as u32 as f64 {
                return Err(format!("minECS - invalid {key} id"));
            }
            Ok(n as u32)
        })
        .collect()
}

fn names(value: &Value) -> Result<Vec<String>> {
    array(value)?
        .iter()
        .map(|v| string(v).map(str::to_owned))
        .collect()
}

fn header(value: &Value) -> Result<Header> {
    let mut h = Header {
        size: uint(value, "size")?,
        entity_cursor: uint(value, "entityCursor")?,
        bitflag: uint(value, "bitflag")?,
        frame: number(&required(value, "frame")?)?,
        dense: ids(&required(value, "entitySparseSet")?, "dense")?,
        removed: ids(value, "removed")?,
        dirty: names(&required(value, "dirtyQueries")?)?,
        ..Default::default()
    };
    for row in array(&required(value, "componentMap")?)? {
        let meta = required(&row, "1")?;
        h.layout.push(LayoutEntry {
            name: string(&required(&row, "0")?)?.into(),
            bitflag: uint(&meta, "bitflag")?,
            generation: uint(&meta, "generationId")? as usize,
        });
    }
    let queries = required(value, "queryMap")?;
    let order = if let Some(order) = value.get("queryOrder") {
        names(&order)?
    } else {
        entries(&queries)?
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    for name in order {
        let q = required(&queries, &name)?;
        let mut data = QueryData {
            name,
            query_key: string(&required(&q, "queryKey")?)?.into(),
            dense: ids(&q, "dense")?,
            to_remove_dense: ids(&required(&q, "toRemove")?, "dense")?,
            generations: ids(&q, "generations")?
                .into_iter()
                .map(|n| n as usize)
                .collect(),
            ..Default::default()
        };
        for (key, mask) in entries(&required(&q, "masks")?)? {
            data.masks.insert(
                key.parse().map_err(|_| "minECS - invalid generation")?,
                number(&mask)? as u32,
            );
        }
        h.queries.push(data);
    }
    Ok(h)
}

fn array_like(value: Value, length: usize) -> Result<Value> {
    let Value::Object(object) = &value else {
        return Ok(Value::array([]));
    };
    let Node::Object(fields) = &*object.read() else {
        return Ok(value.clone());
    };
    let mut items = Vec::new();
    for (key, element) in fields {
        let Some(i) = crate::value::index_key(key) else {
            continue;
        };
        if i >= length {
            return Err("offset is out of bounds".into());
        }
        if items.len() <= i {
            items.resize(i + 1, Value::Undefined);
        }
        items[i] = element.clone();
    }
    Ok(Value::array(items))
}

impl World {
    fn load_rows(
        &mut self,
        rows: &Value,
        live: bool,
        memo: &mut HashMap<usize, crate::Object>,
    ) -> Result<()> {
        for entity in array(rows)? {
            let eid = uint(&entity, "entityId")?;
            if live {
                self.require_entity(eid)?;
            }
            if eid >= self.capacity {
                return Err("minECS - entity id outside of the world".into());
            }
            for (name, data) in entries(&required(&entity, "components")?)? {
                let cid = self.component_id(&name)?;
                let new = live && !self.has_component(cid, eid);
                let c = self.components[cid].as_mut().ok_or_else(|| {
                    format!("minECS - component {name} is not registered in this world")
                })?;
                if new {
                    // TS loads the defaults *before* writing payload fields.
                    // This can reject a required field despite its presence below.
                    let schema = &self.schemas[cid];
                    let defaults = c.store.prepare(schema, eid, &Value::Undefined)?;
                    // A later load error preserves dirty marks for earlier rows.
                    for field in 0..c.store.columns.len() {
                        self.tracking.mark(cid, field, eid);
                    }
                    c.store.write_prepared(schema, eid, defaults, true)?;
                    self.masks[c.generation][eid as usize] |= c.bitflag;
                    self.tracking.mark_mask(eid);
                }
                for (key, value) in entries(&data)? {
                    let field = self.schemas[cid]
                        .field_index(&key)
                        .ok_or_else(|| format!("minECS - unknown field {name}.{key}"))?;
                    let col = &mut c.store.columns[field];
                    let value = if col.is_fixed() {
                        array_like(value, col.length())?
                    } else {
                        value.clone_shared(memo)
                    };
                    col.replace(eid, value)?;
                }
            }
        }
        Ok(())
    }

    /// Load an in-memory JSON world, including optional residual rows and shared paths.
    pub fn load_json(&mut self, value: &Value) -> Result<()> {
        self.assert_fits(uint(value, "size")?)?;
        let h = header(value)?;
        self.apply_header(&h, false)?;
        self.received = None;
        let mut memo = HashMap::new();
        self.load_rows(&required(value, "entities")?, true, &mut memo)?;
        if let Some(residual) = value.get("residual") {
            self.load_rows(&residual, false, &mut memo)?;
        }
        if let Some(unset) = value.get("unset") {
            for row in array(&unset)? {
                let eid = uint(&row, "0")?;
                let cid = self.component_id(string(&required(&row, "1")?)?)?;
                let field = self.schemas[cid]
                    .field_index(string(&required(&row, "2")?)?)
                    .ok_or("minECS - invalid unset key")?;
                let c = self.components[cid]
                    .as_mut()
                    .ok_or("minECS - invalid unset component")?;
                c.store.columns[field].replace(eid, Value::Undefined)?;
            }
        }
        if let Some(shared) = value.get("shared") {
            self.link_shared(&shared)?;
        }
        let rebuild = self.restore_queries(&h, false);
        self.recompute_unseen_queries(&h);
        if rebuild {
            self.rebuild_query_links()?;
        }
        self.tracking.resync();
        Ok(())
    }
}
