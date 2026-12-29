//! End-to-end dynamic insertion, including a fresh JS-style bag per entity.
use minecs::{Field, FieldType, Registry, Result, Schema, Value};
use serde_json::json;
use std::{hint::black_box, time::Instant};

const N: u32 = 50_000;
const KEYS: [&str; 8] = ["x", "y", "z", "w", "vx", "vy", "vz", "speed"];

fn measure(registry: &Registry, keys: &[&str], order: &[usize]) -> Result<u128> {
    let mut world = registry.create_world(N, Default::default())?;
    for _ in 0..N {
        world.add_entity()?;
    }
    let start = Instant::now();
    for eid in 0..N {
        let row = Value::object(order.iter().map(|&i| (keys[i], (eid + i as u32).into())));
        world.add_component(0, eid, &row, true)?;
    }
    let elapsed = start.elapsed().as_nanos();
    let world = black_box(&world);
    for eid in 0..N {
        assert!(world.has_component(0, eid));
        for i in 0..keys.len() {
            let expected = if order.contains(&i) {
                f64::from(eid) + i as f64
            } else {
                -1.
            };
            assert_eq!(world.number(0, eid, i), expected);
        }
    }
    Ok(elapsed)
}

#[test]
#[ignore = "insertion profile in release mode"]
fn insertion_order() -> Result<()> {
    for width in [2, 4, 8] {
        let keys = &KEYS[..width];
        let mut registry = Registry::new();
        let mut schema = Schema::new("Data");
        for &key in keys {
            schema.add_field(Field::new(key, FieldType::Number).default_value(-1));
        }
        registry.register(schema)?;
        let mut order: Vec<_> = (0..width).collect();
        for kind in ["ordered", "rotated", "partial", "defaults"] {
            match kind {
                "rotated" => order.rotate_left(1),
                "partial" => order.truncate(width / 2),
                "defaults" => order.clear(),
                _ => {}
            }
            let ns = (0..12)
                .map(|_| measure(&registry, keys, &order))
                .collect::<Result<Vec<_>>>()?;
            println!("{}", json!({"width":width,"input":kind,"ns":ns}));
        }
    }
    Ok(())
}
