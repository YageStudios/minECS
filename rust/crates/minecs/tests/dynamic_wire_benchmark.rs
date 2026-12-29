//! Time sparse and dense dynamic column scans separately from construction.
use minecs::{DeltaSerializer, Field, FieldType, Registry, Result, Schema, Value};
use serde_json::json;
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "full dynamic payload and fresh delta baseline benchmark"]
fn dynamic_packets() -> Result<()> {
    let mut registry = Registry::new();
    registry.register(Schema::new("StressName").field(Field::new("name", FieldType::String)))?;
    for (count, stride) in [(50_000, 0), (50_000, 1), (4_000_000, 1000)] {
        let mut world = registry.create_world(count, Default::default())?;
        for _ in 0..count {
            world.add_entity()?;
        }
        if stride != 0 {
            // Allocate pages in reverse. The wire order is still ascending.
            for eid in (0..count).step_by(stride).rev() {
                let name = Value::object([("name", format!("e{eid}").into())]);
                world.add_component(0, eid, &name, true)?;
            }
        }
        let expected = world.serialize_binary()?;
        let mut scratch = Vec::new();
        let mut stream = DeltaSerializer::new();
        let mut snapshot = Vec::new();
        let mut baseline = Vec::new();
        for _ in 0..12 {
            let start = Instant::now();
            let bytes = black_box(world.serialize_world_view(&mut scratch)?);
            snapshot.push(start.elapsed().as_nanos());
            assert!(expected == bytes, "snapshot changed");
            stream.reset();
            let start = Instant::now();
            let bytes = black_box(stream.serialize_view(&mut world)?);
            baseline.push(start.elapsed().as_nanos());
            assert!(expected == bytes, "delta baseline changed");
        }
        println!(
            "{}",
            json!({"count":count,"stride":stride,"bytes":expected.len(),
                         "snapshot_ns":snapshot, "baseline_ns":baseline})
        );
    }
    Ok(())
}
