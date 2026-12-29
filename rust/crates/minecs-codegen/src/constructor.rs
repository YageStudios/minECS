//! Row lowering. A missing field, null and undefined are distinct JS inputs.
use super::Property;
use minecs::{Schema, Value};
use std::fmt::{self, Write};

pub fn methods(out: &mut String, schema: &Schema, name: &str, fields: &[Property]) -> fmt::Result {
    // Every primitive numeric property accepts all JS numbers. Validate a
    // complete bag to catch a required literal key without a matching column.
    let numeric = !fields.is_empty()
        && fields.iter().all(|field| field.input() == "f64")
        && schema
            .validate(&Value::object(
                schema.fields.iter().map(|f| (f.name.as_str(), 0.into())),
            ))
            .is_ok();
    let row = if fields.is_empty() { "_row" } else { "row" };
    writeln!(
        out,
        "
    /// Add a complete row, resetting prior values in a reused slot.
    pub fn add(self, world: &mut ecs::World, eid: u32, {row}: {name}Row) -> ecs::Result<()> {{"
    )?;
    if numeric {
        let mut columns: Vec<_> = fields.iter().collect();
        columns.sort_by_key(|field| field.column);
        let args = columns
            .iter()
            .map(|field| format!("row.{}", field.ident))
            .collect::<Vec<_>>()
            .join(", ");
        if fields.len() > 2 {
            writeln!(out, "        let values = [{args}];")?;
            writeln!(out, "        world.add_numbers(self.id(), eid, &values)")?;
        } else {
            writeln!(out, "        world.add_numbers(self.id(), eid, &[{args}])")?;
        }
    } else if fields.is_empty() {
        writeln!(
            out,
            "        self.add_value(world, eid, &ecs::Value::Undefined, true)"
        )?;
    } else {
        let inputs = fields
            .iter()
            .map(|field| {
                let key = &field.key;
                let ident = &field.ident;
                let value = match field.input() {
                    "f64" => format!("ecs::Value::Number(row.{ident})"),
                    "bool" => format!("ecs::Value::Bool(row.{ident})"),
                    _ => format!("row.{ident}"),
                };
                format!("({key}, {value})")
            })
            .collect::<Vec<_>>();
        if let [entry] = inputs.as_slice() {
            writeln!(out, "        let data = ecs::Value::object([{entry}]);")?;
        } else {
            writeln!(out, "        let data = ecs::Value::object([")?;
            for entry in inputs {
                writeln!(out, "            {entry},")?;
            }
            writeln!(out, "        ]);")?;
        }
        writeln!(out, "        self.add_value(world, eid, &data, true)")?;
    }
    writeln!(out, "    }}")?;
    if numeric {
        // End all borrows of the input object before running init callbacks.
        writeln!(
            out,
            "
    fn complete_row(data: &ecs::Value) -> Option<{name}Row> {{
        let ecs::Value::Object(object) = data else {{
            return None;
        }};
        if !matches!(&*object.read(), ecs::Node::Object(entries) if entries.len() == {}) {{
            return None;
        }}",
            fields.len()
        )?;
        for property in fields {
            writeln!(
                out,
                "        let ecs::Value::Number(value_{}) = data.get({})? else {{
            return None;
        }};",
                property.ident, property.key
            )?;
        }
        writeln!(out, "        Some({name}Row {{")?;
        for property in fields {
            writeln!(
                out,
                "            {}: value_{},",
                property.ident, property.ident
            )?;
        }
        writeln!(
            out,
            "        }})
    }}"
        )?;
    }
    writeln!(
        out,
        "
    /// Use ordinary schema validation, defaults and override side effects.
    pub fn add_value(
        self,
        world: &mut ecs::World,
        eid: u32,
        data: &ecs::Value,
        reset: bool,
    ) -> ecs::Result<()> {{"
    )?;
    if numeric {
        // add_component checks liveness and membership before inspecting
        // overrides. An excluded component may also fail late registration.
        writeln!(
            out,
            "        if reset
            && world.entity_exists(eid)
            && world.is_component_registered(self.id())
            && !world.has_component(self.id(), eid)
        {{
            if let Some(row) = Self::complete_row(data) {{
                return self.add(world, eid, row);
            }}
        }}"
        )?;
    }
    writeln!(
        out,
        "        world.add_component(self.id(), eid, data, reset)
    }}"
    )
}
