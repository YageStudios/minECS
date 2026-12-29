use minecs::*;
use serde_json::json;

fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(
        Schema::new("A")
            .field(Field::new("n", FieldType::Number).default_value(7))
            .field(
                Field::new("v", FieldType::Fixed(Box::new(FieldType::Float32), 3))
                    .default_value(Value::array([1, 2, 3].map(Value::from))),
            )
            .field(
                Field::new("o", FieldType::Object).default_value(Value::object([("hp", 1.into())])),
            )
            .field(Field::new("s", FieldType::String).default_value("hi")),
    )?;
    r.register(Schema::new("2"))?;
    r.register(Schema::new("Z"))?;
    Ok(r)
}

fn add(w: &mut World) -> Result<u32> {
    let e = w.add_entity()?;
    w.add_component(1, e, &Value::Undefined, true)?;
    Ok(e)
}

#[test]
fn json_order_sparse_lists_removed_fields_and_unset() -> Result<()> {
    let registry = registry()?;
    let mut w = registry.world()?;
    for _ in 0..3 {
        add(&mut w)?;
    }
    w.query(&[1])?;
    w.query(&[0])?;
    w.add_component(0, 2, &Value::Undefined, true)?;
    w.write(1, 1, 3, &Value::Undefined)?;
    w.set_number(1, 2, 0, -0.0);
    w.disable_component(1, 0)?;
    w.remove_entity(2)?;
    let json = w.serialize_json()?;
    let projected = json.try_to_json()?;
    assert_eq!(projected["queryOrder"], json!(["A", "2"]));
    assert_eq!(projected["queryMap"]["A"]["dense"], json!([0, 1, 2]));
    assert_eq!(
        projected["queryMap"]["A"]["toRemove"]["sparse"],
        json!([-1, -1, 0])
    );
    assert_eq!(projected["dirtyQueries"], json!(["A", "2"]));
    assert_eq!(projected["unset"], json!([[1, "A", "s"]]));
    assert_eq!(projected["residual"][0]["entityId"], 0);
    assert_eq!(projected["residual"][1]["entityId"], 2);
    assert_eq!(
        projected["entities"][1]["components"]["A"]["v"],
        json!({"0":1,"1":2,"2":3})
    );
    let mut copy = registry.world()?;
    copy.load_json(&json)?;
    assert_eq!(copy.serialize_binary()?, w.serialize_binary()?);
    assert_eq!(copy.number(1, 2, 0).to_bits(), (-0.0f64).to_bits());
    assert_eq!(copy.read(1, 1, 3)?, Value::Undefined);
    assert_eq!(copy.query(&[1])?, [0, 1]);
    copy.remove_entity(0)?;
    assert_eq!(copy.query(&[1])?, [1]);
    copy.load_json(&Value::parse_json(&json.stringify()?)?)?;
    assert_eq!(copy.element(1, 0, 1, 2), 3.);
    assert_eq!(copy.number(1, 2, 0).to_bits(), 0);
    Ok(())
}

#[test]
fn aliases_cycles_and_json_text_relinking() -> Result<()> {
    let registry = registry()?;
    let mut w = registry.world()?;
    let a = add(&mut w)?;
    let b = add(&mut w)?;
    let child = Value::object([("level", 1.into()), ("__proto__", 42.into())]);
    w.write(
        1,
        a,
        2,
        &Value::object([("x", Value::array([child.clone()]))]),
    )?;
    w.write(1, b, 2, &child)?;
    let payload = w.serialize_json()?;
    assert_eq!(
        payload.to_json()["shared"],
        json!([[[0, "A", "o", "x", 0], [1, "A", "o"]]])
    );
    let text = payload.stringify()?;
    child.set("level", 8.into())?;
    for snapshot in [payload, Value::parse_json(&text)?] {
        let mut peer = registry.world()?;
        peer.load_json(&snapshot)?;
        let value = peer.read(1, b, 2)?;
        assert_eq!(value.get("level"), Some(1.into()));
        assert_eq!(value.get("__proto__"), Some(42.into()));
        assert_eq!(
            peer.read(1, a, 2)?.get("x").unwrap().get("0"),
            Some(value.clone())
        );
        value.set("level", 5.into())?;
        peer.load_json(&snapshot)?;
        assert_eq!(peer.read(1, b, 2)?.get("level"), Some(1.into()));
        assert_eq!(child.get("level"), Some(8.into()));
    }
    child.set("self", child.clone())?;
    let cyclic = w.serialize_json()?;
    assert!(cyclic.stringify().is_err());
    let mut peer = registry.world()?;
    peer.load_json(&cyclic)?;
    let value = peer.read(1, b, 2)?;
    assert_eq!(value.get("self"), Some(value.clone()));
    assert_eq!(peer.serialize_binary()?, w.serialize_binary()?);
    Ok(())
}

#[test]
fn partial_defaults_and_failed_load_reach_delta_replica() -> Result<()> {
    let registry = registry()?;
    let mut w = registry.world()?;
    let e = add(&mut w)?;
    let mut serializer = DeltaSerializer::new();
    let mut replica =
        registry.deserialize_binary(&serializer.serialize(&mut w)?, Default::default())?;
    let mut data = w.serialize_json()?.to_json();
    data["entities"][0]["components"]["A"] = json!({"v":[4],"unknown":1,"n":8});
    assert!(w.load_json(&Value::from_json(&data)).is_err());
    assert_eq!(w.number(1, e, 0), 7.);
    assert_eq!([0, 1, 2].map(|i| w.element(1, e, 1, i)), [4., 2., 3.]);
    assert_eq!(w.read(1, e, 2)?.get("hp"), Some(1.into()));
    replica.apply_delta(&serializer.serialize(&mut w)?)?;
    assert_eq!(w.serialize_binary()?, replica.serialize_binary()?);
    data["entities"][0]["components"]["A"] = json!({"n":2,"o":{"hp":5}});
    data["entities"]
        .as_array_mut()
        .unwrap()
        .push(json!({"entityId":0,"components":{"A":{"v":[4],"unknown":1}}}));
    assert!(w.load_json(&Value::from_json(&data)).is_err());
    assert_eq!(w.number(1, e, 0), 2.);
    assert_eq!(w.read(1, e, 2)?.get("hp"), Some(5.into()));
    assert_eq!([0, 1, 2].map(|i| w.element(1, e, 1, i)), [4., 2., 3.]);
    Ok(())
}

#[test]
fn subset_layout_rebinds_extra_systems_and_drops_unseen_lazy_queries() -> Result<()> {
    struct Extra;
    impl System for Extra {
        fn run(&self, w: &mut World, e: u32) -> Result<()> {
            w.set_number(1, e, 0, 100.);
            Ok(())
        }
    }
    let mut registry = registry()?;
    registry.system(SystemDescriptor::new("extra", vec!["A".into()], || Extra))?;
    let options = WorldOptions {
        components: Some(vec!["A".into(), "Z".into()]),
        systems: Some(vec![]),
    };
    let mut host = registry.create_world(10, options.clone())?;
    add(&mut host)?;
    add(&mut host)?;
    host.query(&[2])?;
    for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
        let payload = host.serialize_world(mode)?;
        let mut peer = registry.deserialize_world(&payload, options.clone())?;
        assert_eq!(peer.component_list(), [1, 2]);
        assert_eq!(peer.serialize_binary()?, host.serialize_binary()?);
        let mut local = registry.world()?;
        local.query(&[0])?;
        local.deserialize_world(&payload)?;
        assert_eq!(local.component_list(), [1, 2, 0]);
        assert_eq!(local.component_layout(0), (0, 4));
        assert_eq!(
            local
                .queries()
                .iter()
                .map(|q| q.name.as_str())
                .collect::<Vec<_>>(),
            ["Z", "A"]
        );
        local.step()?;
        assert_eq!(local.number(1, 0, 0), 100.);
        local.add_component(0, 1, &Value::Undefined, true)?;
        assert!(!local.has_component(2, 1));
        assert_eq!(local.size(), 10);
        local.remove_entity(1)?;
        assert_eq!(local.add_entity()?, 1);
        let mut small = registry.create_world(9, WorldOptions::default())?;
        add(&mut small)?;
        let before = small.serialize_binary()?;
        assert!(
            small
                .deserialize_world(&payload)
                .unwrap_err()
                .contains("size 10")
        );
        assert_eq!(small.serialize_binary()?, before);
    }
    Ok(())
}

#[test]
fn malformed_metadata_does_not_replace_a_live_world() -> Result<()> {
    let mut w = registry()?.world()?;
    add(&mut w)?;
    let before = w.serialize_binary()?;
    let original = w.serialize_json()?.to_json();
    for (key, bad) in [
        ("bitflag", json!(3)),
        ("frame", json!("1")),
        ("entityCursor", json!(3000)),
        ("size", json!(-1)),
        (
            "componentMap",
            json!([["missing",{"generationId":0,"bitflag":1}]]),
        ),
        (
            "componentMap",
            json!([["A",{"generationId":999,"bitflag":1}]]),
        ),
        ("removed", json!([1001])),
        ("queryMap", json!({"bad":false})),
        ("dirtyQueries", json!([0])),
    ] {
        let mut data = original.clone();
        data[key] = bad;
        assert!(w.load_json(&Value::from_json(&data)).is_err(), "{key}");
        assert_eq!(before, w.serialize_binary()?);
    }
    Ok(())
}

#[test]
fn undefined_projection_omits_object_keys_and_retains_array_positions() -> Result<()> {
    let mut registry = Registry::new();
    registry.register(Schema::new("D").field(Field::new("x", FieldType::Object)))?;
    let mut world = registry.create_world(3, WorldOptions::default())?;
    let entity = world.add_entity()?;
    world.add_component(0, entity, &Value::Undefined, true)?;
    let returned: Value = Node::Projected {
        source: Value::Null,
        to_json: |_| Ok(Value::Undefined),
    }
    .into();
    // JSON.stringify(serializeWorld(SerialMode.JSON, world)) in TypeScript.
    for (value, expected) in [
        (returned.clone(), json!({})),
        (Value::object([("foo", returned.clone())]), json!({"x":{}})),
        (Value::array([returned.clone()]), json!({"x":[null]})),
        (
            Value::object([
                ("head", 1.into()),
                ("foo", returned.clone()),
                ("tail", 2.into()),
            ]),
            json!({"x":{"head":1,"tail":2}}),
        ),
    ] {
        world.write(0, entity, 0, &value)?;
        let snapshot = world.serialize_json()?;
        let text: serde_json::Value = serde_json::from_str(&snapshot.stringify()?).unwrap();
        assert_eq!(text["entities"][0]["components"]["D"], expected);
        assert_eq!(
            snapshot.try_to_json()?["entities"][0]["components"]["D"],
            expected
        );
    }
    Ok(())
}

#[test]
fn projected_properties_are_evaluated_once_and_preserve_cycle_checks() -> Result<()> {
    let state = Value::object([("calls", 0.into())]);
    let projected: Value = Node::Projected {
        source: state.clone(),
        to_json: |state| {
            let index = state.get("calls").unwrap().to_number()?;
            state.set("calls", (index + 1.0).into())?;
            Ok(if index == 0.0 {
                Value::Undefined
            } else {
                Value::Null
            })
        },
    }
    .into();
    let data = Value::object([("a", projected.clone()), ("b", projected)]);
    assert_eq!(data.stringify()?, r#"{"b":null}"#);
    assert_eq!(state.get("calls"), Some(2.into()));
    state.set("calls", 0.into())?;
    assert_eq!(data.try_to_json()?, json!({"b":null}));
    assert_eq!(state.get("calls"), Some(2.into()));

    // A replacement object's own toJSON is not invoked at the same property.
    let inner = Node::Projected {
        source: Value::object([("x", 1.into())]),
        to_json: |_| Err("second projection".into()),
    };
    let wrapper = Node::Projected {
        source: inner.into(),
        to_json: |value| Ok(value.clone()),
    };
    let returned = Value::object([("inner", wrapper.into())]);
    assert_eq!(returned.stringify()?, r#"{"inner":{"x":1}}"#);
    assert_eq!(returned.try_to_json()?, json!({"inner":{"x":1}}));

    let wrapped_date = Value::from(Node::Projected {
        source: Node::Date(0.0).into(),
        to_json: |value| Ok(value.clone()),
    });
    // A Date returned by another toJSON has no enumerable properties.
    assert_eq!(wrapped_date.stringify()?, "{}");
    assert_eq!(wrapped_date.try_to_json()?, json!({}));
    let array = Value::array([wrapped_date, Node::Date(0.0).into()]);
    assert_eq!(array.stringify()?, r#"[{},"1970-01-01T00:00:00.000Z"]"#);
    assert_eq!(
        array.try_to_json()?,
        json!([{}, "1970-01-01T00:00:00.000Z"])
    );

    let cyclic: Value = Node::Object(Vec::new()).into();
    let link: Value = Node::Projected {
        source: cyclic.clone(),
        to_json: |item| Ok(item.clone()),
    }
    .into();
    cyclic.set("link", link)?;
    assert_eq!(
        cyclic.stringify().unwrap_err(),
        "Converting circular structure to JSON"
    );
    assert_eq!(
        cyclic.try_to_json().unwrap_err(),
        "Converting circular structure to JSON"
    );
    Ok(())
}

#[test]
fn json_parser_distinguishes_malformed_utf16_from_literal_backslashes() -> Result<()> {
    for malformed in [
        r#""\u""#,
        r#""\uD80""#,
        r#""\ud8G0""#,
        r#""\ud800\udcZZ""#,
        r#""\uD800\x00""#,
        r#""\ud800\"#,
        r#"{"\ud800":2}"#,
    ] {
        assert!(
            Value::parse_json(malformed).is_err(),
            "accepted {malformed:?}"
        );
    }
    let text = r#"{"\\uD800":["\uD83D\uDE00","\uD800\\uD800","\\\uDC00","\u005C\uD800","\\\\","\\uXYZ!","\\n"]}"#;
    let value = Value::parse_json(text)?;
    let array = value.get(r#"\uD800"#).unwrap();
    assert_eq!(array.get("0"), Some("😀".into()));
    let mut units = vec![0xd800];
    units.extend(r#"\uD800"#.encode_utf16());
    assert_eq!(array.get("1"), Some(Value::Wtf16(units)));
    assert_eq!(array.get("2"), Some(Value::Wtf16(vec![92, 0xdc00])));
    assert_eq!(array.get("3"), Some(Value::Wtf16(vec![92, 0xd800])));
    assert_eq!(array.get("4"), Some(r#"\\"#.into()));
    assert_eq!(array.get("5"), Some(r#"\uXYZ!"#.into()));
    assert_eq!(array.get("6"), Some(r#"\n"#.into()));
    assert!(value.deep_equal(&Value::parse_json(&value.stringify()?)?));
    Ok(())
}
