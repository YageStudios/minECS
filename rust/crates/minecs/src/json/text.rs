use crate::{Result, Value};

/// Use the shortest round-tripping digits, then apply ECMAScript's decimal
/// placement rules. State hashes depend on the exact bytes, including '+'
/// on positive exponents and the absence of '.0' on integral values.
pub(super) fn js_number(value: f64) -> String {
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

fn write_json(value: &serde_json::Value, out: &mut String) {
    use serde_json::Value as Json;
    match value {
        Json::Number(n) => out.push_str(&js_number(n.as_f64().unwrap())),
        Json::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        Json::Object(fields) => {
            out.push('{');
            for (i, (k, v)) in fields.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap());
                out.push(':');
                write_json(v, out);
            }
            out.push('}');
        }
        _ => out.push_str(&value.to_string()),
    }
}

impl Value {
    /// Stringify a snapshot for JavaScript-compatible JSON text and hashing.
    pub fn stringify(&self) -> Result<String> {
        let mut out = String::new();
        write_json(&self.try_to_json()?, &mut out);
        Ok(out)
    }
    pub fn parse_json(text: &str) -> Result<Self> {
        let json = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Ok(Self::from_json(&json))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn javascript_exponents_and_zero() {
        assert_eq!(
            Value::array(
                [
                    0.0,
                    -0.0,
                    0.01,
                    1e-6,
                    1e-7,
                    1e20,
                    1e21,
                    5e-324,
                    -1.2e40,
                    f64::NAN
                ]
                .map(Value::from)
            )
            .stringify()
            .unwrap(),
            "[0,0,0.01,0.000001,1e-7,100000000000000000000,1e+21,5e-324,-1.2e+40,null]"
        );
    }
}
