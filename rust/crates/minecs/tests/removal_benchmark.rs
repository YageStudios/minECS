//! Cost of removing an entity when few of the world's queries refer to it.
use minecs::{Registry, Result, Schema, Value};
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "wall-clock benchmark"]
fn sparse_membership() -> Result<()> {
    const COUNT: u32 = 50_000;
    let mut registry = Registry::new();
    for index in 0..128 {
        registry.register(Schema::new(format!("Tag{index:03}")))?;
    }
    for queries in [1, 128] {
        let mut samples = Vec::new();
        for iteration in 0..12 {
            let mut world = registry.create_world(COUNT, Default::default())?;
            for cid in 0..queries {
                world.query(&[cid])?;
            }
            for _ in 0..COUNT {
                let eid = world.add_entity()?;
                world.add_component(eid as usize % queries, eid, &Value::Undefined, true)?;
            }
            let start = Instant::now();
            for eid in 0..COUNT {
                world.remove_entity(eid)?;
            }
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            assert!(black_box(world.entities()).is_empty());
            let exits: usize = world
                .queries()
                .iter()
                .map(|q| q.to_remove.dense.len())
                .sum();
            assert_eq!(exits, COUNT as usize);
            if iteration >= 3 {
                samples.push(elapsed);
            }
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "{COUNT} entities, {queries} queries, median {:.4} ms",
            samples[4]
        );
    }
    Ok(())
}
