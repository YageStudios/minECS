use crate::{component_ids, generated::Movement, names, string, values::decode};
use minecs::{Access, Node, Result, System, SystemDescriptor, Value, World};
use serde_json::{Value as Json, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub type Events = Rc<RefCell<Vec<Json>>>;

pub fn descriptor(op: &Json, events: Events) -> Result<SystemDescriptor> {
    let name = string(op, "name")?.to_owned();
    let spec = op.clone();
    let components = names(&op["components"])?;
    let mut system = SystemDescriptor::new(name.clone(), components, move || Scripted {
        name: name.clone(),
        spec: spec.clone(),
        events: events.clone(),
        movement: Cell::new(None),
    });
    system.depth = op["depth"].as_f64().unwrap_or_default();
    system.category = op["category"].as_f64().unwrap_or_default();
    system.draw = op["draw"] == true;
    system.frame_mod = op["frameMod"].as_f64().unwrap_or(1.0);
    system.frame_mod_offset = op["frameModOffset"].as_f64().unwrap_or_default();
    system.run_empty = op["runEmpty"] == true;
    if op["implementation"] == "movement" {
        system.access = Access {
            reads: vec!["Position".into(), "Velocity".into()],
            writes: vec!["Position".into()],
        };
    }
    Ok(system)
}

fn describe(world: &World, system: &Rc<dyn System>) -> Json {
    let desc = world.system_descriptor(system).expect("bound system");
    json!({
        "name":desc.name, "category":desc.category, "depth":desc.depth, "queryKey":desc.query_key
    })
}

pub fn inspect(world: &World, op: &Json) -> Result<Json> {
    if op["op"] == "getSystem" {
        let system = world.get_system(string(op, "name")?);
        return Ok(system.as_ref().map_or(Json::Null, |s| describe(world, s)));
    }
    let groups = world.get_systems_by_type(string(op, "component")?);
    Ok(Json::Array(
        groups
            .iter()
            .map(|group| Json::Array(group.iter().map(|s| describe(world, s)).collect()))
            .collect(),
    ))
}

struct Scripted {
    spec: Json,
    name: String,
    events: Events,
    movement: Cell<Option<Movement>>,
}

impl Scripted {
    fn actions(&self, phase: &str, world: &mut World, eid: u32) -> Result<()> {
        let Some(actions) = self.spec[phase].as_array() else {
            return Ok(());
        };
        for action in actions {
            if action["ifEntity"]
                .as_u64()
                .is_some_and(|id| id != u64::from(eid))
                || action["ifFrame"]
                    .as_f64()
                    .is_some_and(|f| f != world.frame())
            {
                continue;
            }
            let target = action["entity"].as_u64().map_or(eid, |n| n as u32);
            match string(action, "op")? {
                "spawn" | "addComponent" => {
                    let cid = world.component_id(string(action, "component")?)?;
                    let target = if action["op"] == "spawn" {
                        world.add_entity()?
                    } else {
                        target
                    };
                    let data = action
                        .get("data")
                        .map(decode)
                        .transpose()?
                        .unwrap_or_default();
                    world.add_component(cid, target, &data, true)?;
                }
                "removeComponent" => {
                    let cid = world.component_id(string(action, "component")?)?;
                    world.remove_component(cid, target)?;
                }
                "removeEntity" => world.remove_entity(target)?,
                "increment" => {
                    let cid = world.component_id(string(action, "component")?)?;
                    let field = world
                        .schema(cid)
                        .field_index(string(action, "field")?)
                        .ok_or("unknown field")?;
                    let n = world.number(cid, target, field)
                        + action["value"].as_f64().ok_or("expected increment")?;
                    world.set_number(cid, target, field, n);
                }
                "query" => {
                    let ids = component_ids(world, action)?;
                    self.events
                        .borrow_mut()
                        .push(json!([self.name, "query", world.query(&ids)?]));
                }
                "queryHas" => {
                    let query = world.define_query(&component_ids(world, action)?)?;
                    let member = query.try_has(world, target)?;
                    self.events
                        .borrow_mut()
                        .push(json!([self.name, "queryHas", target, member]));
                }
                "throw" => return Err(string(action, "value")?.into()),
                other => return Err(format!("unknown system action {other}")),
            }
        }
        Ok(())
    }
}

impl System for Scripted {
    fn init(&self, world: &mut World, eid: u32) -> Result<()> {
        self.events
            .borrow_mut()
            .push(json!([self.name, "init", eid]));
        self.actions("onInit", world, eid)
    }
    fn cleanup(&self, world: &mut World, eid: u32) -> Result<()> {
        self.events
            .borrow_mut()
            .push(json!([self.name, "cleanup", eid]));
        if self.spec["implementation"] == "owned" {
            // Yage keeps old column values available to the cleanup callback.
            let owned = world.component_id("Owned")?;
            let owner = world.component_id("Owner")?;
            let Value::Object(list) = world.read(owned, eid, 0)? else {
                return Err("missing owned list".into());
            };
            let Node::Array(children) = &*list.read() else {
                return Err("invalid owned list".into());
            };
            for child in children {
                let n = child.to_number()?;
                let id = n as u32;
                if f64::from(id) == n && world.entity_exists(id) {
                    world.write(owner, id, 0, &Value::Null)?;
                }
            }
        }
        self.actions("onCleanup", world, eid)
    }
    fn destroy(&self, _world: &mut World) -> Result<()> {
        self.events.borrow_mut().push(json!([self.name, "destroy"]));
        Ok(())
    }
    fn run_all(&self, world: &mut World, query: usize) -> Result<()> {
        self.events.borrow_mut().push(json!([self.name, "runAll"]));
        if self.spec["implementation"] == "hooks" {
            return Ok(());
        }
        if self.spec["implementation"] == "movement" && self.movement.get().is_none() {
            self.movement.set(Some(Movement::bind(world)?));
        }
        world.for_each(query, |world, eid| self.run(world, eid))
    }
    fn run(&self, world: &mut World, eid: u32) -> Result<()> {
        self.events
            .borrow_mut()
            .push(json!([self.name, "run", eid]));
        if let Some(movement) = self.movement.get() {
            movement.run(world, eid);
        }
        self.actions("onRun", world, eid)
    }
}
