mod dynamic;

use super::{NumericType, TypedArray};
use crate::value::UNDEFINED_NUMBER;
use crate::{FieldType, Node, Object, Result, Value};
use dynamic::DynamicSlots;
use std::collections::HashMap;

#[derive(Clone, Debug)]
enum Data {
    Typed(TypedArray),
    Dynamic(DynamicSlots),
}

/// A single physical property column. A fixed array of width n occupies
/// positions `eid*n..(eid+1)*n` in the column's native contiguous data.
#[derive(Debug)]
pub struct Column {
    data: Data,
    length: usize,
    fixed: bool,
    boolean: bool,
    views: HashMap<u32, Object>,
}

impl Clone for Column {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            views: HashMap::new(),
            ..*self
        }
    }
}

impl Column {
    /// Allocate storage for the primary field kind at the requested entity capacity.
    pub fn new(kind: &FieldType, capacity: usize) -> Result<Self> {
        let Some(numeric) = kind.numeric() else {
            if capacity > isize::MAX as usize / size_of::<Value>() {
                return Err("minECS - component column is too large".into());
            }
            return Ok(Self {
                data: Data::Dynamic(DynamicSlots::new(capacity)),
                length: 0,
                fixed: false,
                boolean: false,
                views: HashMap::new(),
            });
        };
        let width = match kind {
            FieldType::Fixed(_, n) => Some(*n),
            _ => None,
        };
        let mut column = Self::typed(numeric, width, capacity)?;
        column.boolean = *kind == FieldType::Boolean;
        Ok(column)
    }

    /// Low-level createStore equivalent. Use None for a scalar or Some(n)
    /// for a fixed array. Entity fields in raw store metadata use U32.
    pub fn typed(kind: NumericType, width: Option<usize>, capacity: usize) -> Result<Self> {
        let length = width.unwrap_or(1);
        if length == 0 {
            return Err("minECS - Must define component array length".into());
        }
        let count = capacity
            .checked_mul(length)
            .filter(|n| *n <= isize::MAX as usize / kind.bytes())
            .ok_or("minECS - component column is too large")?;
        Ok(Self {
            data: Data::Typed(TypedArray::new(kind, count)),
            length,
            fixed: width.is_some(),
            boolean: false,
            views: HashMap::new(),
        })
    }

    /// Number of entity slots, independent of the number of elements in a fixed array.
    pub fn capacity(&self) -> usize {
        match &self.data {
            Data::Dynamic(slots) => slots.capacity(),
            Data::Typed(values) => values.len() / self.length,
        }
    }

    /// Element representation, or None for a dynamic column.
    pub fn kind(&self) -> Option<NumericType> {
        self.typed_data().map(TypedArray::kind)
    }

    /// Native backing data for numeric fields, including flattened fixed arrays.
    pub fn typed_data(&self) -> Option<&TypedArray> {
        match &self.data {
            Data::Typed(values) => Some(values),
            Data::Dynamic(_) => None,
        }
    }

    // A numeric shadow is private to one delta stream. It never owns live views.
    pub(crate) fn scalar_f64_mut(&mut self) -> Option<&mut [f64]> {
        match &mut self.data {
            Data::Typed(TypedArray::F64(values)) if !self.fixed => Some(values),
            _ => None,
        }
    }

    /// Numbers per entity, or zero for a dynamic field.
    pub const fn length(&self) -> usize {
        self.length
    }
    /// True for array fields even when the stored width is one.
    pub const fn is_fixed(&self) -> bool {
        self.fixed
    }
    /// Whether scalar reads convert the underlying byte to a JS boolean.
    pub const fn is_boolean(&self) -> bool {
        self.boolean
    }

    /// Bytes required for an index within a fixed array.
    pub const fn index_bytes(&self) -> usize {
        if self.length <= 256 {
            1
        } else if self.length <= 65_536 {
            2
        } else {
            4
        }
    }

    /// Allocate a zeroed shadow with the same shape and no shared views.
    pub fn zero_like(&self) -> Self {
        let data = match &self.data {
            Data::Typed(v) => Data::Typed(TypedArray::new(v.kind(), v.len())),
            Data::Dynamic(slots) => Data::Dynamic(DynamicSlots::new(slots.capacity())),
        };
        Self {
            data,
            views: HashMap::new(),
            ..*self
        }
    }

    /// Borrow a dynamic cell, including an explicitly assigned out-of-range property.
    #[inline]
    pub fn raw(&self, eid: u32) -> Option<&Value> {
        match &self.data {
            Data::Dynamic(slots) => slots.get(eid),
            Data::Typed(_) => None,
        }
    }

    // Full payloads include defined residuals below the cursor even when
    // their entity no longer has this component.
    pub(crate) fn visit_defined(
        &self,
        limit: u32,
        visit: impl FnMut(u32, &Value) -> Result<()>,
    ) -> Result<()> {
        match &self.data {
            Data::Dynamic(slots) => slots.visit_defined(limit, visit),
            Data::Typed(_) => Ok(()),
        }
    }

    /// Accessor reads of a fixed field return the same live typed view for
    /// that entity. No per-entity object is created until a view is requested.
    #[inline]
    pub fn read_live(&mut self, eid: u32) -> Value {
        if !self.fixed || eid as usize >= self.capacity() {
            return self.read(eid);
        }
        let Data::Typed(values) = &mut self.data else {
            unreachable!()
        };
        let view = self.views.entry(eid).or_insert_with(|| {
            Object::new(Node::Typed(
                values.view(eid as usize * self.length, self.length),
            ))
        });
        Value::Object(view.clone())
    }

    /// Inspect the identity of an existing fixed-array view without creating
    /// a new alias or recording a mutable read for delta consumers.
    pub fn cached_view(&self, eid: u32) -> Option<&Object> {
        self.views.get(&eid)
    }

    /// Fixed arrays are independent copies in raw reads and JSON payloads.
    #[inline]
    pub fn read(&self, eid: u32) -> Value {
        match &self.data {
            Data::Dynamic(slots) => match slots.get(eid) {
                Some(value) => value.clone(),
                None => Value::Undefined,
            },
            Data::Typed(values) if eid as usize >= values.len() / self.length => {
                if self.boolean {
                    Value::Bool(false)
                } else {
                    Value::Undefined
                }
            }
            Data::Typed(values) if self.fixed => {
                let start = eid as usize * self.length;
                Node::Typed(values.copy_range(start..start + self.length)).into()
            }
            Data::Typed(values) if self.boolean => Value::Bool(values.number(eid as usize) != 0.0),
            Data::Typed(values) => values.get(eid as usize),
        }
    }

    /// Accessor assignment. If a dynamic cell contains a typed array,
    /// TypeScript invokes its .set method instead of replacing the array.
    pub fn write(&mut self, eid: u32, value: &Value) -> Result<()> {
        if let Some(Value::Object(object)) = self.raw(eid) {
            let current = object.read();
            if let Node::Typed(items) = &*current {
                if matches!(value, Value::Object(source) if source == object) {
                    return Ok(());
                }
                let updates = array_values(value, items.len())?;
                let mut next = items.clone();
                // An input element can itself alias the destination. Convert
                // before borrowing the destination exclusively.
                let result = updates
                    .iter()
                    .enumerate()
                    .try_for_each(|(i, item)| next.set(i, item));
                drop(current);
                if let Node::Typed(target) = &mut *object.write() {
                    if matches!(target, TypedArray::View(_)) {
                        for i in 0..next.len() {
                            target.set(i, &next.get(i))?;
                        }
                    } else {
                        *target = next;
                    }
                }
                return result;
            }
        }
        self.replace(eid, value.clone())
    }

    #[inline]
    pub(super) fn initialize_scalar(&mut self, eid: u32, value: &Value) -> Result<()> {
        if let Value::Number(n) = value {
            if self.kind().is_some() {
                self.set_number(eid, *n);
                return Ok(());
            }
        }
        self.initialize(eid, value.clone())
    }

    pub(super) fn initialize(&mut self, eid: u32, value: Value) -> Result<()> {
        // addComponent copies short plain arrays through the flat backing
        // store. An out-of-bounds copy is ignored. Accessor assignment still
        // invokes .set on the missing per-entity view and fails.
        if self.fixed {
            if matches!(value, Value::Null) {
                return Err(
                    "Cannot destructure property 'length' of 'value' as it is null.".into(),
                );
            }
            if eid as usize >= self.capacity() {
                if let Value::Object(array) = &value {
                    let width = self.length.min(32);
                    if matches!(&*array.read(), Node::Array(items) if items.len() <= width) {
                        return Ok(());
                    }
                }
            }
        }
        self.replace(eid, value)
    }

    /// Direct store assignment, used by addComponent and binary loading.
    pub fn replace(&mut self, eid: u32, value: Value) -> Result<()> {
        let i = eid as usize;
        match &mut self.data {
            Data::Dynamic(slots) => slots.put(eid, value),
            Data::Typed(items) if i >= items.len() / self.length => {
                if self.fixed {
                    return Err("Cannot read properties of undefined (reading 'set')".into());
                }
            }
            Data::Typed(items) if self.fixed => {
                let updates = array_values(&value, self.length)?;
                let start = i * self.length;
                for (j, item) in updates.iter().enumerate() {
                    items.set(start + j, item)?;
                }
            }
            Data::Typed(items) => items.set(i, &value)?,
        }
        Ok(())
    }

    #[inline]
    fn row_start(&self, eid: u32) -> usize {
        if self.length == 1 {
            eid as usize
        } else {
            (eid as usize).saturating_mul(self.length)
        }
    }

    /// Numeric fast paths require a typed column and a valid entity slot.
    #[inline]
    pub fn number(&self, eid: u32) -> f64 {
        // Keep the common scalar loads inline even when the fallback
        // handles recursively shared views and integer conversions.
        let i = self.row_start(eid);
        match &self.data {
            Data::Typed(TypedArray::F64(values)) => {
                values.get(i).copied().unwrap_or(UNDEFINED_NUMBER)
            }
            Data::Typed(TypedArray::F32(values)) => {
                values.get(i).map_or(UNDEFINED_NUMBER, |&v| v as f64)
            }
            Data::Typed(values) if i < values.len() => values.number(i),
            _ => UNDEFINED_NUMBER,
        }
    }

    /// Store the first numeric element of an allocated slot, applying JS width conversion.
    #[inline]
    pub fn set_number(&mut self, eid: u32, value: f64) {
        let i = self.row_start(eid);
        match &mut self.data {
            Data::Typed(TypedArray::F64(values)) => {
                if let Some(slot) = values.get_mut(i) {
                    *slot = value;
                }
            }
            Data::Typed(TypedArray::F32(values)) => {
                if let Some(slot) = values.get_mut(i) {
                    *slot = value as f32;
                }
            }
            Data::Typed(values) if i < values.len() => values.set_number(i, value),
            _ => {}
        }
    }

    /// Read a numeric element. An index beyond the row width produces NaN.
    #[inline]
    pub fn get(&self, eid: u32, index: usize) -> f64 {
        if index >= self.length || eid as usize >= self.capacity() {
            return UNDEFINED_NUMBER;
        }
        match &self.data {
            Data::Typed(values) => values.number(eid as usize * self.length + index),
            Data::Dynamic(_) => f64::NAN,
        }
    }

    /// Assign one numeric element. As with TypedArray, indices past the row are ignored.
    #[inline]
    pub fn set(&mut self, eid: u32, index: usize, value: f64) {
        if index >= self.length || eid as usize >= self.capacity() {
            return;
        }
        if let Data::Typed(values) = &mut self.data {
            values.set_number(eid as usize * self.length + index, value);
        }
    }

    /// Clear one row, retaining any outstanding fixed-array view. An explicit
    /// reset outside capacity removes that dynamic property, even at u32::MAX.
    pub fn reset_for(&mut self, eid: u32) {
        let i = eid as usize;
        match &mut self.data {
            Data::Dynamic(slots) => slots.reset_for(eid),
            Data::Typed(values) if i < values.len() / self.length => {
                let start = i * self.length;
                values.reset(start..start + self.length);
            }
            Data::Typed(_) => {}
        }
    }

    /// Clear all rows and dynamic properties, including u32::MAX. Fixed-array
    /// views remain valid. Use [Store::reset](crate::Store::reset) to reproduce
    /// a snapshot load's JavaScript array fill.
    pub fn reset(&mut self) {
        self.reset_indices();
        if let Data::Dynamic(slots) = &mut self.data {
            slots.reset_for(u32::MAX);
        }
    }

    pub(super) fn reset_indices(&mut self) {
        match &mut self.data {
            Data::Typed(values) => values.reset(0..values.len()),
            Data::Dynamic(slots) => slots.reset_indices(),
        }
    }

    pub(super) fn discard_overflow_indices(&mut self) {
        if let Data::Dynamic(slots) = &mut self.data {
            slots.discard_overflow_indices();
        }
    }

    pub(super) fn resize(&mut self, capacity: usize) {
        // resizeStore in TS replaces its subarray views, leaving old views
        // pointing at the previous backing buffer.
        self.views.clear();
        match &mut self.data {
            Data::Typed(values) => values.resize(capacity * self.length),
            Data::Dynamic(slots) => slots.resize(capacity),
        }
    }
}

fn array_values(value: &Value, limit: usize) -> Result<Vec<Value>> {
    let values = match value {
        Value::Object(object) => match &*object.read() {
            Node::Array(items) => items.clone(),
            Node::Typed(items) => items.values(),
            Node::Object(fields) => {
                let length = fields
                    .iter()
                    .find(|(key, _)| key == "length")
                    .map_or(Ok(0.0), |(_, v)| v.to_number())? as usize;
                if length > limit {
                    return Err("offset is out of bounds".into());
                }
                (0..length)
                    .map(|i| value.get(&i.to_string()).unwrap_or_default())
                    .collect()
            }
            _ => Vec::new(),
        },
        Value::String(s) => s
            .encode_utf16()
            .map(|unit| Value::from_utf16(vec![unit]))
            .collect(),
        Value::Wtf16(s) => s
            .iter()
            .map(|&unit| Value::from_utf16(vec![unit]))
            .collect(),
        Value::Null | Value::Undefined => {
            return Err("Cannot convert undefined or null to object".into());
        }
        _ => Vec::new(),
    };
    if values.len() > limit {
        return Err("offset is out of bounds".into());
    }
    Ok(values)
}
