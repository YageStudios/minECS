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

fn write_json(
    value: &Value,
    out: &mut String,
    active: &mut std::collections::HashSet<usize>,
) -> Result<()> {
    use crate::Node;
    match value {
        Value::Number(n) if n.is_finite() => out.push_str(&js_number(*n)),
        Value::Wtf16(units) => {
            out.push('"');
            for decoded in char::decode_utf16(units.iter().copied()) {
                match decoded {
                    Ok(ch) => {
                        let escaped = serde_json::to_string(&ch).unwrap();
                        out.push_str(&escaped[1..escaped.len() - 1]);
                    }
                    Err(err) => out.push_str(&format!("\\u{:04x}", err.unpaired_surrogate())),
                }
            }
            out.push('"');
        }
        Value::Object(object) => {
            if !active.insert(object.id()) {
                return Err("Converting circular structure to JSON".into());
            }
            match &*object.read() {
                Node::Array(items) => {
                    out.push('[');
                    for (i, item) in items.iter().enumerate() {
                        if i != 0 {
                            out.push(',');
                        }
                        write_json(item, out, active)?;
                    }
                    out.push(']');
                }
                Node::Object(fields) => {
                    out.push('{');
                    let mut first = true;
                    for (key, item) in fields {
                        item.json_property(active, |item, active| {
                            if !first {
                                out.push(',');
                            }
                            first = false;
                            out.push_str(&serde_json::to_string(key).unwrap());
                            out.push(':');
                            write_json(item, out, active)
                        })?;
                    }
                    out.push('}');
                }
                Node::Typed(array) => {
                    out.push('{');
                    for i in 0..array.len() {
                        if i > 0 {
                            out.push(',');
                        }
                        out.push_str(&format!("\"{i}\":"));
                        write_json(&array.get(i), out, active)?;
                    }
                    out.push('}');
                }
                Node::Projected { source, to_json } => {
                    write_json(&to_json(source)?.json_replacement(), out, active)?
                }
                _ => out.push_str(&value.try_to_json()?.to_string()),
            }
            active.remove(&object.id());
        }
        _ => out.push_str(&value.try_to_json()?.to_string()),
    }
    Ok(())
}

/// Serde strings are Unicode, while JSON can contain lone UTF-16 surrogates.
/// On that path let serde parse the structure, escaping both Unicode escapes
/// and literal backslashes so we can decode the strings as UTF-16 afterwards.
fn allow_surrogates(text: &str) -> Result<Value> {
    let mut escaped = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        escaped.push(ch);
        if ch != '\\' {
            continue;
        }
        match chars.next().ok_or("incomplete JSON escape")? {
            'u' => escaped.push_str("\\u"),
            '\\' => escaped.push_str("\\\\\\"),
            ch => escaped.push(ch),
        }
    }
    fn decode(s: &str) -> Result<Value> {
        let mut units = Vec::new();
        let mut chars = s.encode_utf16();
        while let Some(c) = chars.next() {
            if c == 92 {
                match chars.next() {
                    Some(92) => units.push(92),
                    Some(117) => {
                        let mut unit = 0u16;
                        for _ in 0..4 {
                            let digit = chars
                                .next()
                                .and_then(|x| char::from_u32(x as u32))
                                .and_then(|ch| ch.to_digit(16))
                                .ok_or("invalid JSON escape")?;
                            unit = (unit << 4) | digit as u16;
                        }
                        units.push(unit);
                    }
                    _ => return Err("invalid JSON escape".into()),
                }
            } else {
                units.push(c);
            }
        }
        Ok(Value::from_utf16(units))
    }
    fn convert(value: &serde_json::Value) -> Result<Value> {
        use serde_json::Value as Json;
        match value {
            Json::String(s) => decode(s),
            Json::Array(items) => Ok(Value::array(
                items.iter().map(convert).collect::<Result<Vec<_>>>()?,
            )),
            Json::Object(fields) => {
                let mut values = Vec::new();
                for (key, v) in fields {
                    let Value::String(name) = decode(key)? else {
                        return Err("minECS - invalid Unicode property name".into());
                    };
                    values.push((name, convert(v)?));
                }
                Ok(Value::object(values))
            }
            _ => Ok(Value::from_json(value)),
        }
    }
    convert(&serde_json::from_str(&escaped).map_err(|e| e.to_string())?)
}

impl Value {
    /// Stringify a snapshot for JavaScript-compatible JSON text and hashing.
    pub fn stringify(&self) -> Result<String> {
        let mut out = String::new();
        write_json(self, &mut out, &mut Default::default())?;
        Ok(out)
    }
    /// Parse JSON text, retaining unpaired UTF-16 escapes in string values.
    pub fn parse_json(text: &str) -> Result<Self> {
        match serde_json::from_str(text) {
            Ok(json) => Ok(Self::from_json(&json)),
            Err(_) if text.contains("\\u") => allow_surrogates(text),
            Err(e) => Err(e.to_string()),
        }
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
