//! Compiler output may omit the allocation of a complete numeric property bag.
use minecs::*;
use std::cell::Cell;

struct Capture(Cell<u64>);

impl System for Capture {
    fn init(&self, world: &mut World, eid: u32) -> Result<()> {
        self.0.set(world.number(0, eid, 0).to_bits());
        Ok(())
    }
}

fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(
        Schema::new("Numbers")
            .field(Field::new("x", FieldType::Number).required())
            .field(Field::new("y", FieldType::Float32).default_value(42))
            .field(Field::new("z", FieldType::Uint8)),
    )?;
    r.system(SystemDescriptor::new(
        "capture",
        vec!["Numbers".into()],
        || Capture(Cell::default()),
    ))?;
    Ok(r)
}

#[test]
fn scalar_paths_match_hooks_membership_and_network_packets() -> Result<()> {
    let r = registry()?;
    let mut generic = r.create_world(1, Default::default())?;
    let mut generated = r.create_world(1, Default::default())?;
    let mut a = DeltaSerializer::new();
    let mut b = DeltaSerializer::new();
    assert_eq!(a.serialize(&mut generic)?, b.serialize(&mut generated)?);
    for (x, y, z) in [
        (-0., 1. / 3., 257.25),
        (f64::INFINITY, -0., -1.),
        (f64::NAN, f64::NEG_INFINITY, 0.),
    ] {
        assert_eq!(generic.add_entity()?, 0);
        assert_eq!(generated.add_entity()?, 0);
        let data = Value::object([("x", x.into()), ("y", y.into()), ("z", z.into())]);
        generic.add_component(0, 0, &data, true)?;
        generated.add_numbers(0, 0, &[x, y, z])?;
        generated.add_numbers(0, 0, &[])?;
        assert_eq!(
            generated
                .get_system_as::<Capture>("capture")
                .unwrap()
                .0
                .get(),
            x.to_bits()
        );
        assert_eq!(a.serialize(&mut generic)?, b.serialize(&mut generated)?);
        assert_eq!(generic.serialize_binary()?, generated.serialize_binary()?);
        generic.remove_entity(0)?;
        generated.remove_entity(0)?;
        assert_eq!(a.serialize(&mut generic)?, b.serialize(&mut generated)?);
        assert!(generic.query(&[0])?.is_empty());
        assert!(generated.query(&[0])?.is_empty());
    }
    Ok(())
}

#[test]
fn failed_scalar_initialization_never_exposes_partial_rows() -> Result<()> {
    let mut r = registry()?;
    for (name, kind) in [
        ("Text", FieldType::String),
        ("Switch", FieldType::Boolean),
        ("Vector", FieldType::Fixed(Box::new(FieldType::Number), 1)),
    ] {
        r.register(Schema::new(name).field(Field::new("x", kind)))?;
    }
    let mut world = r.create_world(
        2,
        WorldOptions {
            components: Some(vec![]),
            ..Default::default()
        },
    )?;
    assert!(world.add_numbers(0, 0, &[1., 2., 3.]).is_err());
    let eid = world.add_entity()?;
    for cid in 0..4 {
        assert!(world.add_numbers(cid, eid, &[1.]).is_err());
        assert!(!world.has_component(cid, eid));
        assert!(world.is_component_registered(cid));
    }
    assert_eq!(world.number(0, eid, 0), 0.);
    world.add_numbers(0, eid, &[42., 10., -11.])?;
    assert_eq!(world.number(0, eid, 2), 245.);
    Ok(())
}

#[test]
fn typed_query_loop_allows_late_joins_and_propagates_failure() -> Result<()> {
    let registry = registry()?;
    let q = registry.define_query(&["Numbers"])?;
    let mut world = registry.world()?;
    let x = world.schema(0).handle::<f64>(0, "x")?;
    let id = world.add_entity()?;
    world.add_numbers(0, id, &[2., 0., 0.])?;
    let mut calls = Vec::new();
    let result = q.for_each(&mut world, |world, eid| {
        calls.push(eid);
        world.set(x, eid, world.get(x, eid) * 2.);
        if eid == 1 {
            return Err("end of frame".into());
        }
        let next = world.add_entity()?;
        world.add_numbers(0, next, &[world.get(x, eid), 1., 2.])
    });
    assert_eq!(result.unwrap_err(), "end of frame");
    assert_eq!(calls, [0, 1]);
    assert_eq!(world.get(x, 1), 8.);
    Ok(())
}
