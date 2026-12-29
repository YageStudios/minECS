use crate::{FieldHandle, Result, Scalar, Schema, Store, Value, World, WorldComponent};

const READ_ONLY_TYPE: &str = "Cannot assign to read only property 'type' of object '#<Object>'";

/// Like a component accessor, this address continues to refer to the same slot
/// after removal, reload or id reuse. Resolve it against its original world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accessor {
    /// Frozen registry index. A load may change the corresponding mask bit.
    pub component: usize,
    /// Slot address. Reusing an entity id changes which entity this handle observes.
    pub entity: u32,
}

impl Accessor {
    /// Capture a shallow object, including the component type name.
    pub fn snapshot(self, world: &mut World) -> Result<Value> {
        world.snapshot_component(self.component, self.entity)
    }

    /// Use accessor conversions and track returned mutable values for the next delta.
    pub fn read(self, world: &mut World, field: usize) -> Result<Value> {
        world.read(self.component, self.entity, field)
    }

    /// Assign through the accessor, including fixed-array prefix copy semantics.
    pub fn write(self, world: &mut World, field: usize, value: &Value) -> Result<()> {
        world.write(self.component, self.entity, field, value)
    }

    /// Read a property by name, including the implicit component name on tags.
    pub fn read_named(self, world: &mut World, name: &str) -> Result<Value> {
        world.component(self.component)?;
        let schema = world.schema(self.component);
        if name == "type" {
            return Ok(schema.name.clone().into());
        }
        match schema.field_index(name) {
            Some(field) => self.read(world, field),
            None => Ok(Value::Undefined),
        }
    }

    /// Assign a property by name. The component name is always read-only.
    pub fn write_named(self, world: &mut World, name: &str, value: &Value) -> Result<()> {
        world.component(self.component)?;
        if name == "type" {
            return Err(READ_ONLY_TYPE.into());
        }
        let field = world
            .schema(self.component)
            .field_index(name)
            .ok_or_else(|| format!("Cannot add property {name}, object is not extensible"))?;
        self.write(world, field, value)
    }
}

impl World {
    /// Resolves even definitions excluded from this world at construction.
    pub fn component_id(&self, name: &str) -> Result<usize> {
        self.schemas
            .binary_search_by(|s| crate::registry::compare_names(&s.name, name))
            .map_err(|_| format!("minECS - component {name} is not registered in this world"))
    }

    /// Registered component ids in the current serialization order.
    pub fn component_list(&self) -> &[usize] {
        &self.order
    }
    /// Descriptor for a known registry id, even if its store was excluded.
    pub fn schema(&self, cid: usize) -> &Schema {
        &self.schemas[cid]
    }
    /// Look up a registered store, with a diagnostic for excluded components.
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
    /// Return the generation and bit of a registered component. These can move on load.
    pub fn component_layout(&self, cid: usize) -> (usize, u32) {
        let component = self.components[cid].as_ref().expect("registered component");
        (component.generation, component.bitflag)
    }
    /// Check whether this world allocated the component's columns.
    pub fn is_component_registered(&self, cid: usize) -> bool {
        self.components.get(cid).is_some_and(Option::is_some)
    }
    /// Check a public type name against this world's selected component subset.
    pub fn is_component_registered_by_name(&self, name: &str) -> bool {
        self.component_id(name)
            .is_ok_and(|id| self.is_component_registered(id))
    }

    /// Allocate a previously excluded component in the next local mask slot.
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
            store: Store::for_world(schema, self.size as usize, self.capacity as usize)?,
            queries,
        });
        self.order.push(cid);
        self.index_component_bit(cid);
        self.bitflag *= 2;
        if self.bitflag >= 1 << 31 {
            self.bitflag = 1;
            self.masks.push(vec![0; self.size as usize]);
        }
        Ok(())
    }

    /// Read the mask directly. A disabled component may still be in a query.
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
        let schema = &self.schemas[cid];
        if schema.needs_full_validation() {
            let input = Value::object(
                schema
                    .fields
                    .iter()
                    .zip(values)
                    .map(|(field, &number)| (field.name.clone(), Value::Number(number))),
            );
            return self.add_component(cid, eid, &input, true);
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

    /// Clear only the membership bit. Keep values and query membership intact.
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

    /// Schedule query exits and dispatch cleanup without clearing the underlying slot.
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

    /// Bind a registered type to a slot, independently of current membership.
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
            return Ok(if eid as usize >= col.capacity() {
                Value::Undefined
            } else {
                col.number(eid).into()
            });
        }
        Ok(col.read(eid))
    }

    /// Read a field as a JS value. Fixed arrays and dynamic objects can alias live data.
    pub fn read(&mut self, cid: usize, eid: u32, field: usize) -> Result<Value> {
        self.component(cid)?;
        if self.schemas[cid].is_type_column(field) {
            return Ok(self.schemas[cid].name.clone().into());
        }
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

    /// Apply accessor conversion without repeating schema validation.
    pub fn write(&mut self, cid: usize, eid: u32, field: usize, value: &Value) -> Result<()> {
        self.component(cid)?;
        if self.schemas[cid].is_type_column(field) {
            return Err(READ_ONLY_TYPE.into());
        }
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
    // Inlining these two methods lets generated constant addresses participate
    // in loop optimization even when the caller is in another crate.
    #[inline(always)]
    pub fn number(&self, cid: usize, eid: u32, field: usize) -> f64 {
        self.components[cid].as_ref().unwrap().store.columns[field].number(eid)
    }
    /// Store a JS number with the column's conversion and mark it for delta consumers.
    #[inline(always)]
    pub fn set_number(&mut self, cid: usize, eid: u32, field: usize, value: f64) {
        self.components[cid].as_mut().unwrap().store.columns[field].set_number(eid, value);
        self.tracking.mark(cid, field, eid);
    }
    /// Load a scalar from a valid slot. Resolve the handle against this registry first.
    #[inline]
    pub fn get<T: Scalar>(&self, key: FieldHandle<T>, eid: u32) -> T {
        T::from_number(self.number(key.component, eid, key.field))
    }
    /// Write an already converted native scalar. Use `set_number` for JS numeric coercion.
    #[inline]
    pub fn set<T: Scalar>(&mut self, key: FieldHandle<T>, eid: u32, value: T) {
        self.set_number(key.component, eid, key.field, value.to_number());
    }

    /// Inspect a fixed array without marking it for deltas. Excess indices
    /// return NaN. Use [Self::read_element] for a TypeScript accessor read.
    pub fn element(&self, cid: usize, eid: u32, field: usize, index: usize) -> f64 {
        self.components[cid].as_ref().unwrap().store.columns[field].get(eid, index)
    }

    /// Read a fixed numeric field as `world(C, eid).field[index]` without
    /// creating a view. Even reading an absent element marks the array,
    /// because the TypeScript getter exposes a mutable view to the caller.
    pub fn read_element(
        &mut self,
        cid: usize,
        eid: u32,
        field: usize,
        index: usize,
    ) -> Result<Option<f64>> {
        let col = self.component(cid)?.store.columns.get(field);
        let Some(col) = col.filter(|c| c.is_fixed() && (eid as usize) < c.capacity()) else {
            return Err(format!(
                "Cannot read properties of undefined (reading '{index}')"
            ));
        };
        let result = (index < col.length()).then(|| col.get(eid, index));
        self.tracking.mark(cid, field, eid);
        Ok(result)
    }

    /// Store an element of a fixed array and notify consumers. Excess indices are ignored.
    pub fn set_element(&mut self, cid: usize, eid: u32, field: usize, index: usize, value: f64) {
        self.components[cid].as_mut().unwrap().store.columns[field].set(eid, index, value);
        self.tracking.mark(cid, field, eid);
    }

    /// Shallow component projection. Nested objects and live fixed-array views remain shared.
    pub fn snapshot_component(&mut self, cid: usize, eid: u32) -> Result<Value> {
        let count = self.component(cid)?.store.columns.len();
        let mut entries = Vec::with_capacity(count + 1);
        for field in 0..count {
            if self.schemas[cid].is_type_column(field) {
                continue;
            }
            let value = self.read(cid, eid, field)?;
            entries.push((self.schemas[cid].fields[field].name.clone(), value));
        }
        entries.push((
            "type".to_owned(),
            Value::String(self.schemas[cid].name.clone()),
        ));
        Ok(Value::object(entries))
    }

    /// Project all enabled components of a live entity in world registration order.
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
        Ok(Value::assigned_object(values))
    }

    /// Project every live entity. Integer keys follow JavaScript object enumeration order.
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
