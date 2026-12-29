use minecs::*;
use serde_json::json;

fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(Schema::new("Tag"))?;
    r.register(
        Schema::new("Position")
            .category(7)
            .field(Field::new("x", FieldType::Number).default_value(0))
            .field(Field::new("y", FieldType::Number).default_value(30)),
    )?;
    r.register(
        Schema::new("Values")
            .field(Field::new("text", FieldType::String))
            .field(Field::new("bool", FieldType::Boolean))
            .field(Field::new(
                "vec",
                FieldType::Fixed(Box::new(FieldType::Float32), 4),
            ))
            .field(Field::new(
                "long",
                FieldType::Fixed(Box::new(FieldType::Number), 40),
            ))
            .field(
                Field::new("obj", FieldType::Object)
                    .default_value(Value::object([("hp", 1.into())])),
            ),
    )?;
    Ok(r)
}

#[test]
fn basics_snapshots_validation_and_error_paths() -> Result<()> {
    let mut r = registry()?;
    let mut w = r.world()?;
    assert_eq!(w.size(), 1000);
    assert_eq!(w.capacity(), 1000);
    assert_eq!(w.frame(), 0.0);
    assert_eq!(w.snapshot().to_json(), json!({}));
    assert!(r.register(Schema::new("Later")).is_err());
    r.register(Schema::new("Position"))?;
    assert_eq!(r.get_component_by_type("Position").unwrap().category, 7.0);
    assert!(r.get_component_by_type("Bogus").is_none());
    assert_eq!(r.component_list().len(), 3);
    let p = w.component_id("Position")?;
    assert_eq!(p, 0);
    let a = w.add_entity()?;
    let b = w.add_entity()?;
    assert!(w.entity_exists(0));
    assert!(!w.has_component(p, a));
    assert!(!w.has_component(20, a));
    assert!(w.add_component(p, 999, &Value::Undefined, true).is_err());
    assert!(w.remove_component(p, 999).is_err());
    assert!(w.disable_component(p, 999).is_err());
    assert!(w.snapshot_entity(999).is_err());
    assert!(w.add_component(99, a, &Value::Undefined, true).is_err());
    w.disable_component(p, a)?;
    w.remove_component(p, a)?;
    for data in [json!({"x":"bad"}), json!({"unknown":3})] {
        let err = w
            .add_component(p, a, &Value::from_json(&data), true)
            .unwrap_err();
        assert!(
            err.contains("Invalid schema for component Position on entity 0"),
            "{err}"
        );
        assert!(!w.has_component(p, a));
    }
    let overrides = Value::object([("x", 5.into())]);
    w.add_component(p, a, &overrides, true)?;
    assert_eq!(overrides.get("y"), Some(30.into()));
    w.add_component(p, a, &Value::object([("x", 99.into())]), true)?;
    let address = w.accessor(p, a)?;
    let snap = address.snapshot(&mut w)?;
    assert_eq!(snap.to_json(), json!({"x":5,"y":30,"type":"Position"}));
    assert_eq!(address.read(&mut w, 88)?, Value::Undefined);
    assert!(address.write(&mut w, 88, &0.into()).is_err());
    address.write(&mut w, 0, &10.into())?;
    assert_eq!(snap.get("x"), Some(5.into()));
    w.add_component(1, a, &Value::Null, true)?;
    assert_eq!(
        w.snapshot().to_json(),
        json!({"0":{"Position":{"x":10,"y":30,"type":"Position"},"Tag":{"type":"Tag"}},"1":{}})
    );
    w.remove_component(p, a)?;
    assert_eq!(
        w.snapshot_entity(a)?.to_json(),
        json!({"Tag":{"type":"Tag"}})
    );
    assert_eq!(address.read(&mut w, 0)?, 10.into());
    w.add_component(p, a, &Value::Undefined, false)?;
    assert_eq!(address, w.accessor(p, a)?);
    assert_eq!(address.read(&mut w, 0)?, 0.into());
    w.disable_component(p, a)?;
    assert_eq!(
        w.snapshot_entity(a)?.to_json(),
        json!({"Tag":{"type":"Tag"}})
    );
    w.remove_entity(b)?;
    w.remove_entity(b)?;
    assert_eq!(w.removed(), [b]);
    w.delete_world();
    Ok(())
}

#[test]
fn exact_capacity_lifo_threshold_and_cursor() -> Result<()> {
    let r = registry()?;
    for size in [0, 1, 2, 49, 50, 99, 100, 150, 1000] {
        let mut w = r.create_world(size, Default::default())?;
        for i in 0..size {
            let id = w.add_entity()?;
            assert_eq!(id, i);
            w.add_component(0, id, &Value::Undefined, true)?;
        }
        for _ in 0..2 {
            assert_eq!(w.add_entity().unwrap_err(), "minECS - max entities reached");
        }
        assert_eq!(w.entity_cursor(), size);
        for id in 0..size {
            w.remove_entity(id)?;
        }
        for id in (0..size).rev() {
            assert_eq!(w.add_entity()?, id);
            assert!(!w.has_component(0, id));
        }
    }
    let mut w = r.create_world(100, Default::default())?;
    for _ in 0..5 {
        w.add_entity()?;
    }
    w.remove_entity(0)?;
    assert_eq!(w.add_entity()?, 5);
    w.remove_entity(1)?;
    assert_eq!(w.add_entity()?, 1);
    assert_eq!(w.add_entity()?, 6);
    assert_eq!(w.removed(), [0]);
    Ok(())
}

#[test]
fn array_reset_bounds_defaults_and_recycled_slots() -> Result<()> {
    let mut w = registry()?.create_world(3, Default::default())?;
    for _ in 0..3 {
        let eid = w.add_entity()?;
        w.add_component(
            2,
            eid,
            &Value::from_json(&json!({"text":"xyz","bool":true,"vec":[1,2,3,4],"long":vec![7;40]})),
            true,
        )?;
    }
    w.read(2, 0, 4)?.set("hp", 42.into())?;
    assert_eq!(w.read(2, 1, 4)?.get("hp"), Some(1.into()));
    w.remove_component(2, 1)?;
    w.add_component(
        2,
        1,
        &Value::object([("vec", Value::array([9.into()]))]),
        false,
    )?;
    assert_eq!(w.element(2, 1, 1, 1), 2.0);
    assert_eq!(w.read(2, 1, 3)?, "xyz".into());
    w.remove_component(2, 1)?;
    let too_long = Value::object([("vec", Value::array([1, 2, 3, 4, 5].map(Value::from)))]);
    assert!(w.add_component(2, 1, &too_long, true).is_err());
    assert!(!w.has_component(2, 1));
    w.add_component(
        2,
        1,
        &Value::object([("vec", Value::array([9.into(), 8.into()]))]),
        true,
    )?;
    for i in 0..40 {
        assert_eq!(w.element(2, 1, 2, i), 0.0);
        assert_eq!(w.element(2, 2, 2, i), 7.0);
    }
    assert_eq!(
        [0, 1, 2, 3].map(|i| w.element(2, 1, 1, i)),
        [9., 8., 0., 0.]
    );
    assert_eq!(
        [0, 1, 2, 3].map(|i| w.element(2, 2, 1, i)),
        [1., 2., 3., 4.]
    );
    w.set_element(2, 1, 1, 0, 0.1);
    assert_eq!(w.element(2, 1, 1, 0), 0.1f32 as f64);
    w.remove_entity(0)?;
    assert_eq!(w.add_entity()?, 0);
    w.add_component(2, 0, &Value::Undefined, true)?;
    assert_eq!(w.read(2, 0, 0)?, false.into());
    assert_eq!(w.read(2, 0, 3)?, Value::Undefined);
    assert_eq!(w.read(2, 0, 4)?.get("hp"), Some(1.into()));
    Ok(())
}

#[test]
fn aliases_and_independent_worlds_at_high_indices() -> Result<()> {
    let r = registry()?;
    let mut worlds = (0..8)
        .map(|_| r.create_world(4100, Default::default()))
        .collect::<Result<Vec<_>>>()?;
    for (i, w) in worlds.iter_mut().enumerate() {
        for _ in 0..4000 {
            w.add_entity()?;
        }
        let x: FieldHandle<f64> = w.schema(0).handle(0, "x")?;
        for eid in [3999, 0] {
            w.add_component(0, eid, &Value::Undefined, true)?;
            w.set(x, eid, i as f64 + eid as f64);
            w.set(x, eid, w.get(x, eid) + w.get(x, eid));
        }
        let from = w.snapshot_component(0, 3999)?;
        w.add_component(0, 1, &from, true)?;
    }
    for (i, w) in worlds.into_iter().enumerate() {
        assert_eq!(w.number(0, 0, 0), 2. * i as f64);
        assert_eq!(w.number(0, 3999, 0), 2. * (3999 + i) as f64);
        assert_eq!(w.number(0, 1, 0), w.number(0, 3999, 0));
    }
    Ok(())
}

#[test]
fn component_subsets_late_registration_and_utf16_order() -> Result<()> {
    let mut r = Registry::new();
    for name in ["\u{e000}", "💡", "3", "Å", "A", "Z", "a"] {
        r.register(Schema::new(name))?;
    }
    assert_eq!(
        r.component_list()
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["3", "A", "Z", "a", "Å", "💡", "\u{e000}"]
    );
    let options = WorldOptions {
        components: Some(vec!["Z".into(), "A".into(), "A".into()]),
        systems: None,
    };
    let mut w = r.create_world(3, options)?;
    assert_eq!(w.component_list(), [1, 2]);
    assert_eq!(w.component_layout(2), (0, 2));
    assert!(w.component(3).err().unwrap().contains("(registered: A, Z)"));
    assert!(
        w.query(&[1, 3])
            .unwrap_err()
            .contains("query A|a uses component a")
    );
    assert!(w.query(&[100]).is_err());
    let e = w.add_entity()?;
    w.add_component(3, e, &Value::Null, true)?;
    assert_eq!(w.component_layout(3), (0, 4));
    assert_eq!(w.component_list(), [1, 2, 3]);
    let undefined = WorldOptions {
        components: Some(vec!["missing".into()]),
        ..Default::default()
    };
    assert!(r.create_world(4, undefined).is_err());
    Ok(())
}

#[test]
fn generated_queries_across_generations() -> Result<()> {
    let mut r = Registry::new();
    for i in (0..128).rev() {
        r.register(Schema::new(format!("C{i:03}")))?;
    }
    let mut w = r.world()?;
    assert_eq!(w.entity_masks().len(), 5);
    for cid in 0..128 {
        assert_eq!(w.component_layout(cid), (cid / 31, 1 << (cid % 31)));
    }
    let key = [127, 31, 0, 62, 30];
    let query = w.define_query(&key)?;
    let a = w.add_entity()?;
    let b = w.add_entity()?;
    for cid in key {
        w.add_component(cid, b, &Value::Null, true)?;
    }
    assert!(!query.has(&w, b));
    assert_eq!(query.peek(&w)?, [b]);
    assert!(w.queries().is_empty());
    assert_eq!(query.execute(&mut w)?, [b]);
    for cid in key {
        w.add_component(cid, a, &Value::Undefined, true)?;
    }
    assert_eq!(w.query(&[0, 30, 31, 62, 127])?, [b, a]);
    assert_eq!(w.queries().len(), 1);
    assert_eq!(w.queries()[0].generations, [4, 1, 0, 2]);
    w.sort_query(&key, |a, b| a.cmp(&b))?;
    assert_eq!(w.query(&key)?, [a, b]);
    w.remove_component(62, a)?;
    assert!(query.has(&w, a));
    assert_eq!(w.peek(&key)?, [b]);
    w.query(&[31])?;
    assert!(!query.has(&w, a));
    w.disable_component(31, b)?;
    assert_eq!(w.query(&key)?, [b]);
    w.remove_entity(b)?;
    assert_eq!(w.query(&key)?, Vec::<u32>::new());
    Ok(())
}

#[test]
fn snapshots_keep_fixed_views_across_reuse_and_reload() -> Result<()> {
    let mut w = registry()?.create_world(1, Default::default())?;
    let e = w.add_entity()?;
    w.add_component(2, e, &Value::Undefined, true)?;
    let view = w.read(2, e, 1)?;
    let snapshot = w.snapshot_component(2, e)?;
    assert_eq!(snapshot.get("vec"), Some(view.clone()));
    view.set("1", 123.into())?;
    assert_eq!(w.element(2, e, 1, 1), 123.);
    let data = w.serialize_json()?;
    w.remove_entity(e)?;
    w.add_entity()?;
    w.add_component(2, e, &Value::Undefined, true)?;
    assert_eq!(view.get("1"), Some(0.into()));
    w.load_json(&data)?;
    assert_eq!(view.get("1"), Some(123.into()));
    Ok(())
}

#[test]
fn query_definition_order_is_registry_local_and_resolves_after_freeze() -> Result<()> {
    let mut r = Registry::new();
    for i in 1..32 {
        r.register(Schema::new(format!("S{i:02}")))?;
    }
    let definition = r.define_query(&["S31", "S01"])?;
    r.register(Schema::new("S00"))?;
    assert!(r.define_query(&["Missing"]).is_err());
    for _ in 0..2 {
        let mut w = r.world()?;
        let id = w.add_entity()?;
        w.add_component(1, id, &Value::Undefined, true)?;
        w.add_component(31, id, &Value::Undefined, true)?;
        assert_eq!(w.query(&[1, 31])?, [id]);
        assert_eq!(w.queries()[0].generations, [1, 0]);
        assert_eq!(definition.execute(&mut w)?, [id]);
    }
    let mut fresh = Registry::new();
    for schema in r.component_list() {
        fresh.register(schema.clone())?;
    }
    let mut w = fresh.world()?;
    assert!(w.query(&[1, 31])?.is_empty());
    assert_eq!(w.queries()[0].generations, [0, 1]);
    Ok(())
}

#[test]
fn one_definition_observes_commits_and_reuse_only_in_the_addressed_world() -> Result<()> {
    let mut registry = Registry::new();
    registry.register(Schema::new("Visible"))?;
    let query = registry.define_query(&["Visible"])?;
    let mut host = registry.create_world(1, Default::default())?;
    let mut client = registry.create_world(1, Default::default())?;
    for world in [&mut host, &mut client] {
        let eid = world.add_entity()?;
        world.add_component(0, eid, &Value::Undefined, true)?;
        assert!(!query.try_has(world, eid)?);
        assert!(world.queries().is_empty());
    }
    assert_eq!(query.execute(&mut host)?, [0]);
    assert!(query.has(&host, 0));
    assert!(!query.has(&client, 0));
    assert_eq!(query.execute(&mut client)?, [0]);
    host.remove_entity(0)?;
    assert!(query.try_has(&host, 0)?);
    assert!(query.try_has(&client, 0)?);
    assert_eq!(host.add_entity()?, 0);
    assert!(query.execute(&mut host)?.is_empty());
    assert!(!query.try_has(&host, 0)?);
    assert!(query.try_has(&client, 0)?);
    client.remove_component(0, 0)?;
    assert!(query.has(&client, 0));
    client.commit_removals();
    assert!(!query.has(&client, 0));
    Ok(())
}
