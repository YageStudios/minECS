use super::Measurements;
use super::generated::{
    BenchHealth, BenchHealthRow, BenchPosition, BenchPositionRow, BenchVelocity, BenchVelocityRow,
};
use minecs::*;

pub const HP: usize = 2;
pub const POS: usize = 3;
pub const VEL: usize = 5;

struct Movement;
impl System for Movement {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        for axis in 0..2 {
            w.set_number(
                POS,
                e,
                axis,
                w.number(POS, e, axis) + w.number(VEL, e, axis),
            );
        }
        Ok(())
    }
}
struct Health;
impl System for Health {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        let hp = w.number(HP, e, 0);
        if hp < w.number(HP, e, 1) {
            w.set_number(HP, e, 0, hp + 1.0);
        }
        Ok(())
    }
}
pub fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    for (name, fields, default) in [
        ("BenchPosition", ["x", "y"], 0),
        ("BenchVelocity", ["vx", "vy"], 0),
        ("BenchHealth", ["hp", "maxHp"], 100),
    ] {
        let mut s = Schema::new(name);
        for field in fields {
            s.add_field(Field::new(field, FieldType::Number).default_value(default));
        }
        r.register(s)?;
    }
    r.register(
        Schema::new("BenchData")
            .field(Field::new("name", FieldType::String).default_value(""))
            .field(Field::new("score", FieldType::Number).default_value(0))
            .field(Field::new("active", FieldType::Boolean).default_value(false)),
    )?;
    r.register(Schema::new("BenchTag"))?;
    r.register(Schema::new("BenchDeltaVector").field(Field::new(
        "samples",
        FieldType::Fixed(Box::new(FieldType::Float32), 8),
    )))?;
    r.system(SystemDescriptor::new(
        "Movement",
        vec!["BenchPosition".into(), "BenchVelocity".into()],
        || Movement,
    ))?;
    let mut health = SystemDescriptor::new("Health", vec!["BenchHealth".into()], || Health);
    health.depth = 1.0;
    r.system(health)?;
    Ok(r)
}
pub fn run(r: &Registry, n: u32, m: &mut Measurements) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut bare = r.create_world(n, Default::default())?;
    for _ in 0..n {
        bare.add_entity()?;
    }
    m.time("removeBare", || {
        for i in 0..n {
            bare.remove_entity(i)?;
        }
        Ok(())
    })?;
    assert!(bare.entities().is_empty());
    drop(bare);
    let mut generated = r.create_world(n, Default::default())?;
    for _ in 0..n {
        generated.add_entity()?;
    }
    let pos = BenchPosition::bind(&generated)?;
    let vel = BenchVelocity::bind(&generated)?;
    let health = BenchHealth::bind(&generated)?;
    m.time("addNumeric", || {
        for i in 0..n {
            pos.add(
                &mut generated,
                i,
                BenchPositionRow {
                    x: i as f64,
                    y: (i * 2) as f64,
                },
            )?;
        }
        Ok(())
    })?;
    assert_eq!(pos.get_y(&generated, n - 1), ((n - 1) * 2) as f64);
    m.time("addNumericTwo", || {
        for i in 0..n {
            vel.add(&mut generated, i, BenchVelocityRow { vx: 1., vy: 2. })?;
            health.add(
                &mut generated,
                i,
                BenchHealthRow {
                    hp: 50.,
                    max_hp: 100.,
                },
            )?;
        }
        Ok(())
    })?;
    assert_eq!(vel.get_vy(&generated, n - 1), 2.);
    assert_eq!(health.get_hp(&generated, n - 1), 50.);
    m.time("generatedReadWrite", || {
        for _ in 0..100 {
            for i in 0..n {
                let x = pos.get_x(&generated, i);
                pos.set_x(&mut generated, i, x + 1.);
            }
        }
        Ok(())
    })?;
    assert_eq!(pos.get_x(&generated, n - 1), (n + 99) as f64);
    drop(generated);
    let mut w = m.time("world", || r.create_world(n, Default::default()))?;
    m.time("addEntity", || {
        for _ in 0..n {
            w.add_entity()?;
        }
        Ok(())
    })?;
    m.time("addPosition", || {
        for i in 0..n {
            w.add_component(
                POS,
                i,
                &Value::object([("x", i.into()), ("y", (i * 2).into())]),
                true,
            )?;
        }
        Ok(())
    })?;
    m.time("addTwo", || {
        for i in 0..n {
            w.add_component(
                VEL,
                i,
                &Value::object([("vx", 1.into()), ("vy", 2.into())]),
                true,
            )?;
            w.add_component(
                HP,
                i,
                &Value::object([("hp", 50.into()), ("maxHp", 100.into())]),
                true,
            )?;
        }
        Ok(())
    })?;
    let q = m.time("defineQuery", || w.define_query(&[POS, HP]))?;
    assert_eq!(
        m.time("queryFirst", || Ok(q.execute(&mut w)?.len()))?,
        n as usize
    );
    let expected = n as u64 * (n - 1) as u64 / 2;
    let sum = m.time("queryIterate", || {
        let mut sum = 0u64;
        for _ in 0..100 {
            for &id in q.execute(&mut w)? {
                sum += id as u64;
            }
        }
        Ok(sum)
    })?;
    assert_eq!(sum, 100 * expected);
    assert_eq!(
        m.time("queryHas", || Ok((0..n).filter(|&e| q.has(&w, e)).count()))?,
        n as usize
    );
    assert_eq!(
        m.time("hasComponent", || Ok((0..n)
            .filter(|&e| w.has_component(POS, e))
            .count()))?,
        n as usize
    );
    assert_eq!(
        m.time("entityExists", || Ok((0..n)
            .filter(|&e| w.entity_exists(e))
            .count()))?,
        n as usize
    );
    let x = FieldHandle::<f64>::new(POS, 0);
    assert_eq!(
        m.time("read", || Ok((0..n).map(|i| w.get(x, i)).sum::<f64>()))?,
        expected as f64
    );
    m.time("write", || {
        for i in 0..n {
            w.set(x, i, (i + 1) as f64);
        }
        Ok(())
    })?;
    m.time("readWrite", || {
        for _ in 0..100 {
            for i in 0..n {
                w.set(x, i, w.get(x, i) + 1.);
            }
        }
        Ok(())
    })?;
    m.time("step", || {
        for _ in 0..100 {
            w.step()?;
        }
        Ok(())
    })?;
    assert_eq!(w.get(x, n - 1), (n + 200) as f64);
    assert_eq!(w.number(HP, n - 1, 0), 100.);
    if n <= 1000 {
        let json = m.time("json", || w.serialize_world(SerialMode::Json))?;
        let copy = m.time("loadJson", || {
            r.deserialize_world(&json, Default::default())
        })?;
        assert_eq!(copy.entities().len(), n as usize);
    }
    let full = m.time("binary", || w.serialize_binary())?;
    let mut peer = m.time("loadBinary", || {
        r.deserialize_binary(&full, Default::default())
    })?;
    let mut d = DeltaSerializer::new();
    d.serialize(&mut w)?;
    let change = |w: &mut World| {
        for i in (0..n).step_by(10) {
            w.set(x, i, w.get(x, i) + 1.);
        }
    };
    change(&mut w);
    peer.apply_delta(&d.serialize(&mut w)?)?;
    change(&mut w);
    let patch = m.time("delta", || d.serialize(&mut w))?;
    m.time("applyDelta", || peer.apply_delta(&patch))?;
    assert_eq!(w.get(x, 0), peer.get(x, 0));
    m.time("removeComponent", || {
        for i in 0..n {
            w.remove_component(VEL, i)?;
        }
        Ok(())
    })?;
    m.time("removeEntity", || {
        for i in 0..n {
            w.remove_entity(i)?;
        }
        Ok(())
    })?;
    m.time("recycle", || {
        for _ in 0..n / 2 {
            w.add_entity()?;
        }
        Ok(())
    })?;
    assert_eq!(w.entities().len(), n as usize / 2);
    Ok((full, patch))
}
