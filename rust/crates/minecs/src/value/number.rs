use super::{Node, Value};
use crate::Result;
use std::collections::HashSet;

// V8's cold typed-array undefined conversion, visible in wire bytes.
pub(crate) const UNDEFINED_NUMBER: f64 = f64::from_bits(0xfff6_ffff_fff6_ffff);

/// JavaScript ToUint32. A Rust float-to-int cast alone saturates out of range.
#[inline]
pub fn to_uint32(value: f64) -> u32 {
    if value >= i32::MIN as f64 && value <= u32::MAX as f64 {
        value as i64 as u32
    } else {
        (value.trunc() % 4_294_967_296.0) as i64 as u32
    }
}

/// JavaScript ToInt32, including for negative fractions and non-finite numbers.
#[inline]
pub fn to_int32(value: f64) -> i32 {
    to_uint32(value) as i32
}

fn parse_js_number(input: &str) -> f64 {
    let input =
        input.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    match input {
        "" => return 0.0,
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }

    if let Some(rest) = input.strip_prefix('0') {
        let base = match rest.as_bytes().first() {
            Some(b'x' | b'X') => 16,
            Some(b'b' | b'B') => 2,
            Some(b'o' | b'O') => 8,
            _ => 0,
        };
        if base != 0 {
            if rest.len() == 1 {
                return f64::NAN;
            }
            return rest[1..]
                .chars()
                .try_fold(0.0, |n, c| Some(n * base as f64 + c.to_digit(base)? as f64))
                .unwrap_or(f64::NAN);
        }
    }
    if input
        .bytes()
        .any(|x| !matches!(x, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return f64::NAN;
    }
    input.parse().unwrap_or(f64::NAN)
}

impl Value {
    /// Numeric conversion used by the typed scalar and fixed array setters.
    /// JS BigInt cannot be implicitly assigned to a numeric TypedArray.
    pub fn to_number(&self) -> Result<f64> {
        self.number_inner(&mut HashSet::new())
    }

    fn number_inner(&self, seen: &mut HashSet<usize>) -> Result<f64> {
        Ok(match self {
            Self::Number(x) => *x,
            Self::Null => 0.0,
            Self::Bool(b) => f64::from(*b),
            Self::Undefined | Self::Hole => UNDEFINED_NUMBER,
            Self::String(s) => parse_js_number(s),
            Self::Wtf16(_) => f64::NAN,
            Self::BigInt(_) => return Err("Cannot convert a BigInt value to a number".into()),
            Self::Object(object) => {
                if !seen.insert(object.id()) {
                    return Ok(0.0);
                }
                match &*object.read() {
                    Node::Date(ms) => *ms,
                    Node::Array(v) if v.is_empty() => 0.0,
                    Node::Array(v) if v.len() == 1 => v[0].array_number(seen)?,
                    Node::Typed(a) if a.is_empty() => 0.0,
                    Node::Typed(a) if a.len() == 1 => a.get(0).array_number(seen)?,
                    _ => f64::NAN,
                }
            }
        })
    }

    // Array.toString joins elements; a single empty element gives "".
    fn array_number(&self, seen: &mut HashSet<usize>) -> Result<f64> {
        match self {
            Self::Hole | Self::Undefined | Self::Null => Ok(0.0),
            Self::BigInt(digits) => Ok(parse_js_number(digits)),
            Self::Bool(_) => Ok(f64::NAN),
            Self::Number(n) if *n == 0.0 => Ok(0.0),
            Self::Object(object) if matches!(&*object.read(), Node::Date(_)) => Ok(f64::NAN),
            _ => self.number_inner(seen),
        }
    }
}

/// Use the shortest round-tripping digits, then apply ECMAScript's decimal
/// placement rules. State hashes depend on the exact bytes, including '+'
/// on positive exponents and the absence of '.0' on integral values.
pub(crate) fn js_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if value.is_nan() {
        return "NaN".into();
    }
    if value < 0.0 {
        return format!("-{}", js_number(-value));
    }
    if value.is_infinite() {
        return "Infinity".into();
    }
    if value.fract() == 0.0 && value <= 9_007_199_254_740_991.0 {
        return (value as u64).to_string();
    }
    let repr = serde_json::Number::from_f64(value).unwrap().to_string();
    let (mantissa, exponent) = repr
        .split_once('e')
        .map_or((repr.as_str(), 0), |(m, e)| (m, e.parse::<i32>().unwrap()));
    let mut point = mantissa.find('.').unwrap_or(mantissa.len()) as i32 + exponent;
    let digits = mantissa.replace('.', "");
    let significant = digits.trim_start_matches('0');
    point -= (digits.len() - significant.len()) as i32;
    let significant = significant.trim_end_matches('0');
    if !(-5..=21).contains(&point) {
        let mut scientific = significant.to_owned();
        if scientific.len() > 1 {
            scientific.insert(1, '.');
        }
        return format!("{scientific}e{:+}", point - 1);
    }
    if point <= 0 {
        return format!("0.{}{significant}", "0".repeat((-point) as usize));
    }
    let mut decimal = significant.to_owned();
    if (point as usize) < decimal.len() {
        decimal.insert(point as usize, '.');
    } else {
        decimal.push_str(&"0".repeat(point as usize - decimal.len()));
    }
    decimal
}
