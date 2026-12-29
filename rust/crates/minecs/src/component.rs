use crate::{FieldHandle, Result, Scalar, Schema, Store, Value, World, WorldComponent};

/// Like a component accessor, this address continues to refer to the same slot
/// after removal, reload or id reuse. Resolve it against its original world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accessor {
    pub component: usize,
    pub entity: u32,
}

impl Accessor {
    pub fn snapshot(self, world: &mut World) -> Result<Value> {
        world.snapshot_component(self.component, self.entity)
    }

    pub fn read(self, world: &mut World, field: usize) -> Result<Value> {
        world.read(self.component, self.entity, field)
    }

    pub fn write(self, world: &mut World, field: usize, value: &Value) -> Result<()> {
        world.write(self.component, self.entity, field, value)
    }
}

impl World {
    /// Resolves even definitions excluded from this world at construction.
    pub fn component_id(&self, name: &str) -> Result<usize> {
        self.schemas
            .binary_search_by(|s| crate::registry::compare_names(&s.name, name))
            .map_err(|_| format!("minECS - component {name} is not registered in this world"))
    }

    pub fn component_list(&self) -> &[usize] {
        &self.order
    }
    pub fn schema(&self, cid: usize) -> &Schema {
        &self.schemas[cid]
    }
    pub fn component(&self, cid: usize) -> Result<&WorldComponent> {
        self.components
            .get(cid)
            .and_then(Option::as_ref)
            .ok_or_else(|| {
                let name = self.schemas.get(cid).map_or("undefined", |s| &s.name);
                let known = match self.order.len() {
                    0 => "registered: none".to_string(),
                    n if n < 40 => format!(
                        "registered: {}",
                        self.order
                            .iter()
                            .map(|&id| self.schemas[id].name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    n => format!("{n} registered"),
                };
                format!("minECS - component {name} is not registered in this world ({known})")
            })
    }
    pub fn component_layout(&self, cid: usize) -> (usize, u32) {
        let component = self.components[cid].as_ref().expect("registered component");
        (component.generation, component.bitflag)
    }
    pub fn is_component_registered(&self, cid: usize) -> bool {
        self.components.get(cid).is_some_and(Option::is_some)
    }
    pub fn is_component_registered_by_name(&self, name: &str) -> bool {
        self.component_id(name)
            .is_ok_and(|id| self.is_component_registered(id))
    }

    pub fn register_component(&mut self, cid: usize) -> Result<()> {
        if self.is_component_registered(cid) {
            return Ok(());
        }
        if self.worker_events.is_some() {
            self.component(cid)?;
        }
        let schema = self
            .schemas
            .get(cid)
            .ok_or("minECS - Cannot register null or undefined component")?;
        let queries = self
            .queries
            .iter()
            .enumerate()
            .filter(|(_, q)| q.query_key.split('|').any(|s| s == schema.name))
            .map(|(i, _)| i)
            .collect();
        self.components[cid] = Some(WorldComponent {
            generation: self.masks.len() - 1,
            bitflag: self.bitflag,
            store: Store::new(schema, self.capacity as usize)?,
            queries,
        });
        self.order.push(cid);
        self.bitflag *= 2;
        if self.bitflag >= 1 << 31 {
            self.bitflag = 1;
            self.masks.push(vec![0; self.size as usize]);
        }
        Ok(())
    }

    pub fn has_component(&self, cid: usize, eid: u32) -> bool {
        let Some(Some(c)) = self.components.get(cid) else {
            return false;
        };
        self.masks[c.generation]
            .get(eid as usize)
            .is_some_and(|m| m & c.bitflag != 0)
    }

    /// Validation is skipped when membership already exists. Pass Value::Undefined
    /// for no overrides. With reset=false absent fields without defaults survive.
    pub fn add_component(
        &mut self,
        cid: usize,
        eid: u32,
        overrides: &Value,
        reset: bool,
    ) -> Result<()> {
        if !self.begin_add(cid, eid)? {
            return Ok(());
        }
        let c = self.components[cid].as_mut().unwrap();
        let input = c.store.prepare(&self.schemas[cid], eid, overrides)?;
        // A fixed-array copy can fail after earlier fields have changed.
        for field in 0..c.store.columns.len() {
            self.tracking.mark(cid, field, eid);
        }
        c.store
            .write_prepared(&self.schemas[cid], eid, input, reset)?;
        self.join_component(cid, eid)
    }

    /// Add a complete row of numeric scalars in physical column order.
    /// Generated constructors can pass a stack array instead of allocating a
    /// property bag. Arithmetic inputs are JS numbers, converted on storage.
    /// Use [Self::add_component] for missing fields, booleans, arrays or objects.
    pub fn add_numbers(&mut self, cid: usize, eid: u32, values: &[f64]) -> Result<()> {
        if !self.begin_add(cid, eid)? {
            return Ok(());
        }
        let columns = &mut self.components[cid].as_mut().unwrap().store.columns;
        if columns.len() != values.len()
            || columns
                .iter()
                .any(|col| col.length() != 1 || col.is_fixed() || col.is_boolean())
        {
            return Err(format!(
                "minECS - expected a complete row of numeric scalars for {}",
                self.schemas[cid].name
            ));
        }
        for (field, (column, &value)) in columns.iter_mut().zip(values).enumerate() {
            column.set_number(eid, value);
            self.tracking.mark(cid, field, eid);
        }
        self.join_component(cid, eid)
    }

    fn begin_add(&mut self, cid: usize, eid: u32) -> Result<bool> {
        self.require_entity(eid)?;
        if !self.is_component_registered(cid) {
            self.register_component(cid)?;
        }
        Ok(!self.has_component(cid, eid))
    }

    fn join_component(&mut self, cid: usize, eid: u32) -> Result<()> {
        let c = self.components[cid].as_ref().unwrap();
        self.masks[c.generation][eid as usize] |= c.bitflag;
        self.tracking.mark_mask(eid);
        self.update_queries(cid, eid)
    }

    pub fn disable_component(&mut self, cid: usize, eid: u32) -> Result<()> {
        self.require_entity(eid)?;
        if !self.has_component(cid, eid) {
            return Ok(());
        }
        let (generation, bit) = self.component_layout(cid);
        self.masks[generation][eid as usize] &= !bit;
        self.tracking.mark_mask(eid);
        if let Some(ids) = &mut self.stale {
            ids.insert(eid);
        }
        Ok(())
    }

    pub fn remove_component(&mut self, cid: usize, eid: u32) -> Result<()> {
        self.require_entity(eid)?;
        if !self.has_component(cid, eid) {
            return Ok(());
        }
        let c = self.components[cid].as_ref().unwrap();
        self.masks[c.generation][eid as usize] &= !c.bitflag;
        for field in 0..c.store.columns.len() {
            self.tracking.mark(cid, field, eid);
        }
        self.tracking.mark_mask(eid);
        self.update_queries(cid, eid)
    }

    pub fn accessor(&self, cid: usize, eid: u32) -> Result<Accessor> {
        self.component(cid)?;
        Ok(Accessor {
            component: cid,
            entity: eid,
        })
    }

    /// Direct store inspection bypasses delta tracking. Use read for mutable values.
    pub fn read_raw(&self, cid: usize, eid: u32, field: usize) -> Result<Value> {
        let c = self.component(cid)?;
        let Some(col) = c.store.columns.get(field) else {
            return Ok(Value::Undefined);
        };
        if col.kind().is_some() && !col.is_fixed() {
            return Ok(if eid >= self.capacity {
                Value::Undefined
            } else {
                col.number(eid).into()
            });
        }
        Ok(col.read(eid))
    }

    pub fn read(&mut self, cid: usize, eid: u32, field: usize) -> Result<Value> {
        self.component(cid)?;
        let value = self.components[cid]
            .as_mut()
            .unwrap()
            .store
            .columns
            .get_mut(field)
            .map_or(Value::Undefined, |col| col.read_live(eid));
        if matches!(value, Value::Object(_)) {
            self.tracking.mark(cid, field, eid);
        }
        Ok(value)
    }

    pub fn write(&mut self, cid: usize, eid: u32, field: usize, value: &Value) -> Result<()> {
        self.component(cid)?;
        let c = self.components[cid].as_mut().unwrap();
        let column = c
            .store
            .columns
            .get_mut(field)
            .ok_or("minECS - unknown component field")?;
        column.write(eid, value)?;
        self.tracking.mark(cid, field, eid);
        Ok(())
    }

    /// Numeric fast paths require the appropriate column kind and an allocated slot.
    #[inline]
    pub fn number(&self, cid: usize, eid: u32, field: usize) -> f64 {
        self.components[cid].as_ref().unwrap().store.columns[field].number(eid)
    }
    #[inline]
    pub fn set_number(&mut self, cid: usize, eid: u32, field: usize, value: f64) {
        self.components[cid].as_mut().unwrap().store.columns[field].set_number(eid, value);
        self.tracking.mark(cid, field, eid);
    }
    #[inline]
    pub fn get<T: Scalar>(&self, key: FieldHandle<T>, eid: u32) -> T {
        T::from_number(self.number(key.component, eid, key.field))
    }
    #[inline]
    pub fn set<T: Scalar>(&mut self, key: FieldHandle<T>, eid: u32, value: T) {
        self.set_number(key.component, eid, key.field, value.to_number());
    }

    pub fn element(&self, cid: usize, eid: u32, field: usize, index: usize) -> f64 {
        self.components[cid].as_ref().unwrap().store.columns[field].get(eid, index)
    }
    pub fn set_element(&mut self, cid: usize, eid: u32, field: usize, index: usize, value: f64) {
        self.components[cid].as_mut().unwrap().store.columns[field].set(eid, index, value);
        self.tracking.mark(cid, field, eid);
    }

    pub fn snapshot_component(&mut self, cid: usize, eid: u32) -> Result<Value> {
        let count = self.component(cid)?.store.columns.len();
        let mut entries = Vec::with_capacity(count + 1);
        for field in 0..count {
            let value = self.read(cid, eid, field)?;
            entries.push((self.schemas[cid].fields[field].name.clone(), value));
        }
        entries.push((
            "type".to_owned(),
            Value::String(self.schemas[cid].name.clone()),
        ));
        Ok(Value::object(entries))
    }

    pub fn snapshot_entity(&mut self, eid: u32) -> Result<Value> {
        self.require_entity(eid)?;
        let mut values = Vec::new();
        for i in 0..self.order.len() {
            let cid = self.order[i];
            if self.has_component(cid, eid) {
                values.push((
                    self.schemas[cid].name.clone(),
                    self.snapshot_component(cid, eid)?,
                ));
            }
        }
        Ok(Value::object(values))
    }

    pub fn snapshot(&mut self) -> Value {
        let mut entries = Vec::with_capacity(self.entities.dense.len());
        for i in 0..self.entities.dense.len() {
            let eid = self.entities.dense[i];
            entries.push((
                eid.to_string(),
                self.snapshot_entity(eid).expect("live entity"),
            ));
        }
        Value::object(entries)
    }
}
