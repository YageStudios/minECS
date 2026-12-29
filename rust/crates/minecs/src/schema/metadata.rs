use super::{FieldType, Schema};
use serde_json::{Map, Value as Json, json};

impl FieldType {
    fn metadata(&self) -> Json {
        match self {
            Self::Any => json!({}),
            Self::Array(item) | Self::Fixed(item, _) => {
                json!({"type":"array","items":item.metadata()})
            }
            Self::EntityArray => json!({"type":"array","items":{"type":"number"}}),
            Self::Nested(schema) => schema.object_metadata(),
            Self::Map(item) => json!({
                "type":"object", "additionalProperties":false,
                "patternProperties":{".*":item.metadata()}
            }),
            Self::Enum(variants) => json!({
                "type":"number",
                "enum":variants.iter().map(|(_,n)| *n).collect::<Vec<_>>(),
                "options":{"enum_titles":variants.iter().map(|(name,_)| name).collect::<Vec<_>>()}
            }),
            _ => json!({"type":self.schema_type()}),
        }
    }
}

impl Schema {
    /// Decorator-style JSON Schema for editors and compatibility tooling.
    /// Use [Schema::fields] for concrete typed array widths and flags.
    pub fn json_schema(&self) -> Json {
        if self.is_tag() {
            return Json::Bool(false);
        }
        let mut metadata = self.object_metadata();
        metadata["$comment"] = self.name.clone().into();
        metadata
    }

    fn object_metadata(&self) -> Json {
        let mut properties = Map::new();
        for field in self.declared_fields() {
            let mut property = field.kind.metadata();
            if let Some(default) = &field.default {
                property["default"] = default.to_json();
            }
            let reserved = self.is_component && field.name == "type";
            if field.kind != FieldType::Any
                && (reserved || field.nullable || !field.secondary.is_empty())
            {
                let mut types = vec![field.kind.schema_type()];
                types.extend(field.secondary.iter().map(FieldType::schema_type));
                if field.nullable || reserved {
                    // @defaultValue runs first. Its non-null type occupies
                    // the first position, even when @type contributes another.
                    let default = field.default_type();
                    if let Some(kind) = &default {
                        if let Some(i) = types.iter().position(|&name| name == kind.schema_type()) {
                            types[..=i].rotate_right(1);
                        }
                    }
                    if field.nullable {
                        let at = if field.nullable_applied_first {
                            usize::from(default.is_some() && !field.null_before_default)
                        } else {
                            types.len()
                        };
                        types.insert(at, "null");
                    }
                }
                if reserved && !types.contains(&"string") {
                    types.push("string");
                }
                property["type"] = if types.len() == 1 {
                    types[0].into()
                } else {
                    types.into()
                };
            }
            properties.insert(field.name.clone(), property);
        }
        if self.is_component && !properties.contains_key("type") {
            properties.insert("type".into(), json!({"type":"string"}));
        }
        json!({"type":"object","additionalProperties":false,"properties":properties,"required":self.required_keys})
    }
}
