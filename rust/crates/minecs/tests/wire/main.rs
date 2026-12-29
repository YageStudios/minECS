//! Public API characterization of the TypeScript serialization and delta suites.
use base64::{Engine, engine::general_purpose::STANDARD};
use minecs::{
    DeltaSerializer, Field, FieldType as T, Registry, Schema, Value, World, WorldOptions,
};

mod compatibility;
mod delta;
mod golden;
mod graphs;
mod large;
mod legacy;
mod lists;
mod malformed;
mod numbers;
mod profile;
mod shapes;
mod snapshots;

fn registry(schemas: impl IntoIterator<Item = Schema>) -> Registry {
    let mut registry = Registry::new();
    for schema in schemas {
        registry.register(schema).unwrap();
    }
    registry
}

fn world(registry: &Registry, size: u32) -> World {
    registry
        .create_world(size, WorldOptions::default())
        .unwrap()
}

fn add(world: &mut World, cid: usize, eid: u32) {
    world
        .add_component(cid, eid, &Value::Undefined, true)
        .unwrap();
}

fn spawn(world: &mut World, cid: usize) -> u32 {
    let eid = world.add_entity().unwrap();
    add(world, cid, eid);
    eid
}

fn baseline(registry: &Registry, sender: &mut World) -> (DeltaSerializer, World) {
    let mut stream = DeltaSerializer::new();
    let bytes = stream.serialize(sender).unwrap();
    let replica = registry
        .deserialize_binary(&bytes, WorldOptions::default())
        .unwrap();
    (stream, replica)
}

fn send(stream: &mut DeltaSerializer, sender: &mut World, replica: &mut World) -> usize {
    let bytes = stream.serialize_view(sender).unwrap();
    replica.apply_delta(bytes).unwrap();
    bytes.len()
}

fn golden(name: &str) -> Vec<u8> {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../wire_golden.json")).unwrap();
    STANDARD.decode(fixtures[name].as_str().unwrap()).unwrap()
}

fn assert_golden(name: &str, bytes: &[u8]) {
    let expected = golden(name);
    if expected != bytes {
        let at = bytes
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(bytes.len().min(expected.len()));
        panic!(
            "{name}: first differing byte {at}, TypeScript {:?}, Rust {:?}, lengths {} and {}",
            expected.get(at),
            bytes.get(at),
            expected.len(),
            bytes.len()
        );
    }
}

fn graph_registry() -> Registry {
    registry([Schema::new("Object")
        .field(Field::new("data", T::Object))
        .field(Field::new("other", T::Object))])
}

fn graph(world: &mut World, eid: u32, value: Value) {
    world.write(0, eid, 0, &value).unwrap();
}

fn raw(world: &World, eid: u32) -> Value {
    world.read_raw(0, eid, 0).unwrap()
}
