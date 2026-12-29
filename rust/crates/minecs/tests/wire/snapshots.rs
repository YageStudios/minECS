//! Payload contents and load semantics from test/parity/{snapshot,loading}.test.ts.
use super::*;
use minecs::{Node, SerialMode, TypedArray};

const MODES: [SerialMode; 3] = [SerialMode::Binary, SerialMode::Base64, SerialMode::Json];

#[test]
fn strings_preserve_code_units_lengths_and_the_following_record() {
    let registry = registry([Schema::new("Text")
        .field(Field::new("s", T::String))
        .field(Field::new("d", T::String).default_value("fallback"))]);
    let mut values = vec![
        "".into(),
        "é ÿ".into(),
        "日本語".into(),
        "🎮 ok".into(),
        Value::Wtf16(vec![97, 0xd800, 98]),
        "a\0b".into(),
        "a".repeat(255).into(),
        "b".repeat(256).into(),
        "c".repeat(300).into(),
        "d".repeat(70000).into(),
        "日".repeat(70000).into(),
    ];
    for n in [0, 1, 63, 64, 65, 8192, 8193] {
        values.push(Value::String(
            (0..n).map(|i| char::from((i * 7) as u8)).collect(),
        ));
    }
    let mut host = world(&registry, 64);
    for value in &values {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, value.clone());
        host.write(0, eid, 1, &Value::Undefined).unwrap();
        let after = spawn(&mut host, 0);
        graph(&mut host, after, "after".into());
    }
    for mode in MODES {
        let payload = host.serialize_world(mode).unwrap();
        let mut copy = registry
            .deserialize_world(&payload, WorldOptions::default())
            .unwrap();
        for (i, value) in values.iter().enumerate() {
            let eid = 2 * i as u32;
            assert_eq!(&raw(&copy, eid), value);
            assert_eq!(copy.read_raw(0, eid, 1).unwrap(), Value::Undefined);
            assert_eq!(raw(&copy, eid + 1), "after".into());
            assert_eq!(copy.read_raw(0, eid + 1, 1).unwrap(), "fallback".into());
        }
        assert_eq!(
            host.serialize_binary().unwrap(),
            copy.serialize_binary().unwrap()
        );
    }
}

#[test]
fn non_json_numbers_holes_collections_and_lookalikes() {
    let registry = graph_registry();
    let mut host = world(&registry, 32);
    let map = Node::Map(vec![(
        "a".into(),
        Node::Map(vec![(1.into(), 2.into())]).into(),
    )]);
    let holes = Value::array([
        Value::Undefined,
        Value::Hole,
        2.into(),
        Value::Hole,
        Value::Hole,
        Value::Hole,
    ]);
    let values = [
        Value::Null,
        Value::Undefined,
        0.into(),
        false.into(),
        "".into(),
        Value::array([]),
        Value::array([Value::array([])]),
        Value::object([("名", "日本".into()), ("list", Value::array(["🎮".into()]))]),
        Value::object([
            ("a", f64::NAN.into()),
            ("b", f64::INFINITY.into()),
            ("c", f64::NEG_INFINITY.into()),
        ]),
        Value::object([
            ("a", (-0.0).into()),
            ("b", Value::array([(-0.0).into(), 0.into()])),
        ]),
        Value::object([
            ("a", Value::Undefined),
            ("b", Value::array([Value::Undefined, 1.into(), Value::Null])),
        ]),
        Value::object([
            ("m", map.into()),
            ("s", Node::Set(vec![3.into(), "x".into()]).into()),
        ]),
        Value::object([
            ("dataType", "Map".into()),
            (
                "value",
                Value::array([Value::array(["a".into(), 1.into()])]),
            ),
        ]),
        Value::object([
            ("dataType", "Set".into()),
            ("value", Value::array([1.into()])),
        ]),
        Value::object([("z", 1.into()), ("a", 2.into()), ("m", 3.into())]),
        Value::object([
            ("bytes", Node::Typed(TypedArray::U8(vec![1, 2, 255])).into()),
            ("f", Node::Typed(TypedArray::F32(vec![0.5, -0.0])).into()),
        ]),
        Value::object([
            ("__proto__", Value::object([("a", 1.into())])),
            ("b", 2.into()),
        ]),
        Value::object([
            ("a", Node::Object(vec![]).into()),
            ("b", Value::array([])),
            ("c", "".into()),
        ]),
        Value::array([
            holes,
            Value::array([Value::Hole, Value::Hole, Value::Hole]),
            Value::array([]),
            Value::array([1.into()]),
        ]),
    ];
    for value in &values {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, value.clone());
    }
    for mode in MODES {
        let payload = host.serialize_world(mode).unwrap();
        let mut copy = registry
            .deserialize_world(&payload, WorldOptions::default())
            .unwrap();
        for (i, value) in values.iter().enumerate() {
            let actual = raw(&copy, i as u32);
            assert!(actual.deep_equal(value), "{mode:?} {i} {actual:?}");
            if matches!(value, Value::Object(_)) {
                assert!(!actual.same(value));
            }
        }
        assert_eq!(
            host.serialize_binary().unwrap(),
            copy.serialize_binary().unwrap()
        );
    }
}

#[test]
fn long_lists_nested_objects_and_fields_named_id_and_store() {
    let inner = Schema::new("Inner")
        .plain()
        .field(Field::new("a", T::Number).nullable())
        .field(Field::new("extra", T::Object).nullable());
    let registry = registry([Schema::new("Data")
        .field(Field::new("store", T::Number))
        .field(Field::new("id", T::String))
        .field(Field::new("nums", T::Array(Box::new(T::Number))))
        .field(Field::new("strs", T::Array(Box::new(T::String))))
        .field(Field::new("one", T::Nested(Box::new(inner.clone()))))
        .field(Field::new(
            "many",
            T::Array(Box::new(T::Nested(Box::new(inner)))),
        ))]);
    let mut host = world(&registry, 8);
    let data = Value::object([
        ("store", 3.into()),
        ("id", "hero".into()),
        ("nums", Value::array((0..70000).map(Value::from))),
        ("strs", Value::array(["日".into(), "x".repeat(400).into()])),
        (
            "one",
            Value::from_json(&serde_json::json!({"a":1,"extra":{"deep":[1,{"x":2}]}})),
        ),
        (
            "many",
            Value::from_json(
                &serde_json::json!([{"a":null,"extra":{"k":"v"}},{"a":2,"extra":null}]),
            ),
        ),
    ]);
    let eid = host.add_entity().unwrap();
    host.add_component(0, eid, &data, true).unwrap();
    for mode in MODES {
        let mut copy = registry
            .deserialize_world(
                &host.serialize_world(mode).unwrap(),
                WorldOptions::default(),
            )
            .unwrap();
        for (i, name) in ["store", "id", "nums", "strs", "one", "many"]
            .iter()
            .enumerate()
        {
            assert!(
                copy.read_raw(0, eid, i)
                    .unwrap()
                    .deep_equal(&data.get(name).unwrap()),
                "{name}"
            );
        }
        assert_eq!(
            host.serialize_binary().unwrap(),
            copy.serialize_binary().unwrap()
        );
    }
}

#[test]
fn later_dynamic_writes_are_encoded_by_value_even_when_the_schema_differs() {
    let registry =
        registry([Schema::new("Text")
            .field(Field::new("s", T::String))
            .field(Field::new(
                "one",
                T::Nested(Box::new(
                    Schema::new("Inner")
                        .plain()
                        .field(Field::new("a", T::Number)),
                )),
            ))]);
    let mut host = world(&registry, 1);
    spawn(&mut host, 0);
    graph(&mut host, 0, "a".into());
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    for v in [
        5.into(),
        Value::object([("a", 1.into())]),
        Value::array(["日".into()]),
        true.into(),
        0.into(),
        (-0.0).into(),
    ] {
        graph(&mut host, 0, v.clone());
        send(&mut stream, &mut host, &mut peer);
        let copy = registry
            .deserialize_binary(&host.serialize_binary().unwrap(), WorldOptions::default())
            .unwrap();
        for receiver in [&peer, &copy] {
            assert!(raw(receiver, 0).deep_equal(&v));
            if matches!(v, Value::Number(_)) {
                assert!(raw(receiver, 0).same(&v));
            }
        }
    }
    let value = Value::object([("extra", Value::Null), ("bonus", Value::array([1.into()]))]);
    host.write(0, 0, 1, &value).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert!(peer.read_raw(0, 0, 1).unwrap().deep_equal(&value));
}

#[test]
fn base64_accepts_optional_padding_url_safe_alphabet_whitespace_and_punctuation() {
    let registry = graph_registry();
    let mut host = world(&registry, 32);
    let mut peer = world(&registry, 32);
    for n in 0..9 {
        let eid = spawn(&mut host, 0);
        graph(
            &mut host,
            eid,
            Value::object([
                ("text", "ÿþ?>".repeat(n).into()),
                ("x", (-1.0 / (n + 3) as f64).into()),
            ]),
        );
        let bytes = host.serialize_binary().unwrap();
        let text = host.serialize_base64().unwrap();
        let (a, b) = text.split_at(text.len() / 2);
        for spelling in [
            text.clone(),
            text.trim_end_matches('=').to_owned(),
            text.replace('+', "-").replace('/', "_"),
            format!("{a}\n \t{b}"),
            format!("{a}!{b}"),
        ] {
            peer.load_base64(&spelling).unwrap();
            assert_eq!(peer.serialize_binary().unwrap(), bytes);
        }
    }
}

#[test]
fn query_order_and_reuse_follow_the_source_even_in_a_larger_used_world() {
    let registry = registry([
        Schema::new("7"),
        Schema::new("A").field(Field::new("x", T::Number)),
        Schema::new("B"),
    ]);
    for mode in MODES {
        let mut host = world(&registry, 100);
        let mut peer = world(&registry, 4000);
        for query in [&[1][..], &[0], &[1, 2]] {
            host.query(query).unwrap();
        }
        for query in [&[1, 2][..], &[0], &[1]] {
            peer.query(query).unwrap();
        }
        for _ in 0..8 {
            spawn(&mut host, 1);
        }
        for _ in 0..10 {
            let id = spawn(&mut peer, 1);
            peer.set_number(1, id, 0, 100.0 + id as f64);
            add(&mut peer, 2, id);
        }
        peer.deserialize_world(&host.serialize_world(mode).unwrap())
            .unwrap();
        assert_eq!(
            host.serialize_binary().unwrap(),
            peer.serialize_binary().unwrap()
        );
        assert!(!peer.has_component(2, 1));
        assert_eq!(peer.number(1, 9, 0), 0.0);
        for w in [&mut host, &mut peer] {
            for eid in [1, 3, 5] {
                w.remove_entity(eid).unwrap();
            }
        }
        let ids = |w: &mut World| (0..3).map(|_| w.add_entity().unwrap()).collect::<Vec<_>>();
        let expected = ids(&mut host);
        assert!(expected.contains(&5));
        assert_eq!(ids(&mut peer), expected);
        assert_eq!(
            host.serialize_binary().unwrap(),
            peer.serialize_binary().unwrap()
        );
    }
}

#[test]
fn missing_query_slot_survives_narrow_and_wide_lists() {
    let registry = registry([Schema::new("Tag")]);
    for size in [32, 70000] {
        let mut host = world(&registry, size);
        spawn(&mut host, 0);
        host.query(&[0]).unwrap();
        let json = host.serialize_json().unwrap();
        let query = json.get("queryMap").unwrap().get("Tag").unwrap();
        query
            .set("dense", Value::array([0.into(), (-1).into()]))
            .unwrap();
        query
            .get("toRemove")
            .unwrap()
            .set("dense", Value::array([(-1).into()]))
            .unwrap();
        host.load_json(&json).unwrap();
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        assert_eq!(peer.queries()[0].members.dense, [0, u32::MAX]);
        assert_eq!(peer.queries()[0].to_remove.dense, [u32::MAX]);
        send(&mut stream, &mut host, &mut peer);
        send(&mut stream, &mut host, &mut peer);
        assert_eq!(peer.queries()[0].members.dense, [0, u32::MAX]);
        assert_eq!(peer.queries()[0].to_remove.dense, [u32::MAX]);
    }
}
