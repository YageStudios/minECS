use crate::{Result, Value, to_uint32};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// JavaScript TypedArray kinds. Discriminants are minECS v6 value-codec ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum NumericType {
    /// Signed eight-bit integers.
    I8,
    /// Unsigned eight-bit integers with wrapping conversion.
    U8,
    /// Unsigned bytes with clamping and ties-to-even rounding.
    U8Clamped,
    /// Signed sixteen-bit integers.
    I16,
    /// Unsigned sixteen-bit integers.
    U16,
    /// Signed thirty-two-bit integers.
    I32,
    /// Unsigned thirty-two-bit integers, also used for raw entity ids.
    U32,
    /// IEEE 754 single precision.
    F32,
    /// IEEE 754 double precision.
    F64,
    /// Signed BigInt elements in dynamic typed arrays.
    I64,
    /// Unsigned BigInt elements in dynamic typed arrays.
    U64,
}

impl NumericType {
    /// Codec order for all eleven JavaScript typed array constructors.
    pub const TYPES: [Self; 11] = [
        Self::I8,
        Self::U8,
        Self::U8Clamped,
        Self::I16,
        Self::U16,
        Self::I32,
        Self::U32,
        Self::F32,
        Self::F64,
        Self::I64,
        Self::U64,
    ];

    /// Bytes per element, excluding any array or object metadata.
    pub const fn bytes(self) -> usize {
        match self {
            Self::I8 | Self::U8 | Self::U8Clamped => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }

    /// Exact JS constructor name, including the Array suffix.
    pub const fn name(self) -> &'static str {
        match self {
            Self::I8 => "Int8Array",
            Self::U8 => "Uint8Array",
            Self::U8Clamped => "Uint8ClampedArray",
            Self::I16 => "Int16Array",
            Self::U16 => "Uint16Array",
            Self::I32 => "Int32Array",
            Self::U32 => "Uint32Array",
            Self::F32 => "Float32Array",
            Self::F64 => "Float64Array",
            Self::I64 => "BigInt64Array",
            Self::U64 => "BigUint64Array",
        }
    }

    /// Look up a JS constructor name. Use `from_key` for raw store keys.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::TYPES.into_iter().find(|kind| kind.name() == name)
    }

    /// Whether assigning JS numbers requires explicit BigInt conversion.
    pub const fn is_bigint(self) -> bool {
        matches!(self, Self::I64 | Self::U64)
    }
}

/// A contiguous native column or a typed array nested in a JS value.
/// Fixed-width component arrays use one buffer for all entities.
#[derive(Debug)]
pub enum TypedArray {
    /// Signed eight-bit integers.
    I8(Vec<i8>),
    /// Unsigned eight-bit integers with wrapping conversion.
    U8(Vec<u8>),
    /// Unsigned bytes with clamping and ties-to-even rounding.
    U8Clamped(Vec<u8>),
    /// Signed sixteen-bit integers.
    I16(Vec<i16>),
    /// Unsigned sixteen-bit integers.
    U16(Vec<u16>),
    /// Signed thirty-two-bit integers.
    I32(Vec<i32>),
    /// Unsigned thirty-two-bit integers, also used for raw entity ids.
    U32(Vec<u32>),
    /// IEEE 754 single precision.
    F32(Vec<f32>),
    /// IEEE 754 double precision.
    F64(Vec<f64>),
    /// Signed BigInt elements in dynamic typed arrays.
    I64(Vec<i64>),
    /// Unsigned BigInt elements in dynamic typed arrays.
    U64(Vec<u64>),
    /// A fixed-array view into a column's native buffer. Created on first
    /// accessor read, not by direct numeric access or serialization.
    View(TypedView),
}

#[derive(Debug)]
pub struct TypedView {
    // A single allocation holds the original, non-view array for all eids.
    backing: Rc<RefCell<TypedArray>>,
    start: usize,
    length: usize,
    kind: NumericType,
}

impl Clone for TypedArray {
    fn clone(&self) -> Self {
        self.copy_range(0..self.len())
    }
}

impl PartialEq for TypedArray {
    fn eq(&self, other: &Self) -> bool {
        self.kind() == other.kind()
            && self.len() == other.len()
            && (0..self.len()).all(|i| self.get(i) == other.get(i))
    }
}

impl TypedArray {
    pub(super) fn view(&mut self, start: usize, length: usize) -> Self {
        let kind = self.kind();
        if !matches!(self, Self::View(_)) {
            let data = std::mem::replace(self, Self::U8(Vec::new()));
            *self = Self::View(TypedView {
                length: data.len(),
                backing: Rc::new(RefCell::new(data)),
                start: 0,
                kind,
            });
        }
        let Self::View(parent) = self else {
            unreachable!()
        };
        Self::View(TypedView {
            backing: Rc::clone(&parent.backing),
            start: parent.start + start,
            length,
            kind,
        })
    }

    pub(super) fn copy_range(&self, range: Range<usize>) -> Self {
        match self {
            Self::I8(v) => Self::I8(v[range].to_vec()),
            Self::U8(v) => Self::U8(v[range].to_vec()),
            Self::U8Clamped(v) => Self::U8Clamped(v[range].to_vec()),
            Self::I16(v) => Self::I16(v[range].to_vec()),
            Self::U16(v) => Self::U16(v[range].to_vec()),
            Self::I32(v) => Self::I32(v[range].to_vec()),
            Self::U32(v) => Self::U32(v[range].to_vec()),
            Self::F32(v) => Self::F32(v[range].to_vec()),
            Self::F64(v) => Self::F64(v[range].to_vec()),
            Self::I64(v) => Self::I64(v[range].to_vec()),
            Self::U64(v) => Self::U64(v[range].to_vec()),
            Self::View(v) => v
                .backing
                .borrow()
                .copy_range(v.start + range.start..v.start + range.end),
        }
    }

    /// Allocate a zeroed array of the given number of elements.
    pub fn new(kind: NumericType, length: usize) -> Self {
        match kind {
            NumericType::I8 => Self::I8(vec![0; length]),
            NumericType::U8 => Self::U8(vec![0; length]),
            NumericType::U8Clamped => Self::U8Clamped(vec![0; length]),
            NumericType::I16 => Self::I16(vec![0; length]),
            NumericType::U16 => Self::U16(vec![0; length]),
            NumericType::I32 => Self::I32(vec![0; length]),
            NumericType::U32 => Self::U32(vec![0; length]),
            NumericType::F32 => Self::F32(vec![0.0; length]),
            NumericType::F64 => Self::F64(vec![0.0; length]),
            NumericType::I64 => Self::I64(vec![0; length]),
            NumericType::U64 => Self::U64(vec![0; length]),
        }
    }

    /// Convert each value using the target JS element representation.
    pub fn from_values(kind: NumericType, values: &[Value]) -> Result<Self> {
        let mut out = Self::new(kind, values.len());
        for (i, value) in values.iter().enumerate() {
            out.set(i, value)?;
        }
        Ok(out)
    }

    /// Underlying element type, also for a live fixed-column view.
    pub const fn kind(&self) -> NumericType {
        match self {
            Self::I8(_) => NumericType::I8,
            Self::U8(_) => NumericType::U8,
            Self::U8Clamped(_) => NumericType::U8Clamped,
            Self::I16(_) => NumericType::I16,
            Self::U16(_) => NumericType::U16,
            Self::I32(_) => NumericType::I32,
            Self::U32(_) => NumericType::U32,
            Self::F32(_) => NumericType::F32,
            Self::F64(_) => NumericType::F64,
            Self::I64(_) => NumericType::I64,
            Self::U64(_) => NumericType::U64,
            Self::View(v) => v.kind,
        }
    }

    /// Element count of this array or view.
    pub fn len(&self) -> usize {
        match self {
            Self::I8(v) => v.len(),
            Self::U8(v) | Self::U8Clamped(v) => v.len(),
            Self::I16(v) => v.len(),
            Self::U16(v) => v.len(),
            Self::I32(v) => v.len(),
            Self::U32(v) => v.len(),
            Self::F32(v) => v.len(),
            Self::F64(v) => v.len(),
            Self::I64(v) => v.len(),
            Self::U64(v) => v.len(),
            Self::View(v) => v.length,
        }
    }

    /// Whether the visible range contains no elements.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Resize owned storage with zero initialization of new elements.
    pub fn resize(&mut self, len: usize) {
        match self {
            Self::I8(v) => v.resize(len, 0),
            Self::U8(v) | Self::U8Clamped(v) => v.resize(len, 0),
            Self::I16(v) => v.resize(len, 0),
            Self::U16(v) => v.resize(len, 0),
            Self::I32(v) => v.resize(len, 0),
            Self::U32(v) => v.resize(len, 0),
            Self::F32(v) => v.resize(len, 0.0),
            Self::F64(v) => v.resize(len, 0.0),
            Self::I64(v) => v.resize(len, 0),
            Self::U64(v) => v.resize(len, 0),
            Self::View(v) => {
                // Resizing a view detaches it, so sibling slices remain valid.
                let mut copy = v.backing.borrow().copy_range(v.start..v.start + v.length);
                copy.resize(len);
                *self = copy;
            }
        }
    }

    pub(crate) fn reset(&mut self, range: std::ops::Range<usize>) {
        match self {
            Self::I8(v) => v[range].fill(0),
            Self::U8(v) | Self::U8Clamped(v) => v[range].fill(0),
            Self::I16(v) => v[range].fill(0),
            Self::U16(v) => v[range].fill(0),
            Self::I32(v) => v[range].fill(0),
            Self::U32(v) => v[range].fill(0),
            Self::F32(v) => v[range].fill(0.0),
            Self::F64(v) => v[range].fill(0.0),
            Self::I64(v) => v[range].fill(0),
            Self::U64(v) => v[range].fill(0),
            Self::View(v) => v
                .backing
                .borrow_mut()
                .reset(v.start + range.start..v.start + range.end),
        }
    }

    /// Read one JS number or BigInt. Invalid indices return undefined.
    pub fn get(&self, i: usize) -> Value {
        if i >= self.len() {
            return Value::Undefined;
        }
        match self {
            Self::I64(v) => Value::BigInt(v[i].to_string()),
            Self::U64(v) => Value::BigInt(v[i].to_string()),
            Self::View(v) => v.backing.borrow().get(v.start + i),
            _ => Value::Number(self.number(i)),
        }
    }

    /// Copy the visible range into individual JS values.
    pub fn values(&self) -> Vec<Value> {
        (0..self.len()).map(|i| self.get(i)).collect()
    }

    /// Assign using JS conversion. An out-of-range index has no effect.
    pub fn set(&mut self, i: usize, value: &Value) -> Result<()> {
        if i >= self.len() {
            return Ok(());
        }
        match self {
            Self::I64(v) => v[i] = bigint_bits(value)? as i64,
            Self::U64(v) => v[i] = bigint_bits(value)?,
            Self::View(v) if v.kind.is_bigint() => {
                return v.backing.borrow_mut().set(v.start + i, value);
            }
            _ => self.set_number(i, value.to_number()?),
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn number(&self, i: usize) -> f64 {
        match self {
            Self::I8(v) => v[i] as f64,
            Self::U8(v) | Self::U8Clamped(v) => v[i] as f64,
            Self::I16(v) => v[i] as f64,
            Self::U16(v) => v[i] as f64,
            Self::I32(v) => v[i] as f64,
            Self::U32(v) => v[i] as f64,
            Self::F32(v) => v[i] as f64,
            Self::F64(v) => v[i],
            Self::I64(v) => v[i] as f64,
            Self::U64(v) => v[i] as f64,
            Self::View(v) => v.backing.borrow().number(v.start + i),
        }
    }

    #[inline]
    pub(crate) fn set_number(&mut self, i: usize, n: f64) {
        match self {
            Self::I8(v) => v[i] = to_uint32(n) as i8,
            Self::U8(v) => v[i] = to_uint32(n) as u8,
            Self::U8Clamped(v) => v[i] = n.clamp(0.0, 255.0).round_ties_even() as u8,
            Self::I16(v) => v[i] = to_uint32(n) as i16,
            Self::U16(v) => v[i] = to_uint32(n) as u16,
            Self::I32(v) => v[i] = to_uint32(n) as i32,
            Self::U32(v) => v[i] = to_uint32(n),
            Self::F32(v) => v[i] = n as f32,
            Self::F64(v) => v[i] = n,
            Self::I64(v) => v[i] = n as i64,
            Self::U64(v) => v[i] = n as u64,
            Self::View(v) => v.backing.borrow_mut().set_number(v.start + i, n),
        }
    }
}

// BigInt64Array and BigUint64Array use the same low 64 bits, even for a
// decimal integer that is too long for any native integer type.
fn bigint_bits(value: &Value) -> Result<u64> {
    let digits = match value {
        Value::BigInt(s) | Value::String(s) => s.trim(),
        Value::Bool(b) => return Ok(u64::from(*b)),
        _ => return Err("Cannot convert value to a BigInt".into()),
    };
    let negative = digits.starts_with('-');
    let digits = digits.strip_prefix(['-', '+']).unwrap_or(digits);
    let mut n = 0_u64;
    for digit in digits.bytes() {
        if !digit.is_ascii_digit() {
            return Err("Cannot convert value to a BigInt".into());
        }
        n = n.wrapping_mul(10).wrapping_add((digit - b'0') as u64);
    }
    Ok(if negative { n.wrapping_neg() } else { n })
}
