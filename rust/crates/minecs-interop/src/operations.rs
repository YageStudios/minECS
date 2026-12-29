use crate::{
    component_ids, generated, string,
    values::{Encoder, decode},
};
use minecs::{FieldType, Result, Value, World};
use serde_json::{Value as Json, json};
use std::collections::HashMap;

fn entity(aliases: &HashMap<String, u32>, id: &Json) -> Result<u32> {
    if let Some(n) = id.as_u64() {
        return u32::try_from(n).map_err(|_| format!("invalid entity {n}"));
    }
    let name = id.as_str().ok_or("minECS - entity is undefined.")?;
    aliases
        .get(name)
        .copied()
        .ok_or_else(|| format!("unknown entity {name}"))
}

fn access(world: &mut World, op: &Json, aliases: &HashMap<String, u32>) -> Result<Json> {
    let cid = world.component_id(string(op, "component")?)?;
    let eid = entity(aliases, &op["entity"])?;
    let key = string(op, "field")?;
    let action = string(op, "op")?;
    let accessor = world.accessor(cid, eid)?;
    match action {
        "get" => return Ok(Encoder::default().encode(&accessor.read_named(world, key)?)),
        "set" => {
            accessor.write_named(world, key, &decode(&op["value"])?)?;
            return Ok(Json::Null);
        }
        "copy" => {
            let src = &op["source"];
            let id = world.component_id(string(src, "component")?)?;
            let from = world.accessor(id, entity(aliases, &src["entity"])?)?;
            let value = from.read_named(world, string(src, "field")?)?;
            accessor.write_named(world, key, &value)?;
            return Ok(Json::Null);
        }
        "getIndex" | "setIndex" if key == "type" => {
            // JS indexes a component's name by UTF-16 code unit, even if
            // the raw store happens to have a fixed column named "type".
            let name = &world.schema(cid).name;
            let index = &op["index"];
            let key = index
                .as_str()
                .map_or_else(|| index.to_string(), str::to_owned);
            let unit = key
                .parse::<usize>()
                .ok()
                .filter(|i| i.to_string() == key)
                .and_then(|i| name.encode_utf16().nth(i));
            if action == "setIndex" {
                return Err(if unit.is_some() || key == "length" {
                    format!("Cannot assign to read only property '{key}' of string '{name}'")
                } else {
                    format!("Cannot create property '{key}' on string '{name}'")
                });
            }
            let value = if key == "length" {
                Value::Number(name.encode_utf16().count() as f64)
            } else {
                unit.map_or(Value::Undefined, |unit| Value::from_utf16(vec![unit]))
            };
            return Ok(Encoder::default().encode(&value));
        }
        "sum" if key == "type" => {
            let other = entity(aliases, &op["other"])?;
            let rhs = world.accessor(cid, other)?.read_named(world, key)?;
            accessor.write_named(world, key, &rhs)?;
            return Ok(Json::Null);
        }
        _ => {}
    }
    let field = world.schema(cid).field_index(key).ok_or("unknown field")?;
    match action {
        "getIndex" => {
            let index = op["index"].as_u64().ok_or("expected a numeric index")? as usize;
            let kind = &world.schema(cid).fields[field].kind;
            let item = if matches!(kind, FieldType::Fixed(..)) && kind.numeric().is_some() {
                world
                    .read_element(cid, eid, field, index)?
                    .map(Value::Number)
            } else {
                let value = world.read(cid, eid, field)?;
                if matches!(value, Value::Undefined | Value::Null) {
                    let name = if value == Value::Null {
                        "null"
                    } else {
                        "undefined"
                    };
                    return Err(format!(
                        "Cannot read properties of {name} (reading '{index}')"
                    ));
                }
                value.get(&index.to_string())
            };
            return Ok(Encoder::default().encode(&item.unwrap_or(Value::Undefined)));
        }
        "setIndex" => {
            let value = decode(&op["value"])?;
            let kind = &world.schema(cid).fields[field].kind;
            if matches!(kind, FieldType::Fixed(..)) && kind.numeric().is_some() {
                let index = op["index"].as_u64().ok_or("expected a numeric index")? as usize;
                world.set_element(cid, eid, field, index, value.to_number()?);
            } else {
                let index = &op["index"];
                let key = index
                    .as_str()
                    .map_or_else(|| index.to_string(), str::to_owned);
                world.read(cid, eid, field)?.set(&key, value)?;
            }
        }
        "sum" => {
            let other = entity(aliases, &op["other"])?;
            generated::sum(world, eid, other, world.schema(cid).handle(cid, key)?);
        }
        other => return Err(format!("unknown field operation {other}")),
    }
    Ok(Json::Null)
}

pub fn apply(world: &mut World, op: &Json, aliases: &mut HashMap<String, u32>) -> Result<Json> {
    let action = string(op, "op")?;
    match action {
        "addEntity" => {
            let eid = world.add_entity()?;
            if let Some(name) = op["as"].as_str() {
                aliases.insert(name.to_owned(), eid);
            }
            return Ok(json!(eid));
        }
        "get" | "getIndex" | "set" | "setIndex" | "sum" | "copy" => {
            return access(world, op, aliases);
        }
        "hashWorldState" => return Ok(Json::String(crate::state_hash::hash_world_state(world)?)),
        "setFrame" => world.set_frame(decode(&op["value"])?.to_number()?),
        "stepWorld" => world.step()?,
        "stepWorldTiming" => world.step_timing()?,
        "stepWorldDraw" => world.step_draw()?,
        "clearWorldTiming" => world.clear_timing(),
        "runSystem" => world.run_system(string(op, "name")?)?,
        "query" | "peek" | "queryHas" | "sortQuery" => {
            let ids = component_ids(world, op)?;
            match action {
                "queryHas" => {
                    return Ok(json!(
                        world.query_has(&ids, entity(aliases, &op["entity"])?)
                    ));
                }
                "peek" => return Ok(json!(world.peek(&ids)?)),
                "sortQuery" => world.sort_query(&ids, |a, b| {
                    if op["descending"] == true {
                        b.cmp(&a)
                    } else {
                        a.cmp(&b)
                    }
                })?,
                _ => {}
            }
            return Ok(json!(world.query(&ids)?));
        }
        "snapshot" => {
            let value = match op.get("entity") {
                Some(id) => {
                    let eid = entity(aliases, id)?;
                    if let Some(name) = op["component"].as_str() {
                        world.snapshot_component(world.component_id(name)?, eid)?
                    } else {
                        world.snapshot_entity(eid)?
                    }
                }
                None => world.snapshot(),
            };
            return Ok(Encoder::default().encode(&value));
        }
        "isComponentRegistered" => {
            return Ok(json!(
                world.is_component_registered_by_name(string(op, "component")?)
            ));
        }
        "removeEntity" => world.remove_entity(entity(aliases, &op["entity"])?)?,
        "entityExists" => {
            return Ok(json!(world.entity_exists(entity(aliases, &op["entity"])?)));
        }
        other => {
            let cid = world.component_id(string(op, "component")?)?;
            let eid = entity(aliases, &op["entity"])?;
            match other {
                "hasComponent" => return Ok(json!(world.has_component(cid, eid))),
                "addComponent" if op["generated"] == true => {
                    let coord = |key: &str| {
                        op["data"][key]
                            .as_f64()
                            .ok_or("expected a numeric coordinate")
                    };
                    world.add_numbers(cid, eid, &[coord("x")?, coord("y")?])?;
                }
                "addComponent" => {
                    let data = op.get("data").map(decode).transpose()?.unwrap_or_default();
                    world.add_component(cid, eid, &data, op["reset"] != false)?;
                }
                "removeComponent" => world.remove_component(cid, eid)?,
                "disableComponent" => world.disable_component(cid, eid)?,
                _ => return Err(format!("unknown operation {other}")),
            }
        }
    }
    Ok(Json::Null)
}
