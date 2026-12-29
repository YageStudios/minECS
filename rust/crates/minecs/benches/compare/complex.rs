//! Corresponds to test/helpers/benchmark350Components.ts.
use super::Measurements;
use minecs::*;

fn number(name: impl Into<String>) -> Field {
    Field::new(name, FieldType::Number).default_value(0)
}

pub fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    for i in 0..100 {
        let mut s = Schema::new(format!("Num2_{i}"))
            .field(number("a"))
            .field(number("b"));
        if i % 3 == 0 {
            s.add_field(number("c"));
        }
        r.register(s)?;
    }
    for i in 0..60 {
        let mut s = Schema::new(format!("Num5_{i}"));
        for j in 1..=if i % 2 == 0 { 6 } else { 4 } {
            s.add_field(number(format!("v{j}")));
        }
        r.register(s)?;
    }
    for i in 0..40 {
        r.register(
            Schema::new(format!("Mixed_{i}"))
                .field(Field::new("name", FieldType::String).default_value(""))
                .field(number("val"))
                .field(Field::new("active", FieldType::Boolean).default_value(false)),
        )?;
        r.register(
            Schema::new(format!("Meta_{i}"))
                .field(number("id"))
                .field(Field::new("label", FieldType::String).default_value("")),
        )?;
    }
    for i in 0..50 {
        r.register(Schema::new(format!("Tag_{i}")))?;
    }
    for i in 0..30 {
        let typed = [
            FieldType::Float32,
            FieldType::Int32,
            FieldType::Uint16,
            FieldType::Int8,
            FieldType::Float64,
        ][i % 5]
            .clone();
        let scalar = |key| Field::new(key, typed.clone()).default_value(0);
        let array = |key, width| Field::new(key, FieldType::Fixed(Box::new(typed.clone()), width));
        r.register(match i {
            0..10 => Schema::new(format!("TypedScalar_{i}"))
                .field(scalar("x"))
                .field(scalar("y")),
            10..20 => Schema::new(format!("TypedArray_{i}")).field(array("values", 8)),
            _ => Schema::new(format!("TypedHybrid_{i}"))
                .field(scalar("value"))
                .field(array("history", 4)),
        })?;
        let mut heavy = Schema::new(format!("Heavy_{i}"));
        for j in 0..8 + i % 3 {
            heavy.add_field(number(format!("p{j}")));
        }
        r.register(heavy)?;
    }
    assert_eq!(r.component_list().len(), 350);
    Ok(r)
}

pub fn run(r: &Registry, n: u32, m: &mut Measurements) -> Result<(Vec<u8>, Vec<u8>)> {
    if n != 800 {
        let w = m.time("world350", || r.create_world(n, Default::default()))?;
        assert_eq!(w.component_list().len(), 350);
        if n == 1000 {
            let populated = m.time("populate350", || {
                let mut world = r.create_world(5000, Default::default())?;
                let ids = [
                    world.component_id("Num2_0")?,
                    world.component_id("Num2_1")?,
                    world.component_id("Num5_0")?,
                ];
                for _ in 0..1000 {
                    let eid = world.add_entity()?;
                    for cid in ids {
                        world.add_component(cid, eid, &Value::Undefined, true)?;
                    }
                }
                Ok(world)
            })?;
            assert_eq!(populated.entities().len(), 1000);

            let (mut tags, mut typed, mut mixed) = (Vec::new(), Vec::new(), Vec::new());
            for schema in r.component_list() {
                if schema.fields.is_empty() {
                    tags.push(schema);
                } else if schema
                    .fields
                    .iter()
                    .all(|field| field.kind.numeric().is_some())
                {
                    typed.push(schema);
                } else {
                    mixed.push(schema);
                }
            }
            for (name, schemas, expected) in [
                ("tagStores", tags, 50),
                ("typedStores", typed, 220),
                ("mixedStores", mixed, 80),
            ] {
                let stores = m.time(name, || {
                    schemas
                        .into_iter()
                        .map(|s| Store::new(s, n as usize))
                        .collect::<Result<Vec<_>>>()
                })?;
                assert_eq!(stores.len(), expected);
                assert!(stores.iter().all(|s| s.capacity() == n as usize));
            }
        }
        return Ok((Vec::new(), Vec::new()));
    }
    let mut w = r.create_world(3 * n, Default::default())?;
    let mut targets = Vec::new();
    for i in 0..n {
        let e = w.add_entity()?;
        let mut add = |name: String, data: Value| -> Result<usize> {
            let id = w.component_id(&name)?;
            w.add_component(id, e, &data, true)?;
            Ok(id)
        };
        add(
            format!("Num2_{}", i % 100),
            Value::object([("a", i.into()), ("b", (i * 2).into())]),
        )?;
        add(
            format!("Num5_{}", i % 60),
            Value::object((0..4).map(|j| (format!("v{}", j + 1), (i + j).into()))),
        )?;
        add(
            format!("Mixed_{}", i % 40),
            Value::object([
                ("name", format!("ent_{i}").into()),
                ("val", (i * 3).into()),
                ("active", (i % 2 == 0).into()),
            ]),
        )?;
        add(format!("Tag_{}", i % 50), Value::Undefined)?;
        add(
            format!("TypedScalar_{}", i % 10),
            Value::object([("x", (i % 127).into()), ("y", (i * 2 % 127).into())]),
        )?;
        let array = |n| Value::array((0..n).map(|j| (i + j).into()));
        targets.push(add(
            format!("TypedArray_{}", 10 + i % 10),
            Value::object([("values", array(8))]),
        )?);
        add(
            format!("TypedHybrid_{}", 20 + i % 10),
            Value::object([("value", i.into()), ("history", array(4))]),
        )?;
        add(
            format!("Meta_{}", i % 40),
            Value::object([("id", i.into()), ("label", format!("label_{i}").into())]),
        )?;
        add(format!("Heavy_{}", i % 30), Value::Undefined)?;
    }
    let full = m.time("binary350", || w.serialize_binary())?;
    let mut peer = m.time("load350", || {
        r.deserialize_binary(&full, Default::default())
    })?;
    let mut d = DeltaSerializer::new();
    d.serialize(&mut w)?;
    let change = |w: &mut World, tick: usize| {
        for i in (0..n).step_by(2) {
            let cid = targets[i as usize];
            let j = (2 * i as usize + tick) % 8;
            w.set_element(cid, i, 0, j, w.element(cid, i, 0, j) + 1.);
        }
    };
    change(&mut w, 0);
    peer.apply_delta(&d.serialize(&mut w)?)?;
    change(&mut w, 1);
    let patch = m.time("delta350", || d.serialize(&mut w))?;
    m.time("apply350", || peer.apply_delta(&patch))?;
    assert_eq!(peer.element(targets[0], 0, 0, 1), 2.);
    Ok((full, patch))
}
