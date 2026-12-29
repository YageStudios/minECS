//! test/EdgeCases.test.ts and test/World.extended.test.ts.
use super::*;
use serde_json::json;

fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(
        Schema::new("Mixed")
            .field(Field::new("n", FieldType::Number).default_value(1))
            .field(Field::new("b", FieldType::Boolean).default_value(false))
            .field(Field::new("s", FieldType::String))
            .field(Field::new("ns", FieldType::String).nullable())
            .field(Field::new(
                "v",
                FieldType::Fixed(Box::new(FieldType::Float32), 2),
            ))
            .field(Field::new("o", FieldType::Object).default_value(Node::Object(vec![])))
            .field(
                Field::new("list", FieldType::Array(Box::new(FieldType::Number)))
                    .default_value(Value::array([])),
            )
            .field(Field::new("y", FieldType::Number)),
    )?;
    Ok(r)
}

#[test]
fn undefined_keys_differ_from_missing_keys_even_without_reset() -> Result<()> {
    let mut w = registry()?.world()?;
    let id = w.add_entity()?;
    let input = Value::object([
        ("type", "Wrong".into()),
        ("n", Value::Undefined),
        ("s", "old".into()),
        ("y", Value::Undefined),
        ("v", Value::Undefined),
    ]);
    w.add_component(0, id, &input, true)?;
    let first = w.snapshot_component(0, id)?;
    assert_eq!(first.get("type"), Some("Mixed".into()));
    assert_eq!(first.get("n"), Some(1.into()));
    assert!(first.get("y").unwrap().same(&Value::Number(f64::NAN)));
    assert_eq!(first.get("v").unwrap().get("1"), Some(0.into()));
    assert_eq!(first.get("s"), Some("old".into()));
    w.remove_component(0, id)?;
    w.add_component(0, id, &Value::object([("s", Value::Undefined)]), false)?;
    let second = w.snapshot_component(0, id)?;
    assert_eq!(second.get("s"), Some(Value::Undefined));
    assert!(second.get("y").unwrap().same(&Value::Number(f64::NAN)));
    let unset = spawn(&mut w, 0)?;
    assert_eq!(w.snapshot_component(0, unset)?.get("y"), Some(0.into()));
    Ok(())
}

#[test]
fn cross_world_overrides_copy_fixed_columns_and_project_without_writing_back() -> Result<()> {
    let r = registry()?;
    let mut source = r.world()?;
    let mut target = r.world()?;
    let id = source.add_entity()?;
    let projected = Value::from(Node::Projected {
        source: 42.into(),
        to_json: |v| Ok(v.clone()),
    });
    let input = Value::object([
        ("n", projected),
        ("s", "hi".into()),
        ("v", Value::array([1.into(), 2.into()])),
    ]);
    source.add_component(0, id, &input, true)?;
    assert_eq!(source.number(0, id, 0), 42.);
    let object = Value::from(Node::Projected {
        source: 2.into(),
        to_json: |v| Ok(Value::object([("z", v.clone())])),
    });
    let accessor = source.accessor(0, id)?;
    let field = source.schema(0).field_index("o").unwrap();
    accessor.write(&mut source, field, &object)?;
    let copy = accessor.snapshot(&mut source)?;
    let a = target.add_entity()?;
    let b = target.add_entity()?;
    target.add_component(0, a, &copy, true)?;
    target.add_component(0, b, &copy, true)?;
    assert_eq!(accessor.read(&mut source, field)?, object);
    for eid in [a, b] {
        let snapshot = target.snapshot_component(0, eid)?;
        assert_eq!(snapshot.get("o").unwrap().get("z"), Some(2.into()));
        assert_eq!(snapshot.get("s"), Some("hi".into()));
        assert_eq!(snapshot.get("n"), Some(42.into()));
        assert_eq!(snapshot.get("v").unwrap().get("0"), Some(1.into()));
    }
    target.set_element(0, a, 2, 0, 50.);
    assert_eq!(source.element(0, id, 2, 0), 1.);
    assert_eq!(target.element(0, b, 2, 0), 1.);
    Ok(())
}

#[test]
fn mixed_worlds_track_accessor_writes_and_in_place_edits_independently() -> Result<()> {
    let r = registry()?;
    let mut worlds = Vec::new();
    for k in 0..7 {
        let mut w = r.create_world(16, Default::default())?;
        let id = w.add_entity()?;
        w.add_component(
            0,
            id,
            &Value::from_json(&json!({
                "n":k,"b":k%2==1,"s":format!("s{k}"),"ns":null,"v":[k,-k],"o":{"k":k},"list":[k,k]
            })),
            true,
        )?;
        let mut stream = DeltaSerializer::new();
        let mirror = r.deserialize_binary(stream.serialize_view(&mut w)?, Default::default())?;
        worlds.push((w, stream, mirror));
    }
    for (k, (w, _, _)) in worlds.iter_mut().enumerate() {
        let k = k as i32;
        let a = w.accessor(0, 0)?;
        let before = a.snapshot(w)?;
        assert_eq!(before.get("n"), Some(k.into()));
        assert_eq!(before.get("b"), Some((k % 2 == 1).into()));
        assert_eq!(before.get("ns"), Some(Value::Null));
        assert_eq!(before.get("v").unwrap().get("1"), Some((-k).into()));
        for (key, value) in [
            ("n", (k + 500).into()),
            ("b", (k % 2 == 0).into()),
            ("s", format!("changed{k}").into()),
            ("ns", format!("n{k}").into()),
            ("v", Value::array([k.into(), (k * 20).into()])),
        ] {
            let field = w.schema(0).field_index(key).unwrap();
            a.write(w, field, &value)?;
        }
        for (field, key, value) in [("o", "k", -k - 1), ("v", "0", k + 42), ("list", "0", 7)] {
            let index = w.schema(0).field_index(field).unwrap();
            a.read(w, index)?.set(key, value.into())?;
        }
        assert_eq!(before.get("n"), Some(k.into()));
        assert_eq!(before.get("v").unwrap().get("0"), Some((k + 42).into()));
        assert!(a.write(w, usize::MAX, &0.into()).is_err());
    }
    for (k, (w, stream, mirror)) in worlds.iter_mut().enumerate() {
        mirror.apply_delta(stream.serialize_view(w)?)?;
        let k = k as i32;
        let expected = json!({
            "n":k+500,"y":0,"b":k%2==0,"s":format!("changed{k}"),"ns":format!("n{k}"),
            "v":{"0":k+42,"1":k*20},"o":{"k":-k-1},"list":[7,k],"type":"Mixed"
        });
        assert_eq!(w.snapshot_component(0, 0)?.to_json(), expected);
        assert_eq!(mirror.snapshot_component(0, 0)?.to_json(), expected);
    }
    Ok(())
}

#[test]
fn accessor_addresses_can_outlive_membership_and_out_of_range_reads_are_undefined() -> Result<()> {
    let mut w = registry()?.create_world(5000, Default::default())?;
    let first = w.accessor(0, 0)?;
    let last = w.accessor(0, 4999)?;
    for id in (0..5000).step_by(97) {
        assert_eq!(w.accessor(0, id)?.read(&mut w, 0)?, 0.into());
    }
    assert_eq!(last, w.accessor(0, 4999)?);
    assert_eq!(first, w.accessor(0, 0)?);
    for invalid in [5000, 5001, 1_000_000_000, 1 << 31, u32::MAX] {
        let out = w.accessor(0, invalid)?;
        assert_eq!(out.read(&mut w, 0)?, Value::Undefined);
        assert!(!w.entity_exists(invalid));
    }
    assert_eq!(w.entity_cursor(), 0);
    let id = w.add_entity()?;
    assert_eq!(first.snapshot(&mut w)?.get("type"), Some("Mixed".into()));
    assert_eq!(w.snapshot_entity(id)?.to_json(), json!({}));
    w.add_component(0, id, &Value::Undefined, true)?;
    first.write(&mut w, 0, &12.into())?;
    w.remove_component(0, id)?;
    assert_eq!(w.snapshot_entity(id)?.to_json(), json!({}));
    assert_eq!(first.snapshot(&mut w)?.get("n"), Some(12.into()));
    w.add_component(0, id, &Value::Undefined, true)?;
    assert_eq!(first.read(&mut w, 0)?, 1.into());
    Ok(())
}
