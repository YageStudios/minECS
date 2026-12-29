//! Resolve each override before validation. A private copy restarts the
//! traversal, which is visible to callbacks in earlier fields.
use super::{Field, Schema};
use crate::{Node, Object, Result, Value};

impl Field {
    fn converts_typed_array(&self) -> bool {
        self.kind.is_array() || self.secondary.iter().any(|kind| kind.is_array())
    }
}

impl Schema {
    pub(crate) fn prepare_overrides(&self, input: &Value) -> Result<Option<Value>> {
        let original = match input {
            Value::Object(object) => match &*object.read() {
                Node::Object(fields) if !fields.is_empty() => {
                    if fields
                        .iter()
                        .all(|(_, value)| !matches!(value, Value::Object(_)))
                    {
                        return Ok(Some(input.clone()));
                    }
                    object
                }
                Node::Array(v) if v.iter().any(|item| !matches!(item, Value::Hole)) => {
                    return Ok(Some(input.clone()));
                }
                Node::Typed(v) if !v.is_empty() => return Ok(Some(input.clone())),
                _ => return Ok(None),
            },
            Value::String(s) if !s.is_empty() => return Ok(Some(input.clone())),
            Value::Wtf16(units) if !units.is_empty() => return Ok(Some(input.clone())),
            _ => return Ok(None),
        };

        for i in self.store_indices() {
            if self.is_type_column(i) {
                continue;
            }
            let field = &self.fields[i];
            let Some(Value::Object(object)) = input.get(&field.name) else {
                continue;
            };
            let copy = match &*object.read() {
                Node::Typed(_) => field.converts_typed_array(),
                Node::Projected { .. } | Node::Date(_) => original.integrity().is_some(),
                _ => false,
            };
            if copy {
                return self.copy_overrides(input).map(Some);
            }
            if let Some(projected) = Value::Object(object).projection()? {
                input.set(&field.name, projected)?;
            }
        }
        Ok(Some(input.clone()))
    }

    pub(crate) fn copy_overrides(&self, input: &Value) -> Result<Value> {
        let Value::Object(original) = input else {
            return Err("must be object".into());
        };
        let output = self.copy_properties(original)?;
        for i in self.store_indices() {
            if self.is_type_column(i) {
                continue;
            }
            let field = &self.fields[i];
            let value = match output.get(&field.name) {
                Some(value) => value,
                None => {
                    // A callback can add a property to the original after the
                    // shallow copy. An explicit undefined on the copy wins.
                    let value = match input.get(&field.name) {
                        None | Some(Value::Undefined) => continue,
                        Some(value) => value,
                    };
                    output.set(&field.name, value.clone())?;
                    value
                }
            };
            let Value::Object(object) = value else {
                continue;
            };
            if field.converts_typed_array() {
                if let Node::Typed(items) = &*object.read() {
                    output.set(&field.name, Value::array(items.values()))?;
                    continue;
                }
            }
            if let Some(projected) = Value::Object(object).projection()? {
                output.set(&field.name, projected)?;
            }
        }
        Ok(output)
    }

    // copyOverrides assigns into {}. An own __proto__ key on the source
    // contributes the parent's enumerable values to validation. Materialize
    // just these data properties in the private copy, keeping own keys first.
    fn copy_properties(&self, original: &Object) -> Result<Value> {
        let Node::Object(mut fields) = original.read().clone() else {
            return Err("must be object".into());
        };
        let Some(at) = fields.iter().position(|(name, _)| name == "__proto__") else {
            return Ok(Node::Object(fields).into());
        };
        let (_, prototype) = fields.remove(at);
        let copy: Value = Node::Object(fields).into();
        let Value::Object(parent) = prototype else {
            return Ok(copy);
        };
        let inherit = |key: &str, value: Value| {
            // An inherited undefined is skipped by the write plan. In
            // particular it must not erase a residual when reset is false.
            if (value == Value::Undefined && self.field_index(key).is_some())
                || copy.get(key).is_some()
            {
                return Ok(());
            }
            copy.set(key, value)
        };
        match &*parent.read() {
            Node::Object(properties) => {
                for (key, value) in properties {
                    inherit(key, value.clone())?;
                }
            }
            Node::Array(items) => {
                for (index, value) in items.iter().enumerate() {
                    if !matches!(value, Value::Hole) {
                        inherit(&index.to_string(), value.clone())?;
                    }
                }
            }
            Node::Typed(items) => {
                for index in 0..items.len() {
                    inherit(&index.to_string(), items.get(index))?;
                }
            }
            _ => {}
        }
        Ok(copy)
    }
}
