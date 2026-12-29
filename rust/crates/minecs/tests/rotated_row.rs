use minecs::{DeltaSerializer, Field, FieldType, Registry, Result, Schema, Value};

#[test]
fn every_rotation_matches_physical_constructor_and_preserves_input_order() -> Result<()> {
    for width in [2, 3, 4, 8, 9, 16, 33] {
        let mut registry = Registry::new();
        let mut schema = Schema::new("Row");
        let mut keys = Vec::new();
        let mut values = Vec::new();
        for i in 0..width {
            let kind = [
                FieldType::Int8,
                FieldType::Uint16,
                FieldType::Float32,
                FieldType::Number,
            ][i % 4]
                .clone();
            let key = format!("field{i}");
            schema.add_field(Field::new(&key, kind).required().default_value(i as u32));
            keys.push(key);
            values.push(if i == 3 { -0. } else { i as f64 / 7. - 321.75 });
        }
        registry.register(schema)?;
        let mut dynamic = registry.create_world(1, Default::default())?;
        let mut direct = registry.create_world(1, Default::default())?;
        let mut from_dynamic = DeltaSerializer::new();
        let mut from_direct = DeltaSerializer::new();
        assert_eq!(
            from_dynamic.serialize(&mut dynamic)?,
            from_direct.serialize(&mut direct)?
        );
        for i in 0..width {
            let eid = dynamic.add_entity()?;
            assert_eq!(eid, direct.add_entity()?);
            let row = Value::object((0..width).map(|offset| {
                let j = (offset + i) % width;
                (&keys[j], Value::Number(values[j]))
            }));
            let before = row.deep_clone();
            dynamic.add_component(0, eid, &row, i % 2 == 0)?;
            direct.add_numbers(0, eid, &values)?;
            assert_eq!(
                row.try_to_json()?.to_string(),
                before.try_to_json()?.to_string()
            );
            assert_eq!(
                from_dynamic.serialize(&mut dynamic)?,
                from_direct.serialize(&mut direct)?
            );
            assert_eq!(dynamic.serialize_binary()?, direct.serialize_binary()?);
            dynamic.remove_entity(eid)?;
            direct.remove_entity(eid)?;
        }
    }
    Ok(())
}

#[test]
fn a_wrong_last_key_must_still_apply_missing_defaults_before_rejecting_the_bag() -> Result<()> {
    let mut registry = Registry::new();
    registry.register(
        Schema::new("Pair")
            .field(Field::new("x", FieldType::Number).default_value(23))
            .field(Field::new("y", FieldType::Float32).required()),
    )?;
    let mut world = registry.create_world(1, Default::default())?;
    let id = world.add_entity()?;
    world.set_number(0, id, 1, -7.);
    let row = Value::object([("y", 17.into()), ("unknown", 3.into())]);
    assert_eq!(
        world.add_component(0, id, &row, true).unwrap_err(),
        "Invalid schema for component Pair on entity 0"
    );
    assert_eq!(row.get("x"), Some(23.into()));
    assert!(!world.has_component(0, id));
    assert_eq!(world.number(0, id, 1), -7.);
    Ok(())
}
