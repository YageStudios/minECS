//! Optional scaling profile. The ordinary suite exercises the same HELD lookup
//! and identity semantics without collecting timings.
use minecs::{DeltaSerializer, Field, FieldType, Registry, Result, Schema, Value};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "run the large alias profile in release mode"]
fn held_positions() -> Result<()> {
    for (size, expected_bytes) in [(1000, 6910), (10000, 69910), (25000, 183529)] {
        let mut registry = Registry::new();
        registry.register(Schema::new("Data").field(Field::new("o", FieldType::Object)))?;
        let mut host = registry.create_world(size + 1, Default::default())?;
        let objects = (0..size)
            .map(|i| Value::object([("x", i.into())]))
            .collect::<Vec<_>>();
        for i in 0..=size {
            host.add_entity()?;
            host.add_component(0, i, &Value::Undefined, true)?;
        }
        host.write(0, 0, 0, &Value::array(objects.clone()))?;
        let mut serializer = DeltaSerializer::new();
        let mut peer = registry
            .deserialize_binary(serializer.serialize_view(&mut host)?, Default::default())?;
        peer.apply_delta(serializer.serialize_view(&mut host)?)?;
        let mut samples = Vec::new();
        for round in 0..14 {
            for i in 1..=size {
                host.write(0, i, 0, &objects[(size - i) as usize])?;
            }
            let start = Instant::now();
            let packet = black_box(serializer.serialize_view(&mut host)?);
            if round >= 3 {
                samples.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            assert_eq!(packet.len(), expected_bytes);
            peer.apply_delta(packet)?;
            assert!(
                peer.read_raw(0, size, 0)?
                    .same(&peer.read_raw(0, 0, 0)?.get("0").unwrap())
            );
            for i in 1..=size {
                host.write(0, i, 0, &Value::Null)?;
            }
            peer.apply_delta(serializer.serialize_view(&mut host)?)?;
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "{size} held references, {expected_bytes} bytes, median {:.6} ms",
            samples[samples.len() / 2]
        );
    }
    Ok(())
}
