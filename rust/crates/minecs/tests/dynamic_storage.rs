//! Dynamic slots retain JS accessor semantics across allocation, growth and reload.
use minecs::{
    Column, DeltaSerializer, Field, FieldType, Registry, Result, Schema, SerialMode, Store, Value,
};

#[test]
fn absent_slots_and_overflow_properties_remain_distinct_across_growth() -> Result<()> {
    let schema = Schema::new("Data").field(Field::new("value", FieldType::Object));
    let mut store = Store::new(&schema, 0)?;
    let shared = Value::object([("n", 3.into())]);
    let col = &mut store.columns[0];
    assert_eq!(col.raw(0), None);
    col.write(0, &Value::Undefined)?;
    col.write(15, &Value::Null)?;
    col.write(16, &"overwritten".into())?;
    col.write(16, &shared)?;
    col.write(2000, &shared)?;
    col.write(u32::MAX, &"extra".into())?;
    assert_eq!(col.raw(0), Some(&Value::Undefined));
    assert_eq!(col.raw(1), None);
    for capacity in [17, 31, 999, 2001] {
        store.resize(capacity)?;
        let col = &store.columns[0];
        assert_eq!(col.capacity(), capacity);
        assert_eq!(col.raw(1), Some(&Value::Undefined));
        assert_eq!(col.raw(15), Some(&Value::Null));
        assert!(col.read(16).same(&shared));
        assert!(col.read(2000).same(&shared));
        assert_eq!(col.raw(capacity as u32), None);
        assert_eq!(col.read(u32::MAX), "extra".into());
    }
    let col = &mut store.columns[0];
    assert_eq!(col.raw(1999), Some(&Value::Undefined));
    col.reset_for(u32::MAX);
    assert_eq!(col.raw(u32::MAX), None);
    col.reset_for(16);
    assert_eq!(col.raw(16), Some(&Value::Undefined));
    assert!(col.read(2000).same(&shared));
    let shadow = col.zero_like();
    assert_eq!(shadow.capacity(), 2001);
    assert_eq!(shadow.raw(2000), Some(&Value::Undefined));
    col.write(u32::MAX, &shared)?;
    col.reset();
    assert_eq!(col.raw(u32::MAX), None);
    assert_eq!(col.raw(2000), Some(&Value::Undefined));
    Ok(())
}

#[test]
fn scattered_updates_match_a_flat_reference_before_and_after_reset() -> Result<()> {
    let mut column = Column::new(&FieldType::Object, 4097)?;
    let mut expected = vec![Value::Undefined; column.capacity()];
    let mut state = 113_u32;
    for round in 0..10 {
        for step in 0..3000 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let eid = state % expected.len() as u32;
            let value = match state >> 29 {
                0 => Value::Undefined,
                1 => Value::Null,
                2 => Value::Number(-0.),
                3 => Value::Number(f64::NAN),
                4 => Value::object([("step", step.into())]),
                _ => format!("n{state}").into(),
            };
            column.replace(eid, value.clone())?;
            expected[eid as usize] = value;
        }
        let copy = column.clone();
        if round % 2 == 0 {
            column.reset();
        }
        for (i, value) in expected.iter().enumerate() {
            assert!(copy.raw(i as u32).unwrap().same(value));
            if round % 2 == 0 {
                assert_eq!(column.raw(i as u32), Some(&Value::Undefined));
            }
        }
        if round % 2 == 0 {
            expected.fill(Value::Undefined);
        }
    }
    Ok(())
}

#[test]
fn snapshots_and_deltas_preserve_aliases_residuals_reuse_and_unset_defaults() -> Result<()> {
    let mut registry = Registry::new();
    registry.register(
        Schema::new("StressName")
            .field(Field::new("name", FieldType::String).default_value("new"))
            .field(Field::new("meta", FieldType::Object)),
    )?;
    let mut host = registry.create_world(2001, Default::default())?;
    for _ in 0..host.size() {
        host.add_entity()?;
    }
    let shared = Value::object([("count", 0.into())]);
    for eid in [2000, 0, 1000] {
        host.add_component(0, eid, &Value::Undefined, true)?;
        host.write(0, eid, 0, &format!("e{eid}").into())?;
        host.write(0, eid, 1, &shared)?;
    }
    host.write(0, 0, 0, &Value::Undefined)?;
    host.remove_component(0, 1000)?;
    let snapshot = host.snapshot();
    assert_eq!(
        snapshot
            .get("0")
            .unwrap()
            .get("StressName")
            .unwrap()
            .get("name"),
        Some(Value::Undefined)
    );
    assert_eq!(snapshot.get("1000").unwrap().get("StressName"), None);

    for mode in [SerialMode::Binary, SerialMode::Json, SerialMode::Base64] {
        let data = host.serialize_world(mode)?;
        let mut copy = registry.deserialize_world(&data, Default::default())?;
        assert_eq!(copy.read(0, 0, 0)?, Value::Undefined);
        assert_eq!(copy.read(0, 1000, 0)?, "e1000".into());
        assert!(!copy.has_component(0, 1000));
        let a = copy.read(0, 0, 1)?;
        assert!(a.same(&copy.read(0, 1000, 1)?));
        assert!(a.same(&copy.read(0, 2000, 1)?));
        assert!(!a.same(&shared));
        assert_eq!(host.serialize_binary()?, copy.serialize_binary()?);
    }

    let mut stream = DeltaSerializer::new();
    let full = stream.serialize(&mut host)?;
    let mut peer = registry.deserialize_binary(&full, Default::default())?;
    host.add_component(0, 1000, &Value::Undefined, false)?;
    host.read(0, 1000, 1)?.set("count", 7.into())?;
    host.remove_entity(2000)?;
    peer.apply_delta(&stream.serialize(&mut host)?)?;
    assert_eq!(peer.read(0, 0, 1)?.get("count"), Some(7.into()));
    assert!(!peer.entity_exists(2000));
    assert_eq!(peer.read(0, 2000, 0)?, "e2000".into());
    assert_eq!(host.add_entity()?, 2000);
    host.add_component(0, 2000, &Value::Undefined, true)?;
    peer.apply_delta(&stream.serialize(&mut host)?)?;
    assert_eq!(peer.read(0, 2000, 0)?, "new".into());
    assert_eq!(peer.read(0, 2000, 1)?, Value::Undefined);
    assert_eq!(host.serialize_binary()?, peer.serialize_binary()?);

    let empty = registry
        .create_world(2001, Default::default())?
        .serialize_binary()?;
    host.load_binary(&empty)?;
    peer.apply_delta(&stream.serialize(&mut host)?)?;
    for id in [0, 1000, 2000] {
        assert_eq!(peer.read(0, id, 0)?, Value::Undefined);
        assert_eq!(peer.read(0, id, 1)?, Value::Undefined);
    }
    Ok(())
}
