//! v6 tagged dynamic values. Numbers are big-endian DataView fields.
//! Object numbers span all columns, including nested objects and held values.

mod decode;
mod encode;

pub(crate) use decode::{DecodeTable, objects_in};
pub(crate) use encode::{ObjectTable, ShapeTable};

const UNDEFINED: u8 = 0;
const NULL: u8 = 1;
const FALSE: u8 = 2;
const TRUE: u8 = 3;
const NUMBER: u8 = 4;
const TEXT: u8 = 5;
const ARRAY: u8 = 6;
const OBJECT: u8 = 7;
const MAP: u8 = 8;
const SET: u8 = 9;
const TYPED: u8 = 10;
const DATE: u8 = 11;
const BIGINT: u8 = 12;
const HOLE: u8 = 13;
const REF: u8 = 14;
const HELD: u8 = 15;
const SHAPED: u8 = 16;

const MAX_SHAPE_KEYS: usize = 32;
const MAX_SHAPES: usize = 256;
// Bound stack use on malformed nested data. References do not count as descent.
const MAX_DEPTH: usize = 128;

#[cfg(test)]
mod tests;
