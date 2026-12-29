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

#[test]
fn late_dynamic_registration_survives_regrowth_and_disabled_id_reuse() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use minecs::WorldOptions;

    // Recorded from src/index.ts at 01dec01. Both JSON and binary loads
    // lead to the same three deltas despite changing the logical size.
    let deltas = [
        concat!(
            "AAYBAgEAIQAAAAEAAgADAAQABQAGAAcACAAJAAoACwAMAA0ADgAPABAAEQASABMAFAAVABYAFwAY",
            "ABkAGgAbABwAHQAeAB8AIAAAACEAIQAAAAQAAAAAAAIMTWFya2VyAAAAAAAAAAEITmFtZQAAAAAAAAAC",
            "AAEITmFtZQACAA8AIAAACE5hbWUAAQAAAABAAAAAAAAAAAABAAAAAAAAAAAAAAABAAAAAgAPAAAAAgAQ",
            "AAAAAAAAANUAAQABAAAAAwAPEAAEQAAAAAAAAAAAEAAAIA4BAQABAm4="
        ),
        "AAYCAgIhIQAAAAQAAAAAIQACAQAhAAACAQAhAAEAAQAAAAAAAABAAAEAAQAAAAIADxAABEAIAAAAAAAAACAOAQEAAQJu",
        "AAYCAgMhIQAAAAQAAAAAIgEgIQABAAABAAAAAQAAAAEAIAAAAAIAAAAAAAA=",
    ];
    let mut registry = Registry::new();
    registry.register(Schema::new("Marker"))?;
    registry.register(Schema::new("Name").field(Field::new("meta", FieldType::Object)))?;
    let source = |size| -> Result<_> {
        let options = WorldOptions {
            components: Some(vec!["Marker".into()]),
            ..Default::default()
        };
        let mut w = registry.create_world(size, options)?;
        for _ in 0..size {
            w.add_entity()?;
        }
        Ok(w)
    };

    for mode in [SerialMode::Json, SerialMode::Binary] {
        let mut host = source(33)?;
        host.deserialize_world(&source(17)?.serialize_world(mode)?)?;
        let data = Value::object([("meta", Value::object([("n", 1.into())]))]);
        host.add_component(1, 16, &data, true)?;
        let first = host.read(1, 16, 0)?;
        let mut stream = DeltaSerializer::new();
        let mut peer = registry.create_world(33, Default::default())?;
        peer.load_binary(&stream.serialize(&mut host)?)?;
        assert_eq!(peer.size(), 17);
        assert_eq!(peer.read(1, 16, 0)?.get("n"), Some(1.into()));

        host.deserialize_world(&source(33)?.serialize_world(mode)?)?;
        let shared = Value::object([("n", 2.into())]);
        for eid in [32, 15] {
            host.add_component(1, eid, &Value::Undefined, true)?;
            host.write(1, eid, 0, &shared)?;
        }
        assert_eq!(host.query(&[1])?, [15, 32]);
        host.disable_component(1, 32)?;
        let mut send =
            |index: usize, host: &mut minecs::World, peer: &mut minecs::World| -> Result<()> {
                let packet = stream.serialize(host)?;
                assert_eq!(STANDARD.encode(&packet), deltas[index]);
                peer.apply_delta(&packet)
            };
        send(0, &mut host, &mut peer)?;
        assert_eq!(peer.size(), 33);
        assert_eq!(peer.read(1, 16, 0)?, Value::Undefined);
        assert_eq!(first.get("n"), Some(1.into()));
        assert!(peer.read(1, 32, 0)?.same(&peer.read(1, 15, 0)?));
        assert!(!peer.has_component(1, 32));
        assert_eq!(peer.query(&[1])?, [15, 32]);

        host.read(1, 15, 0)?.set("n", 3.into())?;
        host.remove_entity(32)?;
        send(1, &mut host, &mut peer)?;
        assert_eq!(host.query(&[1])?, [15]);
        assert_eq!(peer.query(&[1])?, [15]);
        assert_eq!(peer.read(1, 32, 0)?.get("n"), Some(3.into()));

        assert_eq!(host.add_entity()?, 32);
        host.add_component(1, 32, &Value::Undefined, false)?;
        send(2, &mut host, &mut peer)?;
        assert_eq!(host.query(&[1])?, [15, 32]);
        assert_eq!(peer.query(&[1])?, [15, 32]);
        assert!(peer.read(1, 32, 0)?.same(&peer.read(1, 15, 0)?));
        let text = host.serialize_json()?.stringify()?;
        peer.load_json(&Value::parse_json(&text)?)?;
        assert!(peer.read(1, 32, 0)?.same(&peer.read(1, 15, 0)?));
        assert_eq!(host.serialize_binary()?, peer.serialize_binary()?);
    }
    Ok(())
}

#[test]
fn mixed_store_growth_truncates_only_array_indices_outside_the_new_length() -> Result<()> {
    // src/Storage.ts assigns array.length on a mixed store. Slots 17 and
    // 19 start in the same partial page, on opposite sides of the cutoff.
    let schema = Schema::new("Data")
        .field(Field::new("n", FieldType::Number))
        .field(Field::new("label", FieldType::String));
    let mut store = Store::new(&schema, 17)?;
    for (id, value) in [
        (16, "old"),
        (17, "a"),
        (19, "b"),
        (32, "c"),
        (u32::MAX, "max"),
    ] {
        store.columns[1].write(id, &Value::from(value))?;
    }
    assert!(store.resize(16).is_err());
    assert_eq!(store.columns[1].read(19), "b".into());
    store.resize(18)?;
    let col = &store.columns[1];
    assert_eq!(col.read(16), "old".into());
    assert_eq!(col.read(17), "a".into());
    assert_eq!(col.raw(19), None);
    assert_eq!(col.raw(32), None);
    assert_eq!(col.read(u32::MAX), "max".into());
    store.resize(33)?;
    let col = &store.columns[1];
    assert_eq!(col.raw(19), Some(&Value::Undefined));
    assert_eq!(col.raw(32), Some(&Value::Undefined));
    assert_eq!(col.read(u32::MAX), "max".into());
    Ok(())
}
