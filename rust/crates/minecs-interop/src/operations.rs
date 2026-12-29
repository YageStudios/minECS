use crate::{
    component_ids, generated, string,
    values::{Encoder, decode},
};
use minecs::{FieldType, PropertyIntegrity, Result, Value, World};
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
        "getIndex" | "setIndex" => {
            let index = &op["index"];
            let property = index
                .as_str()
                .map_or_else(|| index.to_string(), str::to_owned);
            if action == "getIndex" && key != "type" {
                if let (Some(i), Some(field)) = (index.as_u64(), world.schema(cid).field_index(key))
                {
                    let kind = &world.schema(cid).fields[field].kind;
                    if matches!(kind, FieldType::Fixed(..)) && kind.numeric().is_some() {
                        let value = world
                            .read_element(cid, eid, field, i as usize)?
                            .map_or(Value::Undefined, Value::Number);
                        return Ok(Encoder::default().encode(&value));
                    }
                }
            }
            let value = accessor.read_named(world, key)?;
            if action == "setIndex" {
                value.set(&property, decode(&op["value"])?)?;
                return Ok(Json::Null);
            }
            if matches!(value, Value::Undefined | Value::Null) {
                let name = if value == Value::Null {
                    "null"
                } else {
                    "undefined"
                };
                return Err(format!(
                    "Cannot read properties of {name} (reading '{property}')"
                ));
            }
            return Ok(Encoder::default().encode(&value.get(&property).unwrap_or_default()));
        }
        "sum" if key == "type" => {
            let other = entity(aliases, &op["other"])?;
            let rhs = world.accessor(cid, other)?.read_named(world, key)?;
            accessor.write_named(world, key, &rhs)?;
            return Ok(Json::Null);
        }
        "sum" => {
            let other = entity(aliases, &op["other"])?;
            if let Ok(field) = world.schema(cid).handle(cid, key) {
                generated::sum(world, eid, other, field);
            } else {
                // Narrow arithmetic only at the destination, just as a JS typed array does.
                let source = world.accessor(cid, other)?;
                let lhs = accessor.read_named(world, key)?.to_number()?;
                let rhs = source.read_named(world, key)?.to_number()?;
                accessor.write_named(world, key, &Value::Number(lhs + rhs))?;
            }
        }
        other => return Err(format!("unknown field operation {other}")),
    }
    Ok(Json::Null)
}

pub fn apply(
    world: &mut World,
    op: &Json,
    aliases: &mut HashMap<String, u32>,
    constructors: &mut generated::Constructors,
    capture: &mut Option<Value>,
) -> Result<Json> {
    let action = string(op, "op")?;
    match action {
        "addEntity" => {
            let eid = world.add_entity()?;
            if let Some(name) = op["as"].as_str() {
                aliases.insert(name.to_owned(), eid);
            }
            return Ok(json!(eid));
        }
        "sum" if op["generated"] == true => {
            let id = world.component_id(string(op, "component")?)?;
            constructors.sum(
                world,
                id,
                string(op, "field")?,
                entity(aliases, &op["entity"])?,
                entity(aliases, &op["other"])?,
            )?;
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
        "destroySystem" | "runSystem" | "systemQuery" | "systemHas" => {
            let name = string(op, "name")?;
            let system = world.get_system(name).ok_or_else(|| {
                let property = match action {
                    "destroySystem" => "destroy",
                    "runSystem" => "runAll",
                    _ => "query",
                };
                format!("Cannot read properties of undefined (reading '{property}')")
            })?;
            match action {
                "destroySystem" => system.destroy(world)?,
                "runSystem" => world.run_system(name)?,
                "systemHas" => {
                    return Ok(json!(
                        world.system_has(name, entity(aliases, &op["entity"])?)?
                    ));
                }
                _ => return Ok(json!(world.system_entities(name)?)),
            }
        }
        "query" | "peek" | "queryHas" | "sortQuery" => {
            let ids = component_ids(world, op)?;
            match action {
                "queryHas" => {
                    return Ok(json!(
                        world
                            .define_query(&ids)?
                            .try_has(world, entity(aliases, &op["entity"])?)?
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
                "addComponent" => {
                    let data = op.get("data").map(decode).transpose()?.unwrap_or_default();
                    if let Some(level) = op.get("integrity") {
                        data.restrict_properties(match level.as_str() {
                            Some("frozen") => PropertyIntegrity::Frozen,
                            Some("sealed") => PropertyIntegrity::Sealed,
                            Some("nonextensible") => PropertyIntegrity::NonExtensible,
                            _ => return Err("unknown property integrity".into()),
                        })?;
                    }
                    let reset = op["reset"] != false;
                    let required = op["requireBinding"] == true;
                    let outcome = if required || op["generated"] == true {
                        constructors.add(world, cid, eid, &data, reset, required)
                    } else {
                        world.add_component(cid, eid, &data, reset)
                    };
                    if op["captureInput"] == true || op["retainInput"].is_string() {
                        *capture = Some(data);
                    }
                    outcome?;
                }
                "removeComponent" => world.remove_component(cid, eid)?,
                "disableComponent" => world.disable_component(cid, eid)?,
                _ => return Err(format!("unknown operation {other}")),
            }
        }
    }
    Ok(Json::Null)
}
