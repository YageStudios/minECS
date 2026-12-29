//! Measure one StressName column in isolation. Run each stride in a fresh
//! release process so previous samples' allocator arenas cannot affect RSS.
use minecs::{Field, FieldType, Registry, Result, Schema, Value, World};
use serde_json::json;
use std::{hint::black_box, time::Instant};

fn rss_kib() -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find(|line| line.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn timed<T>(f: impl FnOnce() -> Result<T>) -> Result<(T, u128)> {
    let start = Instant::now();
    let result = black_box(f()?);
    Ok((result, start.elapsed().as_nanos()))
}

fn read_populated(world: &mut World, stride: usize) -> Result<usize> {
    let mut chars = 0;
    for eid in (0..world.size()).step_by(stride) {
        let Value::String(name) = world.read(0, eid, 0)? else {
            return Err(format!("missing name at id {eid}"));
        };
        chars += black_box(name).len();
    }
    Ok(chars)
}

// A binary snapshot checks every slot under the cursor, including residuals.
fn scan(world: &World) -> Result<usize> {
    let names = &world.component(0)?.store.columns[0];
    let mut chars = 0;
    for eid in 0..world.entity_cursor() {
        match names.raw(eid) {
            Some(Value::String(name)) => chars += name.len(),
            Some(Value::Undefined) => {}
            _ => return Err(format!("unexpected value at id {eid}")),
        }
    }
    Ok(chars)
}

#[test]
#[ignore = "four-million-entity storage profile, see rust/DYNAMIC.md"]
fn stress_name() -> Result<()> {
    let n = 4_000_000;
    let stride = std::env::var("MINECS_NAME_STRIDE")
        .unwrap_or_else(|_| "1000".into())
        .parse::<usize>()
        .map_err(|e| e.to_string())?;
    if stride == 0 {
        return Err("stride must be positive".into());
    }
    let mut registry = Registry::new();
    registry.register(Schema::new("StressName").field(Field::new("name", FieldType::String)))?;
    let initial = rss_kib();
    let (mut world, create) = timed(|| registry.create_world(n, Default::default()))?;
    let created = rss_kib();
    let (_, spawn) = timed(|| {
        for _ in 0..n {
            world.add_entity()?;
        }
        Ok(())
    })?;
    let spawned = rss_kib();
    let (expected, populate) = timed(|| {
        let mut chars = 0;
        for eid in (0..n).step_by(stride) {
            let name = format!("e{eid}");
            chars += name.len();
            let data = Value::object([("name", name.into())]);
            world.add_component(0, eid, &data, true)?;
        }
        Ok(chars)
    })?;
    let populated = rss_kib();
    let mut reads = vec![];
    let mut scans = vec![];
    for _ in 0..4 {
        let (chars, elapsed) = timed(|| read_populated(&mut world, stride))?;
        assert_eq!(chars, expected);
        reads.push(elapsed);
        let (chars, elapsed) = timed(|| scan(&world))?;
        assert_eq!(chars, expected);
        scans.push(elapsed);
    }
    println!(
        "{}",
        json!({
            "entities":n, "stride":stride, "chars":expected, "valueBytes":size_of::<Value>(),
            "rssKiB":{"initial":initial,"created":created,"spawned":spawned,"populated":populated},
            "ns":{"create":create,"spawn":spawn,"populate":populate,"read":reads,"scan":scans}
        })
    );
    Ok(())
}
