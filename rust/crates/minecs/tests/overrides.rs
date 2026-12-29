//! JS callers retain the original overrides even after addComponent throws.
//! These source-probed side effects are outside the operation runner's world snapshots.
use minecs::*;
use serde_json::json;

fn child() -> FieldType {
    FieldType::Nested(Box::new(
        Schema::new("Nested")
            .field(Field::new("id", FieldType::Number).required())
            .field(Field::new("label", FieldType::String).default_value("inner"))
            .plain(),
    ))
}

fn world(fields: Schema) -> Result<World> {
    let mut registry = Registry::new();
    registry.register(fields)?;
    let mut world = registry.create_world(4, Default::default())?;
    world.add_entity()?;
    Ok(world)
}

#[test]
fn invalid_rows_still_apply_defaults_to_every_array_and_map_item() -> Result<()> {
    let mut world = world(
        Schema::new("Probe")
            .field(Field::new("items", FieldType::Array(Box::new(child()))))
            .field(Field::new("table", FieldType::Map(Box::new(child()))))
            .field(Field::new("unit", child()))
            .field(Field::new("speed", FieldType::Number).default_value(8))
            .field(Field::new("name", FieldType::String).default_value("outer")),
    )?;
    let input = Value::from_json(&json!({
        "items": [{"id":"bad"}, {"id":2}, {}],
        "table": {"left":{"id":"bad"}, "right":{"id":3}},
        "unit": {"id":"bad"},
        "other": 1
    }));
    let untouched = world.serialize_binary()?;
    assert_eq!(
        world.add_component(0, 0, &input, true).unwrap_err(),
        "Invalid schema for component Probe on entity 0"
    );
    assert_eq!(world.serialize_binary()?, untouched);
    assert!(!world.has_component(0, 0));

    // AJV's allErrors option visits later siblings even after an earlier failure.
    assert_eq!(
        input.try_to_json()?,
        json!({
            "items": [{"id":"bad","label":"inner"}, {"id":2,"label":"inner"}, {"label":"inner"}],
            "table": {"left":{"id":"bad","label":"inner"}, "right":{"id":3,"label":"inner"}},
            "unit": {"id":"bad","label":"inner"},
            "other": 1, "speed": 8, "name": "outer"
        })
    );
    assert!(input.delete("other"));
    let items = input.get("items").unwrap();
    items.get("0").unwrap().set("id", 1.into())?;
    items.get("2").unwrap().set("id", 5.into())?;
    input
        .get("table")
        .unwrap()
        .get("left")
        .unwrap()
        .set("id", 2.into())?;
    input.get("unit").unwrap().set("id", 4.into())?;
    world.add_component(0, 0, &input, true)?;
    let address = world.accessor(0, 0)?;
    assert_eq!(address.read_named(&mut world, "items")?, items);
    assert_eq!(address.read_named(&mut world, "speed")?, 8.into());
    assert_eq!(address.read_named(&mut world, "name")?, "outer".into());

    let duplicate = Value::from_json(&json!({"items":[{"id":"bad"}]}));
    world.add_component(0, 0, &duplicate, true)?;
    assert_eq!(duplicate.try_to_json()?, json!({"items":[{"id":"bad"}]}));
    Ok(())
}

#[test]
fn typed_array_conversion_shallow_copies_at_the_first_array_field() -> Result<()> {
    let mut world = world(
        Schema::new("Probe")
            .field(Field::new("x", FieldType::Number))
            .field(Field::new(
                "v",
                FieldType::Fixed(Box::new(FieldType::Uint8), 3),
            ))
            .field(Field::new("meta", child()))
            .field(Field::new("a", FieldType::String))
            .field(Field::new("name", FieldType::String).default_value("ok")),
    )?;
    let projected = |source| {
        Value::from(Node::Projected {
            source,
            to_json: |v| Ok(v.clone()),
        })
    };
    let before = projected(4.into());
    let after = projected("p".into());
    let typed = Value::from(Node::Typed(TypedArray::U8(vec![4, 2])));
    let meta = Value::object([("id", 5.into())]);
    let input = Value::object([
        ("extra", "invalid".into()),
        ("x", before),
        ("v", typed.clone()),
        ("meta", meta.clone()),
        ("a", after.clone()),
    ]);
    assert_eq!(
        world.add_component(0, 0, &input, true).unwrap_err(),
        "Invalid schema for component Probe on entity 0"
    );
    // x was projected in the original. Only the copy sees the later projection
    // and the outer default. Both bags retain the same nested object.
    assert_eq!(input.get("x"), Some(4.into()));
    assert_eq!(input.get("v"), Some(typed));
    assert_eq!(input.get("a"), Some(after));
    assert_eq!(input.get("name"), None);
    assert_eq!(meta.get("label"), Some("inner".into()));
    assert!(!world.has_component(0, 0));
    assert!(input.delete("extra"));
    world.add_component(0, 0, &input, true)?;
    let address = world.accessor(0, 0)?;
    assert_eq!(address.read_named(&mut world, "meta")?, meta);
    assert_eq!(address.read_named(&mut world, "a")?, "p".into());
    assert_eq!(address.read_named(&mut world, "name")?, "ok".into());
    assert_eq!([0, 1, 2].map(|i| world.element(0, 0, 1, i)), [4., 2., 0.]);
    Ok(())
}
