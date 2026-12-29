//! The parity transport is independent of minECS's wire format.
use crate::string;
use minecs::{Node, NumericType, Object, Result, TypedArray, Value};
use serde_json::{Map, Value as Json, json};
use std::collections::HashMap;

pub fn decode(input: &Json) -> Result<Value> {
    decode_inner(input, &mut Vec::new())
}

fn decode_inner(input: &Json, seen: &mut Vec<Object>) -> Result<Value> {
    if !input.is_array() && !input.is_object() {
        return Ok(Value::from_json(input));
    }
    let tag = input.get("$").and_then(Json::as_str);
    match tag {
        Some("undefined") => return Ok(Value::Undefined),
        Some("hole") => return Ok(Value::Hole),
        Some("-0") => return Ok(Value::Number(-0.0)),
        Some("nan") => return Ok(Value::Number(f64::NAN)),
        Some("inf") => return Ok(Value::Number(f64::INFINITY)),
        Some("-inf") => return Ok(Value::Number(f64::NEG_INFINITY)),
        Some("bigint") => return Ok(Value::BigInt(string(input, "value")?.into())),
        Some("utf16") => {
            let units = input["units"]
                .as_array()
                .ok_or("expected UTF-16 units")?
                .iter()
                .map(|n| {
                    n.as_u64()
                        .and_then(|n| u16::try_from(n).ok())
                        .ok_or_else(|| "invalid UTF-16 unit".into())
                })
                .collect::<Result<_>>()?;
            return Ok(Value::from_utf16(units));
        }
        Some("ref") => {
            let id = input["id"].as_u64().ok_or("expected reference number")? as usize;
            return Ok(Value::Object(
                seen.get(id)
                    .ok_or_else(|| format!("unknown object reference {id}"))?
                    .clone(),
            ));
        }
        _ => {}
    }
    // Reserve the number before decoding children. A child can point back here.
    let object = Object::new(Node::Object(Vec::new()));
    seen.push(object.clone());
    let mut child = |v: &Json| decode_inner(v, seen);
    let items = |key: &str| {
        input[key]
            .as_array()
            .ok_or_else(|| format!("expected {key} array"))
    };
    let node = match tag {
        Some("map") => Node::Map(
            items("entries")?
                .iter()
                .map(|pair| Ok((child(&pair[0])?, child(&pair[1])?)))
                .collect::<Result<_>>()?,
        ),
        Some("set") => Node::Set(items("values")?.iter().map(child).collect::<Result<_>>()?),
        Some("typed") => {
            let name = string(input, "name")?;
            let kind = NumericType::from_name(name)
                .ok_or_else(|| format!("unknown typed array {name}"))?;
            let values = items("data")?
                .iter()
                .map(child)
                .collect::<Result<Vec<_>>>()?;
            Node::Typed(TypedArray::from_values(kind, &values)?)
        }
        Some("date") => Node::Date(child(&input["ms"])?.to_number()?),
        Some("object") => {
            // Repeated definitions retain the first key position and the
            // last value. Decode every entry to preserve graph numbering.
            let value = Value::Object(object);
            for pair in items("entries")? {
                let name = pair[0].as_str().ok_or("expected property name")?;
                value.set(name, child(&pair[1])?)?;
            }
            return Ok(value);
        }
        Some(other) => return Err(format!("unknown tagged value {other}")),
        None => match input {
            Json::Array(arr) => Node::Array(arr.iter().map(child).collect::<Result<_>>()?),
            Json::Object(props) => Node::Object(
                props
                    .iter()
                    .map(|(key, v)| Ok((key.into(), child(v)?)))
                    .collect::<Result<_>>()?,
            ),
            _ => return Err("expected a compound value".into()),
        },
    };
    *object.write() = node;
    Ok(Value::Object(object))
}

#[derive(Default)]
pub struct Encoder {
    // Keep observed objects alive. A subsequent fixed-array read may create a
    // different temporary view at an address the allocator would otherwise reuse.
    seen: HashMap<usize, (usize, Object)>,
}

impl Encoder {
    pub fn encode(&mut self, value: &Value) -> Json {
        match value {
            Value::Null => Json::Null,
            Value::Undefined => json!({"$":"undefined"}),
            Value::Hole => json!({"$":"hole"}),
            Value::Number(n) if n.is_nan() => json!({"$":"nan"}),
            Value::Number(n) if n.to_bits() == (-0.0f64).to_bits() => json!({"$":"-0"}),
            Value::Number(n) if n.is_infinite() => {
                json!({"$": if n.is_sign_negative() {"-inf"} else {"inf"}})
            }
            Value::Number(n) => json!(n),
            Value::String(s) => json!(s),
            Value::Bool(b) => Json::Bool(*b),
            Value::Wtf16(units) => json!({"$":"utf16","units":units}),
            Value::BigInt(digits) => json!({"$":"bigint","value":digits}),
            Value::Object(object) => {
                if let Some((id, _)) = self.seen.get(&object.id()) {
                    return json!({"$":"ref","id":id});
                }
                self.seen
                    .insert(object.id(), (self.seen.len(), object.clone()));
                match &*object.read() {
                    Node::Object(entries) => {
                        if entries.iter().any(|(key, _)| key == "$") {
                            let entries = entries
                                .iter()
                                .map(|(k, v)| json!([k.as_str(), self.encode(v)]))
                                .collect::<Vec<_>>();
                            return json!({"$":"object","entries":entries});
                        }
                        let props: Map<_, _> = entries
                            .iter()
                            .map(|(k, v)| (k.to_string(), self.encode(v)))
                            .collect();
                        Json::Object(props)
                    }
                    Node::Array(items) => {
                        Json::Array(items.iter().map(|item| self.encode(item)).collect())
                    }
                    Node::Map(entries) => {
                        let entries = entries
                            .iter()
                            .map(|(k, v)| json!([self.encode(k), self.encode(v)]))
                            .collect::<Vec<_>>();
                        json!({"$":"map","entries":entries})
                    }
                    Node::Set(values) => {
                        let values = values.iter().map(|v| self.encode(v)).collect::<Vec<_>>();
                        json!({"$":"set","values":values})
                    }
                    Node::Date(ms) => json!({"$":"date","ms":self.encode(&Value::Number(*ms))}),
                    Node::Typed(items) => {
                        let data = items
                            .values()
                            .iter()
                            .map(|v| self.encode(v))
                            .collect::<Vec<_>>();
                        json!({"$":"typed","name":items.kind().name(),"data":data})
                    }
                    Node::Projected { source, .. } => self.encode(source),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_identity_holes_special_numbers_and_reserved_keys() {
        let input = json!({
            "self":{"$":"ref","id":0},
            "data":[null, {"$":"hole"}, {"$":"undefined"}, {"$":"-0"}, {"$":"nan"}, {"$":"inf"}, {"$":"-inf"}],
            "units":{"$":"utf16","units":[55296,65]},
            "copy":{"$":"ref","id":1},
            "literal":{"$":"object","entries":[["$", "tag"]]},
            "map":{"$":"map","entries":[[{"$":"ref","id":1},{"$":"set","values":[{"$":"date","ms":5.0}]}]]},
            "array":{"$":"typed","name":"BigInt64Array","data":[{"$":"bigint","value":"-2"}]}
        });
        let decoded = decode(&input).unwrap();
        assert_eq!(Encoder::default().encode(&decoded), input);
        assert!(decode(&json!({"$":"ref","id":0})).is_err());
        assert!(decode(&json!({"$":"invalid"})).is_err());
    }
}
