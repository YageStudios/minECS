//! The workload in test/benchmark-stress.test.ts. Run with cargo bench --bench stress.
mod support;
use minecs::*;
use std::time::Instant;

struct Move;
impl System for Move {
    fn run(&self, w: &mut World, eid: u32) -> Result<()> {
        for f in 0..2 {
            w.set_number(1, eid, f, w.number(1, eid, f) + w.number(3, eid, f));
        }
        Ok(())
    }
}

fn time<T>(name: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    let result = f()?;
    println!(
        "{name:<42} {:>10.3} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
    Ok(result)
}

fn main() -> Result<()> {
    let n = std::env::var("MINECS_STRESS_N").map_or(Ok(4_000_000), |s| {
        s.parse::<u32>().map_err(|e| e.to_string())
    })?;
    if n <= 3000 {
        return Err("stress requires at least 3001 slots".into());
    }
    println!("Native minECS stress ({n} entities)");
    let mut r = Registry::new();
    r.register(
        Schema::new("StressPos")
            .field(Field::new("x", FieldType::Number))
            .field(Field::new("y", FieldType::Number)),
    )?;
    r.register(
        Schema::new("StressVel")
            .field(Field::new("vx", FieldType::Float32).default_value(1))
            .field(Field::new("vy", FieldType::Float32).default_value(-1)),
    )?;
    r.register(Schema::new("StressTag"))?;
    r.register(Schema::new("StressName").field(Field::new("name", FieldType::String)))?;
    r.system(SystemDescriptor::new(
        "StressMove",
        vec!["StressPos".into(), "StressVel".into()],
        || Move,
    ))?;
    let mut world = time("createWorld", || r.create_world(n, Default::default()))?;
    let [name, pos, tag, vel] = ["StressName", "StressPos", "StressTag", "StressVel"]
        .map(|s| world.component_id(s).unwrap());
    assert_eq!([name, pos, tag, vel], [0, 1, 2, 3]);
    time("addEntity + components", || {
        for i in 0..n {
            let e = world.add_entity()?;
            let data = Value::object([("x", i.into()), ("y", (-(i as f64)).into())]);
            world.add_component(pos, e, &data, true)?;
            if i % 2 == 1 {
                world.add_component(vel, e, &Value::Undefined, true)?;
            }
            if i % 7 == 0 {
                world.add_component(tag, e, &Value::Undefined, true)?;
            }
            if i % 1000 == 0 {
                world.add_component(
                    name,
                    e,
                    &Value::object([("name", format!("e{i}").into())]),
                    true,
                )?;
            }
        }
        Ok(())
    })?;
    assert_eq!(world.entities().len(), n as usize);
    let q = world.define_query(&[pos, vel])?;
    let count = time("first query", || Ok(q.execute(&mut world)?.len()))?;
    assert_eq!(count, n as usize / 2);
    time("stepWorld x1", || world.step())?;
    time("stepWorld x5", || {
        for _ in 0..5 {
            world.step()?;
        }
        Ok(())
    })?;
    let last = n - 1 - n % 2;
    assert_eq!(world.number(pos, last, 0), last as f64 + 6.);
    let full = time("serialize binary", || world.serialize_binary())?;
    println!("Full bytes {}", full.len());
    let mut replica = time("deserialize binary (new world)", || {
        r.deserialize_binary(&full, Default::default())
    })?;
    let exchange = std::env::var_os("MINECS_EXCHANGE_DIR");
    if exchange.is_some() {
        assert!(replica.serialize_binary()? == full, "Rust baseline differs");
        println!("Verified Rust → Rust baseline bytes.");
    }
    assert_eq!(replica.size(), n);
    assert_eq!(replica.entities().len(), n as usize);
    assert_eq!(replica.number(pos, last, 0), last as f64 + 6.);
    assert_eq!(replica.read(name, 0, 0)?, "e0".into());
    assert_eq!(q.execute(&mut replica)?.len(), count);
    let mut delta = DeltaSerializer::new();
    let baseline = time("delta serializer first (full) frame", || {
        delta.serialize_view(&mut world)
    })?;
    assert!(full == baseline, "baseline and snapshot bytes differ");
    time("remove 1000 entities", || {
        for i in 0..1000 {
            world.remove_entity(i * 3)?;
        }
        Ok(())
    })?;
    world.step()?;
    let patch = time("delta frame after a step", || delta.serialize(&mut world))?;
    println!("Delta bytes {}", patch.len());
    time("apply delta", || replica.apply_delta(&patch))?;
    assert_eq!(replica.entities().len(), n as usize - 1000);
    assert_eq!(replica.number(pos, last, 0), world.number(pos, last, 0));
    let final_bytes = world.serialize_binary()?;
    assert!(
        replica.serialize_binary()? == final_bytes,
        "post-delta bytes differ"
    );
    println!("Verified replica bytes.");
    if let Some(rss) = support::peak_rss_kib() {
        println!("Peak RSS KiB {rss}");
    }
    if let Some(directory) = exchange {
        // The cross-language runner owns this temporary directory. Keep
        // file I/O and additional loads outside every timed interval.
        let dir = std::path::Path::new(&directory);
        let read = |key| std::fs::read(dir.join(key)).map_err(|e| e.to_string());
        let ts_full = read("ts-full")?;
        let ts_delta = read("ts-delta")?;
        let verify = |peer: &mut World| -> Result<()> {
            assert!(
                peer.serialize_binary()? == ts_full,
                "TypeScript baseline differs"
            );
            peer.apply_delta(&ts_delta)?;
            assert!(
                peer.serialize_binary()? == final_bytes,
                "TypeScript replica bytes differ"
            );
            Ok(())
        };
        // An in-place load into an already correct replica could conceal
        // an omitted field. Verify a fresh receiver as well.
        verify(&mut r.deserialize_binary(&ts_full, Default::default())?)?;
        replica.load_binary(&ts_full)?;
        verify(&mut replica)?;
        for (key, packet) in [
            ("rust-full", full),
            ("rust-delta", patch),
            ("rust-final", final_bytes),
        ] {
            std::fs::write(dir.join(key), packet).map_err(|e| e.to_string())?;
        }
        println!("Verified TypeScript → Rust baseline and post-delta bytes, fresh and in-place.");
    }
    Ok(())
}
