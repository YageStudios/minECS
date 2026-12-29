//! TypeScript metadata tables in enumeration order. The string in each
//! [TYPES] entry is also its TYPES_ENUM value.
use crate::{FieldType, NumericType};

/// Raw store key and typed array constructor. The two U32 keys have
/// distinct logical meanings and the same physical representation.
pub const TYPES: [(&str, NumericType); 10] = [
    ("i8", NumericType::I8),
    ("ui8", NumericType::U8),
    ("ui8c", NumericType::U8Clamped),
    ("i16", NumericType::I16),
    ("ui16", NumericType::U16),
    ("i32", NumericType::I32),
    ("ui32", NumericType::U32),
    ("f32", NumericType::F32),
    ("f64", NumericType::F64),
    ("eid", NumericType::U32),
];

/// Exclusive upper bounds used to choose an unsigned array index width.
pub const UNSIGNED_MAX: [(&str, u64); 3] =
    [("uint8", 1 << 8), ("uint16", 1 << 16), ("uint32", 1 << 32)];

/// Alternate numeric decorator names in TypeScript enumeration order.
pub const ALT_NUMBER_TYPES: [&str; 10] = [
    "int8", "uint8", "int16", "uint16", "int32", "uint32", "int64", "uint64", "float32", "float64",
];

impl NumericType {
    /// Value from the TypeScript TYPES_NAMES table, without the Array suffix.
    pub fn type_name(self) -> &'static str {
        self.name().trim_end_matches("Array")
    }

    /// Resolve a raw store key, including `eid` as an unsigned four-byte integer.
    pub fn from_key(key: &str) -> Option<Self> {
        TYPES
            .into_iter()
            .find(|&(name, _)| name == key)
            .map(|(_, kind)| kind)
    }
}

/// Equivalent to looking up a decorator's raw storage key in simpleToTypeKey.
pub fn simple_to_type_key(name: &str) -> Option<&'static str> {
    let kind = FieldType::from_name(name)?.numeric()?;
    TYPES
        .into_iter()
        .find(|&(_, v)| v == kind)
        .map(|(key, _)| key)
}

/// The narrower simpleToBitecs map only covers alternate typed numbers.
pub fn simple_to_bitecs(name: &str) -> Option<NumericType> {
    if !ALT_NUMBER_TYPES.contains(&name) {
        return None;
    }
    FieldType::from_name(name)?.numeric()
}
