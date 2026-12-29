//! JSON array on stdin, one complete observation per line on stdout.
pub mod generated;
mod observe;
mod operations;
#[cfg(test)]
mod replay;
mod schema;
mod state_hash;
mod systems;
mod transport;
mod values;

use minecs::{Registry, Result, SerializedWorld, Value, World, WorldOptions};
use serde_json::{Map, Value as Json, json};
use std::collections::HashMap;
use std::io::{self, BufWriter, Write};

fn string<'a>(op: &'a Json, name: &str) -> Result<&'a str> {
    op[name].as_str().ok_or_else(|| format!("missing {name}"))
}

fn names(list: &Json) -> Result<Vec<String>> {
    list.as_array()
        .ok_or("expected a list of names")?
        .iter()
        .map(|part| {
            part.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "expected a name".into())
        })
        .collect()
}

fn component_ids(world: &World, op: &Json) -> Result<Vec<usize>> {
    names(&op["components"])?
        .iter()
        .map(|s| world.component_id(s))
        .collect()
}

#[derive(Default)]
struct Runner {
    registry: Registry,
    constructors: generated::Constructors,
    worlds: Vec<(String, World)>,
    aliases: HashMap<String, u32>,
    inputs: HashMap<String, Value>,
    events: systems::Events,
    transport: transport::Transport,
}

impl Runner {
    fn execute(&mut self, op: &Json, capture: &mut Option<Value>) -> Result<Json> {
        let action = string(op, "op")?;
        let key = op["world"].as_str().unwrap_or("main");
        let owner = if action == "generateDelta" {
            self.transport.owner(string(op, "serializer")?)?
        } else {
            key
        };
        let target = self.worlds.iter().position(|(s, _)| s == owner);
        match action {
            "getInput" | "setInputIndex" => {
                let input = self
                    .inputs
                    .get(string(op, "input")?)
                    .ok_or("unknown input")?;
                if action == "getInput" {
                    return Ok(values::Encoder::default().encode(input));
                }
                let name = string(op, "field")?;
                if matches!(input, Value::Undefined) {
                    return Err("unknown input".into());
                }
                if matches!(input, Value::Null) {
                    return Err(format!("Cannot read properties of null (reading '{name}')"));
                }
                let field = input.get(name).unwrap_or_default();
                let index = &op["index"];
                let key = index
                    .as_str()
                    .map_or_else(|| index.to_string(), str::to_owned);
                field.set(&key, values::decode(&op["value"])?)?;
            }
            "registerComponent" => {
                let name = string(op, "name")?;
                let schema = if op["generated"] == true {
                    generated::component(name)?
                } else {
                    schema::schema(name, &op["fields"])?
                };
                self.registry
                    .register(schema.category(op["category"].as_f64().unwrap_or_default()))?;
            }
            "registerSystem" => self
                .registry
                .system(systems::descriptor(op, self.events.clone())?)?,
            "createWorld" => {
                let options = WorldOptions {
                    components: op.get("components").map(names).transpose()?,
                    systems: op.get("systems").map(names).transpose()?,
                };
                let size = u32::try_from(op["size"].as_u64().unwrap_or(1000))
                    .map_err(|_| "invalid size")?;
                let world = self.registry.create_world(size, options)?;
                if let Some(i) = target {
                    self.worlds[i].1 = world;
                } else {
                    self.worlds.push((key.into(), world));
                }
            }
            "deleteWorld" => self
                .worlds
                .remove(target.ok_or("unknown world")?)
                .1
                .delete_world(),
            "deserializeWorld" => {
                let payload = self.transport.receive(op)?;
                if let Some(i) = target {
                    self.worlds[i].1.deserialize_world(&payload)?;
                } else {
                    let world = self
                        .registry
                        .deserialize_world(&payload, WorldOptions::default())?;
                    self.worlds.push((key.into(), world));
                }
            }
            "createDeltaSerializer" => self.transport.create(string(op, "as")?, key),
            "resetDelta" => self.transport.reset(string(op, "serializer")?)?,
            "serializeWorld" | "generateDelta" => {
                let world = &mut self.worlds[target.ok_or("unknown world")?].1;
                return self.transport.send(op, world);
            }
            "applyDelta" => {
                let world = &mut self.worlds[target.ok_or("unknown world")?].1;
                let SerializedWorld::Binary(bytes) = self.transport.receive(op)? else {
                    return Err("expected delta bytes".into());
                };
                world.apply_delta(&bytes)?;
            }
            "getSystem" | "getSystemsByType" => {
                return systems::inspect(&self.worlds[target.ok_or("unknown world")?].1, op);
            }
            "nullableTypedColumns" => {
                let world = &self.worlds[target.ok_or("unknown world")?].1;
                let mut fields = Vec::new();
                for &cid in world.component_list() {
                    let schema = world.schema(cid);
                    for field in &schema.fields {
                        if field.nullable && field.kind.numeric().is_some() {
                            fields.push(format!("{}.{}", schema.name, field.name));
                        }
                    }
                }
                return Ok(json!(fields));
            }
            _ => {
                let world = &mut self.worlds[target.ok_or("unknown world")?].1;
                return operations::apply(
                    world,
                    op,
                    &mut self.aliases,
                    &mut self.constructors,
                    capture,
                );
            }
        }
        Ok(Json::Null)
    }

    fn next(&mut self, op: &Json) -> Result<Json> {
        let mut capture = None;
        let mut output = match self.execute(op, &mut capture) {
            Ok(value) => json!({"result":value}),
            Err(message) => json!({"error":message}),
        };
        if let Some(input) = capture {
            if op["captureInput"] == true {
                output["input"] = values::Encoder::default().encode(&input);
            }
            if let Some(name) = op["retainInput"].as_str() {
                self.inputs.insert(name.to_owned(), input);
            }
        }
        output["events"] = Json::Array(self.events.take());
        let mut worlds = Map::new();
        for (key, world) in &self.worlds {
            worlds.insert(key.clone(), observe::observe(world)?);
        }
        output["worlds"] = Json::Object(worlds);
        Ok(output)
    }
}

fn main() -> io::Result<()> {
    let operations: Vec<Json> = serde_json::from_reader(io::stdin().lock())?;
    let mut output = BufWriter::new(io::stdout().lock());
    let mut runner = Runner::default();
    for op in operations {
        let observation = runner.next(&op).map_err(io::Error::other)?;
        let line = serde_json::to_string(&observation)?;
        if let Err(err) = writeln!(output, "{line}") {
            // The comparator stops at the first divergence.
            return if err.kind() == io::ErrorKind::BrokenPipe {
                Ok(())
            } else {
                Err(err)
            };
        }
    }
    output.flush()
}
