use super::{Field, FieldType, Schema, TypeProperty};
use crate::{Node, Result, Value};

impl FieldType {
    fn accepts_each<'a>(&self, items: impl Iterator<Item = &'a Value>) -> bool {
        // Ajv visits later siblings after an error. Their nested defaults
        // are visible on the caller's object even when insertion fails.
        let mut valid = true;
        for value in items {
            valid &= self.accepts(value);
        }
        valid
    }

    fn accepts(&self, value: &Value) -> bool {
        match self {
            Self::Any => true,
            Self::Null => matches!(value, Value::Null),
            Self::String => matches!(value, Value::String(_) | Value::Wtf16(_)),
            Self::Boolean => matches!(value, Value::Bool(_)),
            Self::Enum(variants) => variants.iter().any(|(_, n)| *value == Value::Number(*n)),
            Self::EntityArray => Self::Array(Box::new(Self::Number)).accepts(value),
            Self::Array(item) | Self::Fixed(item, _) => {
                let Value::Object(array) = value else {
                    return false;
                };
                let Node::Array(items) = &*array.read() else {
                    return false;
                };
                item.accepts_each(items.iter())
            }
            Self::Nested(schema) => schema.validate(value).is_ok(),
            Self::Map(item) => {
                let Value::Object(object) = value else {
                    return false;
                };
                match &*object.read() {
                    Node::Array(_) => false,
                    Node::Object(fields) => item.accepts_each(fields.iter().map(|(_, v)| v)),
                    Node::Typed(items) => (0..items.len()).all(|i| item.accepts(&items.get(i))),
                    // Map and Set have no enumerable string properties.
                    _ => true,
                }
            }
            Self::Object => {
                matches!(value, Value::Object(o) if !matches!(&*o.read(),Node::Array(_)))
            }
            // Ajv is configured with strict:false. NaN and infinity are numbers.
            _ => matches!(value, Value::Number(_)),
        }
    }
}

impl Field {
    fn accepts(&self, value: &Value) -> bool {
        // An enum constrains the entire union, including defaults and null.
        if matches!(self.kind, FieldType::Enum(_)) {
            return self.kind.accepts(value);
        }
        (self.nullable && *value == Value::Null)
            || self.kind.accepts(value)
            || self.secondary.iter().any(|kind| kind.accepts(value))
    }

    /// Ajv compiles defaults through JSON literals. In particular object
    /// defaults are independent copies and a typed array becomes an index map.
    fn default_copy(&self) -> Result<Option<Value>> {
        self.default
            .as_ref()
            .map(|value| {
                Ok(match value {
                    Value::Number(n) if !n.is_finite() => Value::Null,
                    Value::Number(n) if *n == 0.0 => Value::Number(0.0),
                    Value::Object(_) => Value::from_json(&value.try_to_json()?),
                    _ => value.clone(),
                })
            })
            .transpose()
    }
}

impl Schema {
    // A complete scalar bag in column order needs no projection or default
    // writes. Check names and types together to avoid repeated key searches.
    pub(crate) fn complete_scalars<'a>(
        &self,
        input: &'a Value,
    ) -> Option<std::cell::Ref<'a, [(crate::PropertyName, Value)]>> {
        let Value::Object(object) = input else {
            return None;
        };
        if self.needs_full_validation() {
            return None;
        }
        std::cell::Ref::filter_map(object.read(), |node| {
            let Node::Object(entries) = node else {
                return None;
            };
            let complete = entries.len() == self.fields.len()
                && entries
                    .iter()
                    .zip(&self.fields)
                    .all(|((key, value), field)| {
                        key == field.name.as_str()
                            && key != "type"
                            && !matches!(field.kind, FieldType::Fixed(..))
                            && matches!(
                                value,
                                Value::Number(_)
                                    | Value::Bool(_)
                                    | Value::String(_)
                                    | Value::Wtf16(_)
                            )
                            && field.accepts(value)
                    });
            complete.then_some(entries.as_slice())
        })
        .ok()
    }

    /// Validate a plain property bag and apply defaults in place, like
    /// `schema.validate` with Ajv's useDefaults. Component insertion prepares
    /// array overrides and projections before invoking this method.
    pub fn validate(&self, value: &Value) -> Result<()> {
        if self.is_tag() {
            return Ok(());
        }
        let Value::Object(object) = value else {
            return Err("must be object".into());
        };
        if !matches!(&*object.read(), Node::Object(_)) {
            return Err("must be object".into());
        }
        for field in self.declared_fields() {
            if field.default.is_some()
                && matches!(value.get(&field.name), None | Some(Value::Undefined))
            {
                if let Some(default) = field.default_copy()? {
                    value.set(&field.name, default)?;
                }
            }
        }

        // A literal @required key without a matching property cannot be
        // supplied, because the schema also rejects additional properties.
        let mut error = (self.unbound_requirements > 0)
            .then(|| "required key has no declared property".to_owned());
        // Check every key even if one fails, since nested defaults may still
        // change the caller's object under Ajv's allErrors setting.
        for field in self.declared_fields() {
            match value.get(&field.name) {
                None | Some(Value::Undefined) => {
                    if field.required {
                        error = Some(format!("missing required key {}", field.name));
                    }
                }
                // @Component appends "string" to the declared type union.
                // An enum constraint continues to apply to every alternative.
                Some(Value::String(_) | Value::Wtf16(_))
                    if self.is_component
                        && field.name == "type"
                        && !matches!(field.kind, FieldType::Enum(_)) => {}
                Some(v) if !field.accepts(&v) => {
                    error = Some(format!("invalid value for {}", field.name));
                }
                _ => {}
            }
        }
        if let Node::Object(entries) = &*object.read() {
            for (key, value) in entries {
                if key == "type" && self.is_component {
                    if self.type_property == TypeProperty::Implicit
                        && !matches!(value, Value::Undefined | Value::String(_) | Value::Wtf16(_))
                    {
                        error = Some("type must be string".into());
                    }
                } else if self.field_index(key).is_none() {
                    error = Some(format!("unknown key {key}"));
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    /// None means an empty override fails validation. Indices align with
    /// physical columns. Clone object defaults again before assigning a slot.
    pub fn defaults(&self) -> Option<Vec<Option<Value>>> {
        let probe: Value = Node::Object(vec![]).into();
        self.validate(&probe).ok()?;
        Some(
            self.fields
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    if self.is_type_column(i) {
                        None
                    } else {
                        probe.get(&field.name)
                    }
                })
                .collect(),
        )
    }

    pub(crate) fn prepare_overrides(&self, input: &Value) -> Result<Option<Value>> {
        let entries = match input {
            Value::Object(object) => match &*object.read() {
                Node::Object(fields) if !fields.is_empty() => fields.len(),
                Node::Array(v) if v.iter().any(|item| !matches!(item, Value::Hole)) => {
                    return Ok(Some(input.clone()));
                }
                Node::Typed(v) if !v.is_empty() => return Ok(Some(input.clone())),
                _ => 0,
            },
            Value::String(s) if !s.is_empty() => return Ok(Some(input.clone())),
            Value::Wtf16(units) if !units.is_empty() => return Ok(Some(input.clone())),
            _ => 0,
        };
        if entries == 0 {
            return Ok(None);
        }

        let mut output = input.clone();
        // Typed arrays are not JS Arrays. Convert only at the boundary of
        // array schemas, without replacing the caller's original typed value.
        for i in self.store_indices() {
            let field = &self.fields[i];
            if self.is_component && field.name == "type" {
                continue;
            }
            let Some(Value::Object(object)) = output.get(&field.name) else {
                continue;
            };
            if field.kind.is_array() {
                if let Node::Typed(items) = &*object.read() {
                    if output.same(input) {
                        let Value::Object(original) = input else {
                            unreachable!()
                        };
                        output = original.read().clone().into();
                    }
                    output.set(&field.name, Value::array(items.values()))?;
                    continue;
                }
            }
            if let Some(projected) = Value::Object(object).projection()? {
                output.set(&field.name, projected)?;
            }
        }
        Ok(Some(output))
    }
}
