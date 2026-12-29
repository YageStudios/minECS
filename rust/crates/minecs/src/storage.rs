//! Structure-of-arrays component storage and typed field addresses.

mod column;
mod handle;
mod layout;
mod typed;
pub use column::Column;
pub use handle::{ComponentHandle, FieldHandle, Scalar};
pub use layout::{RawField, RawLayout};
pub use typed::{NumericType, TypedArray};

use crate::{Node, PropertyName, Result, Schema, Value};
use std::cell::Ref;

type Entries<'a> = Ref<'a, [(PropertyName, Value)]>;
// Keep the common two-to-eight-field permutation on the stack. Wider
// unordered rows use general validation, and ordered rows have no limit.
const INLINE_ORDER: usize = 8;

pub(crate) enum Prepared<'a> {
    Defaults,
    Overrides(Value),
    Ordered(Entries<'a>),
    Reordered(Entries<'a>, [u8; INLINE_ORDER]),
}

impl<'a> Prepared<'a> {
    #[inline]
    fn complete_scalars(schema: &Schema, input: &'a Value) -> Option<Self> {
        let Value::Object(object) = input else {
            return None;
        };
        if schema.needs_full_validation() {
            return None;
        }
        let entries = Ref::filter_map(object.read(), |node| match node {
            Node::Object(entries) if entries.len() == schema.fields.len() => {
                Some(entries.as_slice())
            }
            _ => None,
        })
        .ok()?;
        if entries
            .iter()
            .zip(&schema.fields)
            .all(|((key, value), field)| key == field.name.as_str() && field.accepts_scalar(value))
        {
            return Some(Self::Ordered(entries));
        }
        if entries.len() > INLINE_ORDER {
            return None;
        }
        let mut order = [0; INLINE_ORDER];
        for (slot, field) in order.iter_mut().zip(&schema.fields) {
            let index = entries
                .iter()
                .position(|(key, _)| key == field.name.as_str())?;
            if !field.accepts_scalar(&entries[index].1) {
                return None;
            }
            *slot = index as u8;
        }
        Some(Self::Reordered(entries, order))
    }
}

/// Every component has its own store, including empty tags. Stores are local
/// to a world. Removing membership alone never clears the underlying values.
#[derive(Clone, Debug)]
pub struct Store {
    /// One physical property per column, indexed by the schema's field index.
    pub columns: Vec<Column>,
    capacity: usize,
    defaults: Option<Vec<Option<Value>>>,
    layout: Option<RawLayout>,
}

impl Store {
    /// Build typed and dynamic columns and prepare the empty-override validation result.
    pub fn new(schema: &Schema, capacity: usize) -> Result<Self> {
        Self::for_world(schema, capacity, capacity)
    }

    // A late registration uses the current size for TypedArrays. Dynamic
    // JS arrays can still grow back to the original world's full capacity.
    pub(crate) fn for_world(schema: &Schema, size: usize, capacity: usize) -> Result<Self> {
        let columns = schema
            .fields
            .iter()
            .map(|field| {
                let slots = if field.kind.numeric().is_some() {
                    size
                } else {
                    capacity
                };
                Column::new(&field.kind, slots)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            columns,
            capacity,
            defaults: schema.defaults(),
            layout: None,
        })
    }

    /// Logical slot limit. Late-registered typed columns can be shorter after a load.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
    /// Whether membership needs no property storage.
    pub fn is_tag(&self) -> bool {
        self.layout
            .as_ref()
            .map_or_else(|| self.columns.is_empty(), |l| l.tag)
    }

    /// Validate before resetting. A too-long TypedArray assignment is a
    /// separate write error: earlier columns may already have been updated.
    pub fn add(&mut self, schema: &Schema, eid: u32, overrides: &Value, reset: bool) -> Result<()> {
        let input = self.prepare(schema, eid, overrides)?;
        self.write_prepared(schema, eid, input, reset)
    }

    // Invalid overrides do not mark columns dirty. World marks them only
    // after this phase succeeds, before potentially fallible array writes.
    pub(crate) fn prepare<'a>(
        &self,
        schema: &Schema,
        eid: u32,
        overrides: &'a Value,
    ) -> Result<Prepared<'a>> {
        if eid as usize >= self.capacity {
            return Err("minECS - entity does not exist in the world.".into());
        }
        // A required dynamic "type" can reject input despite owning no column.
        if self.is_tag() && !schema.needs_full_validation() {
            return Ok(Prepared::Defaults);
        }
        if self.layout.is_some() {
            return Err("minECS - raw store layout has no component schema".into());
        }
        if let Some(row) = Prepared::complete_scalars(schema, overrides) {
            return Ok(row);
        }
        let input = schema.prepare_overrides(overrides)?;
        let invalid = || {
            format!(
                "Invalid schema for component {} on entity {eid}",
                schema.name
            )
        };
        if let Some(input) = &input {
            let filled = schema.apply_defaults(input).map_err(|_| invalid())?;
            // A partial row may now be complete. Keep writes to the original
            // bag visible and never borrow it for a projected shallow copy.
            if filled && input.same(overrides) {
                if let Some(row) = Prepared::complete_scalars(schema, overrides) {
                    return Ok(row);
                }
            }
            if schema.validate_properties(input).is_err() {
                // A protected bag can reject a required default. As in
                // addComponent, retry on a plain shallow copy so retained
                // children still observe nested default writes.
                let Value::Object(original) = input else {
                    return Err(invalid());
                };
                if original.integrity().is_none() {
                    return Err(invalid());
                }
                let copy = original.read().clone().into();
                schema.validate(&copy).map_err(|_| invalid())?;
                return Ok(Prepared::Overrides(copy));
            }
        } else if self.defaults.is_none() {
            return Err(invalid());
        }

        Ok(input.map_or(Prepared::Defaults, Prepared::Overrides))
    }

    pub(crate) fn write_prepared(
        &mut self,
        schema: &Schema,
        eid: u32,
        input: Prepared<'_>,
        reset: bool,
    ) -> Result<()> {
        // These rows completely replace every field. Neither a reset nor
        // another property search is needed, even with shuffled input.
        match input {
            Prepared::Ordered(entries) => {
                for (column, (_, value)) in self.columns.iter_mut().zip(entries.iter()) {
                    column.initialize_scalar(eid, value)?;
                }
                return Ok(());
            }
            Prepared::Reordered(entries, order) => {
                for (column, index) in self.columns.iter_mut().zip(order) {
                    column.initialize_scalar(eid, &entries[index as usize].1)?;
                }
                return Ok(());
            }
            Prepared::Defaults | Prepared::Overrides(_) => {}
        }
        if reset {
            for (column, field) in self.columns.iter_mut().zip(&schema.fields) {
                if column.kind().is_none() || column.is_fixed() || field.default.is_none() {
                    column.reset_for(eid);
                }
            }
        }
        if let Prepared::Overrides(input) = input {
            for i in schema.store_indices() {
                if schema.is_type_column(i) {
                    continue;
                }
                let column = &mut self.columns[i];
                if let Some(value) = input.get(&schema.fields[i].name) {
                    if column.is_fixed() && value == Value::Undefined {
                        continue;
                    }
                    column.initialize(eid, value)?;
                }
            }
        } else if let Some(defaults) = &self.defaults {
            // The default probe enumerates schema keys, not the grouped
            // columns. A throwing fixed-array store exposes earlier writes.
            for &i in schema.declared_columns() {
                if let Some(value) = &defaults[i] {
                    let column = &mut self.columns[i];
                    if column.is_fixed() {
                        column.initialize(eid, value.clone())?;
                    } else if matches!(value, Value::Object(_)) {
                        column.initialize(eid, value.deep_clone())?;
                    } else {
                        column.initialize_scalar(eid, value)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Fill indexed storage with zero or undefined without applying defaults.
    /// Snapshot loads use this operation. The dynamic property at u32::MAX
    /// survives because it is outside JavaScript's array index range.
    /// [Column::reset] also clears that property.
    pub fn reset(&mut self) {
        for column in &mut self.columns {
            column.reset_indices();
        }
    }

    /// Clear one valid slot, including all its fixed-width elements.
    pub fn reset_for(&mut self, eid: u32) {
        for column in &mut self.columns {
            column.reset_for(eid);
        }
    }

    /// Grow a low-level store while preserving all existing slots. World
    /// capacity remains fixed once constructed. Mixed stores set dynamic
    /// arrays to the new length, deleting ordinary indices beyond it.
    /// The reference skips this step on dynamic-only stores. Rust still
    /// grows their logical capacity and preserves out-of-range properties.
    pub fn resize(&mut self, capacity: usize) -> Result<()> {
        if self.is_tag() {
            return Ok(());
        }
        if capacity < self.capacity {
            return Err("offset is out of bounds".into());
        }
        for column in &self.columns {
            let bytes = column.kind().map_or(size_of::<Value>(), NumericType::bytes);
            if capacity > isize::MAX as usize / bytes / column.length().max(1) {
                return Err("minECS - component column is too large".into());
            }
        }
        self.capacity = capacity;
        if let Some(layout) = &self.layout {
            return layout.resize(&mut self.columns, capacity);
        }
        let set_array_lengths = self.columns.iter().any(|column| column.kind().is_some());
        for column in &mut self.columns {
            column.resize(capacity);
            if set_array_lengths {
                column.discard_overflow_indices();
            }
        }
        Ok(())
    }
}
