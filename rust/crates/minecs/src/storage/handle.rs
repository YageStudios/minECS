use crate::{FieldType, NumericType, Result, Schema};
use std::marker::PhantomData;

/// Stable, typed component index for one frozen registry. The marker is
/// normally a generated empty struct. No component value is stored here.
#[derive(Debug, PartialEq, Eq)]
pub struct ComponentHandle<T> {
    index: usize,
    marker: PhantomData<fn() -> T>,
}

impl<T> Copy for ComponentHandle<T> {}
impl<T> Clone for ComponentHandle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> ComponentHandle<T> {
    /// Use a known index from the complete, frozen component list.
    pub const fn new(index: usize) -> Self {
        Self {
            index,
            marker: PhantomData,
        }
    }
    /// Index accepted by world membership and access methods.
    pub const fn id(self) -> usize {
        self.index
    }
}

/// Numeric field address for generated code. It does not borrow a world:
/// aliases may address the same slot, with explicit load/store order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldHandle<T> {
    /// Index into the frozen registry.
    pub component: usize,
    /// Physical scalar column within the component.
    pub field: usize,
    marker: PhantomData<fn() -> T>,
}

impl<T> FieldHandle<T> {
    /// Use only with a known descriptor layout. [Schema::handle] validates
    /// field type and index for dynamic registrations.
    pub const fn new(component: usize, field: usize) -> Self {
        Self {
            component,
            field,
            marker: PhantomData,
        }
    }
}

impl Schema {
    /// Check that the named property is a scalar of the requested representation.
    pub fn handle<T: Scalar>(&self, component: usize, field: &str) -> Result<FieldHandle<T>> {
        let index = self
            .field_index(field)
            .ok_or_else(|| format!("minECS - unknown field {}.{field}", self.name))?;
        let kind = &self.fields[index].kind;
        if kind.numeric() != Some(T::KIND)
            || T::BOOLEAN != (*kind == FieldType::Boolean)
            || kind.is_array()
        {
            return Err(format!("minECS - incompatible field {}.{field}", self.name));
        }
        Ok(FieldHandle::new(component, index))
    }
}

/// Native scalar representation for a typed field. Use numeric JS access
/// paths instead when an expression must wrap on store or calculate in f64.
pub trait Scalar: Copy {
    /// Expected physical element type for the field.
    const KIND: NumericType;
    /// Distinguish boolean access from numeric byte access.
    const BOOLEAN: bool = false;
    /// Convert an already stored column value to the generated Rust type.
    fn from_number(number: f64) -> Self;
    /// Widen the native value for the component store.
    fn to_number(self) -> f64;
}

impl Scalar for bool {
    const KIND: NumericType = NumericType::U8;
    const BOOLEAN: bool = true;
    fn from_number(n: f64) -> Self {
        n != 0.0 && !n.is_nan()
    }
    fn to_number(self) -> f64 {
        f64::from(self)
    }
}
impl Scalar for f64 {
    const KIND: NumericType = NumericType::F64;
    fn from_number(n: f64) -> Self {
        n
    }
    fn to_number(self) -> f64 {
        self
    }
}
impl Scalar for f32 {
    const KIND: NumericType = NumericType::F32;
    fn from_number(n: f64) -> Self {
        n as f32
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
impl Scalar for i32 {
    const KIND: NumericType = NumericType::I32;
    fn from_number(n: f64) -> Self {
        n as i32
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
impl Scalar for u32 {
    const KIND: NumericType = NumericType::U32;
    fn from_number(n: f64) -> Self {
        n as u32
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
impl Scalar for i16 {
    const KIND: NumericType = NumericType::I16;
    fn from_number(n: f64) -> Self {
        n as i16
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
impl Scalar for u16 {
    const KIND: NumericType = NumericType::U16;
    fn from_number(n: f64) -> Self {
        n as u16
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
impl Scalar for i8 {
    const KIND: NumericType = NumericType::I8;
    fn from_number(n: f64) -> Self {
        n as i8
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
impl Scalar for u8 {
    const KIND: NumericType = NumericType::U8;
    fn from_number(n: f64) -> Self {
        n as u8
    }
    fn to_number(self) -> f64 {
        self as f64
    }
}
