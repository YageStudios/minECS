use crate::values::decode;
use minecs::{Field, FieldType, Result, Schema};
use serde_json::Value as Json;

fn kind(spec: &Json) -> Result<FieldType> {
    use FieldType::*;
    if let Some(elements) = spec.as_array() {
        let item = elements.first().ok_or("missing array element type")?;
        let inner = Box::new(kind(item)?);
        return match elements.get(1).and_then(Json::as_u64) {
            Some(length) => Ok(Fixed(inner, length as usize)),
            None => Ok(Array(inner)),
        };
    }
    if let Some(sub) = spec.get("set") {
        return Ok(Map(Box::new(kind(sub)?)));
    }
    if let Some(fields) = spec.get("nested") {
        return Ok(Nested(Box::new(schema("Nested", fields)?)));
    }
    if let Some(choices) = spec.get("enum").and_then(Json::as_object) {
        return Ok(Enum(
            choices
                .iter()
                .map(|(key, value)| Ok((key.clone(), value.as_f64().ok_or("invalid enum value")?)))
                .collect::<Result<_>>()?,
        ));
    }
    let name = spec.as_str().ok_or("invalid field type")?;
    FieldType::from_name(name).ok_or_else(|| format!("unknown field type {name}"))
}

pub fn schema(name: &str, fields: &Json) -> Result<Schema> {
    let mut schema = Schema::new(name);
    if let Some(properties) = fields.as_object() {
        for (key, spec) in properties {
            let mut field = Field::new(key, kind(spec.get("type").unwrap_or(spec))?);
            if let Some(value) = spec.get("default") {
                field = field.default_value(decode(value)?);
            }
            if spec["required"] == true {
                field = field.required();
            }
            if spec["nullable"] == true {
                field = field.nullable();
            }
            schema = schema.field(field);
        }
    }
    Ok(schema)
}
