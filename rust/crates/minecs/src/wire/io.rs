//! DataView uses big-endian scalar fields and unsigned LEB128 for variable lengths.
use crate::{NumericType, Result, Value};

pub(crate) fn write_number(out: &mut Vec<u8>, kind: NumericType, n: f64) {
    match kind {
        NumericType::I8 => out.push(n as i8 as u8),
        NumericType::U8 | NumericType::U8Clamped => out.push(n as u8),
        NumericType::I16 => out.extend_from_slice(&(n as i16).to_be_bytes()),
        NumericType::U16 => out.extend_from_slice(&(n as u16).to_be_bytes()),
        NumericType::I32 => out.extend_from_slice(&(n as i32).to_be_bytes()),
        NumericType::U32 => out.extend_from_slice(&(n as u32).to_be_bytes()),
        NumericType::I64 => out.extend_from_slice(&(n as i64).to_be_bytes()),
        NumericType::U64 => out.extend_from_slice(&(n as u64).to_be_bytes()),
        NumericType::F32 => out.extend_from_slice(&(n as f32).to_be_bytes()),
        NumericType::F64 => out.extend_from_slice(&n.to_be_bytes()),
    }
}

pub(super) fn write_index(out: &mut Vec<u8>, n: u32, wide: bool) {
    if wide {
        out.extend_from_slice(&n.to_be_bytes());
    } else {
        out.extend_from_slice(&(n as u16).to_be_bytes());
    }
}

pub(super) fn write_array_index(out: &mut Vec<u8>, index: usize, width: usize) {
    let bytes = (index as u32).to_be_bytes();
    out.extend_from_slice(&bytes[4 - width..]);
}

pub(crate) fn write_varint(out: &mut Vec<u8>, n: usize) {
    write_varint64(out, n as u64);
}

pub(super) fn write_varint64(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

pub(crate) fn write_text(out: &mut Vec<u8>, text: &str) {
    if text.is_ascii() {
        write_varint(out, text.len() * 2);
        out.extend_from_slice(text.as_bytes());
    } else if text.chars().all(|c| c <= '\u{ff}') {
        write_varint(out, text.chars().count() * 2);
        out.extend(text.chars().map(|c| c as u8));
    } else {
        write_varint(out, text.encode_utf16().count() * 2 + 1);
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
    }
}

/// Unlike Rust strings, a JS string can contain unpaired surrogates.
pub(crate) fn write_wtf16(out: &mut Vec<u8>, units: &[u16]) {
    if units.iter().all(|&unit| unit <= 255) {
        write_varint(out, units.len() * 2);
        out.extend(units.iter().map(|&unit| unit as u8));
    } else {
        write_varint(out, units.len() * 2 + 1);
        for unit in units {
            out.extend_from_slice(&unit.to_be_bytes());
        }
    }
}

const TRUNCATED: &str = "minECS - payload is truncated";

pub(crate) struct Reader<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or(TRUNCATED)?;
        let bytes = self.bytes.get(self.pos..end).ok_or(TRUNCATED)?;
        self.pos = end;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| TRUNCATED.to_owned())
    }

    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    pub(crate) fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    pub(crate) fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_bits(self.u64()?))
    }

    pub(crate) fn number(&mut self, kind: NumericType) -> Result<f64> {
        Ok(match kind {
            NumericType::I8 => self.u8()? as i8 as f64,
            NumericType::U8 | NumericType::U8Clamped => self.u8()? as f64,
            NumericType::I16 => self.u16()? as i16 as f64,
            NumericType::U16 => self.u16()? as f64,
            NumericType::I32 => self.u32()? as i32 as f64,
            NumericType::U32 => self.u32()? as f64,
            NumericType::I64 => self.u64()? as i64 as f64,
            NumericType::U64 => self.u64()? as f64,
            NumericType::F32 => self.f32()? as f64,
            NumericType::F64 => self.f64()?,
        })
    }

    pub(super) fn index(&mut self, wide: bool) -> Result<u32> {
        if wide {
            self.u32()
        } else {
            Ok(self.u16()? as u32)
        }
    }

    pub(super) fn array_index(&mut self, width: usize) -> Result<usize> {
        match width {
            1 => Ok(self.u8()? as usize),
            2 => Ok(self.u16()? as usize),
            _ => Ok(self.u32()? as usize),
        }
    }

    pub(crate) fn varint(&mut self) -> Result<usize> {
        usize::try_from(self.varint64()?).map_err(|_| "minECS - invalid varint".into())
    }

    pub(super) fn varint64(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..u64::BITS).step_by(7) {
            let byte = self.u8()?;
            let bits = (byte & 127) as u64;
            if bits > u64::MAX >> shift {
                break;
            }
            value |= bits << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err("minECS - invalid varint".to_owned())
    }

    pub(super) fn latin1(&mut self, n: usize) -> Result<String> {
        Ok(self.take(n)?.iter().copied().map(char::from).collect())
    }

    pub(crate) fn text_value(&mut self) -> Result<Value> {
        let header = self.varint()?;
        if header % 2 == 0 {
            return self.latin1(header / 2).map(Value::String);
        }
        let units: Vec<_> = self
            .take(header - 1)?
            .chunks_exact(2)
            .map(|unit| u16::from_be_bytes([unit[0], unit[1]]))
            .collect();
        Ok(match String::from_utf16(&units) {
            Ok(s) => Value::String(s),
            Err(_) => Value::Wtf16(units),
        })
    }

    pub(crate) fn text(&mut self) -> Result<String> {
        if let Value::String(s) = self.text_value()? {
            Ok(s)
        } else {
            Err("minECS - unpaired surrogate in name".to_owned())
        }
    }
}
