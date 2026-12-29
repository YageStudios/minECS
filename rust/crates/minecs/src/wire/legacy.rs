//! Read-only compatibility with the version 4 and 5 entity sections. These
//! formats infer membership from values and store complex data in trailing JSON.
use super::column_plan;
use super::io::Reader;
use crate::{FieldType, Node, Result, Value, World};
use serde_json::Value as Json;

pub(super) fn read_legacy(world: &mut World, reader: &mut Reader<'_>) -> Result<()> {
    let keys = column_plan(world);
    let length = reader.u32()? as usize;
    let mut rows = Reader::new(reader.take(length)?);
    let json_len = reader.u32()? as usize;
    let json: Json = serde_json::from_str(&reader.latin1(json_len)?)
        .map_err(|err| format!("minECS - invalid legacy JSON: {err}"))?;

    while rows.pos < rows.bytes.len() {
        let pid = rows.u16()? as usize;
        let &(cid, field) = keys.get(pid).ok_or("minECS - invalid column number")?;
        let schema = &world.schemas[cid];
        let component = world.components[cid]
            .as_mut()
            .expect("registered component");
        let masks = &mut world.masks[component.generation];
        for _ in 0..rows.u32()? {
            // Even narrow legacy payloads use 32-bit ids in the entity section.
            let eid = rows.u32()?;
            if eid >= world.size || !world.entities.has(eid) {
                return Err("minECS - entity does not exist in the world.".to_owned());
            }
            if masks[eid as usize] & component.bitflag == 0 {
                component.store.add(schema, eid, &Value::Undefined, true)?;
                masks[eid as usize] |= component.bitflag;
            }
            let Some(column) = component.store.columns.get_mut(field) else {
                continue;
            };
            if let Some(kind) = column.kind() {
                if column.is_fixed() {
                    for _ in 0..rows.array_index(column.index_bytes())? {
                        let index = rows.array_index(column.index_bytes())?;
                        let n = rows.number(kind)?;
                        if index < column.length() {
                            column.set(eid, index, n);
                        }
                    }
                } else {
                    column.set_number(eid, rows.number(kind)?);
                }
                continue;
            }
            let descriptor = &schema.fields[field];
            if let Some(value) = json
                .get(eid.to_string())
                .and_then(|entity| entity.get(&schema.name))
                .and_then(|component| component.get(&descriptor.name))
            {
                rows.u8()?;
                column.replace(eid, revive(value)?)?;
            } else {
                let value = read_inline(&mut rows, &descriptor.kind)?;
                if !matches!(value, Value::Undefined) {
                    column.replace(eid, value)?;
                }
            }
        }
    }
    Ok(())
}

fn read_inline(reader: &mut Reader<'_>, kind: &FieldType) -> Result<Value> {
    match reader.u8()? {
        254 => return Ok(Value::Null),
        255 => return Ok(Value::Undefined),
        _ => {}
    }
    match kind {
        FieldType::String => {
            let len = reader.u8()?;
            Ok(Value::String(reader.latin1(len as usize)?))
        }
        FieldType::Boolean => Ok(Value::Bool(reader.u8()? == 1)),
        FieldType::Array(_) | FieldType::Fixed(_, _) | FieldType::EntityArray => {
            let item = match kind {
                FieldType::Array(item) | FieldType::Fixed(item, _) => item.as_ref(),
                _ => &FieldType::Number,
            };
            let mut array = Vec::new();
            for _ in 0..reader.u16()? {
                array.push(read_inline(reader, item)?);
            }
            Ok(Value::array(array))
        }
        FieldType::Nested(schema) => {
            let mut entries = Vec::new();
            for field in schema.declared_fields() {
                entries.push((field.name.clone(), read_inline(reader, &field.kind)?));
            }
            if schema.is_component && !schema.is_tag() && !entries.iter().any(|(k, _)| k == "type")
            {
                entries.push(("type".to_owned(), read_inline(reader, &FieldType::String)?));
            }
            Ok(Value::object(entries))
        }
        FieldType::Object | FieldType::Map(_) | FieldType::Any => {
            Err("minECS - missing complex value in legacy payload".to_owned())
        }
        _ => Ok(Value::Number(reader.f64()?)),
    }
}

fn revive(value: &Json) -> Result<Value> {
    match value {
        Json::Array(array) => array
            .iter()
            .map(revive)
            .collect::<Result<Vec<_>>>()
            .map(Value::array),
        Json::Object(o) if o.get("dataType").and_then(Json::as_str) == Some("Map") => {
            let entries = o
                .get("value")
                .and_then(Json::as_array)
                .ok_or("minECS - invalid legacy Map")?;
            let mut map = Vec::new();
            for pair in entries {
                let pair = pair
                    .as_array()
                    .filter(|p| p.len() >= 2)
                    .ok_or("minECS - invalid legacy Map entry")?;
                map.push((revive(&pair[0])?, revive(&pair[1])?));
            }
            Ok(Node::Map(map).into())
        }
        Json::Object(o) if o.get("dataType").and_then(Json::as_str) == Some("Set") => {
            let entries = o
                .get("value")
                .and_then(Json::as_array)
                .ok_or("minECS - invalid legacy Set")?;
            let set = entries.iter().map(revive).collect::<Result<_>>()?;
            Ok(Node::Set(set).into())
        }
        Json::Object(o) => {
            let mut pairs = Vec::new();
            for (key, value) in o {
                pairs.push((key, revive(value)?));
            }
            Ok(Value::object(pairs))
        }
        _ => Ok(Value::from_json(value)),
    }
}
