//! Shape and object-number boundaries from test/parity/objects.test.ts.
use super::*;
use minecs::{Node, SerialMode};

fn check(values: impl IntoIterator<Item = Value>) {
    let registry = graph_registry();
    let mut host = world(&registry, 1000);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    let values = values.into_iter().collect::<Vec<_>>();
    for value in &values {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, value.clone());
    }
    send(&mut stream, &mut host, &mut peer);
    let bytes = host.serialize_binary().unwrap();
    let copy = registry
        .deserialize_binary(&bytes, Default::default())
        .unwrap();
    for (i, value) in values.iter().enumerate() {
        assert!(raw(&copy, i as u32).deep_equal(value), "full object {i}");
        assert!(raw(&peer, i as u32).deep_equal(value), "delta object {i}");
    }
    assert_eq!(peer.serialize_binary().unwrap(), bytes);
}

#[test]
fn sizes_order_prefixes_and_exact_key_list_limit() {
    for count in [0, 1, 31, 32, 33, 100] {
        check(
            [1.into(), Value::from("text")]
                .map(|v| Value::object((0..count).map(|i| (format!("n{count}_{i}"), v.clone())))),
        );
    }
    check([
        Value::object([("oa", 1.into()), ("ob", 2.into())]),
        Value::object([("ob", 2.into()), ("oa", 1.into())]),
        Value::object([("oa", 1.into())]),
        Value::object([("oa", 1.into()), ("ob", 2.into()), ("oc", 3.into())]),
        Value::object([("oa", 1.into()), ("ob", 2.into())]),
        Value::object([("oa", 3.into())]),
        Value::object([("ob", 3.into()), ("oa", 1.into())]),
    ]);
}

#[test]
fn overflow_the_shape_table_and_then_reuse_all_key_lists() {
    check(
        (0..300)
            .chain(0..300)
            .map(|i| Value::object([(format!("many{i}"), i.into()), ("id".to_owned(), i.into())])),
    );
}

#[test]
fn non_identifier_keys_and_nested_records_need_no_code_generation() {
    for nested in [false, true] {
        check((0..200).map(|i| {
            Value::object([
                ("a b", i.into()),
                ("\"quoted\"\n", (-0.0).into()),
                ("", Value::Undefined),
                ("2", "two".into()),
                (
                    "1",
                    if nested {
                        Value::object([("nested", i.into())])
                    } else {
                        "one".into()
                    },
                ),
                ("\u{2028}é世", Value::Null),
                ("__proto__", Value::object([("i", i.into())])),
                (
                    "blocked",
                    Value::object([("blocked2", Value::array([i.into()]))]),
                ),
            ])
        }));
    }
}

#[test]
fn cycles_and_shared_references_inside_repeated_shapes() {
    let registry = graph_registry();
    let mut host = world(&registry, 1000);
    let shared = Value::object([("shared", true.into())]);
    for i in 0..200 {
        let eid = spawn(&mut host, 0);
        let own: Value = Node::Object(Vec::new()).into();
        let item = Value::object([
            ("refs", i.into()),
            ("shared", shared.clone()),
            ("own", own.clone()),
        ]);
        own.set("again", item.clone()).unwrap();
        graph(&mut host, eid, item);
    }
    let copy = registry
        .deserialize_binary(&host.serialize_binary().unwrap(), Default::default())
        .unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    for receiver in [&copy, &peer] {
        let shared = raw(receiver, 0).get("shared").unwrap();
        for eid in 0..200 {
            let value = raw(receiver, eid);
            assert!(shared.same(&value.get("shared").unwrap()));
            assert!(value.same(&value.get("own").unwrap().get("again").unwrap()));
        }
    }
    host.read(0, 150, 0)
        .unwrap()
        .get("own")
        .unwrap()
        .set("more", 1.into())
        .unwrap();
    host.read(0, 3, 0)
        .unwrap()
        .set("refs", "changed".into())
        .unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(
        raw(&peer, 150).get("own").unwrap().get("more"),
        Some(1.into())
    );
    assert_eq!(raw(&peer, 3).get("refs"), Some("changed".into()));
    assert_eq!(
        peer.serialize_binary().unwrap(),
        host.serialize_binary().unwrap()
    );
}

#[test]
fn graphs_grow_shrink_and_return_to_earlier_shapes() {
    let registry = graph_registry();
    let mut host = world(&registry, 100);
    for i in 0..40 {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, Value::object([("grows", i.into())]));
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    for step in 1..12 {
        for i in 0..40 {
            if (i + step) % 3 != 0 {
                graph(
                    &mut host,
                    i,
                    Value::object([
                        (
                            "grows".to_owned(),
                            "x".repeat(((i * step) % 7 * 40) as usize).into(),
                        ),
                        (format!("k{}", step % 4), Value::array([i.into()])),
                    ]),
                );
            }
        }
        send(&mut stream, &mut host, &mut peer);
        for i in 0..40 {
            assert!(raw(&host, i).deep_equal(&raw(&peer, i)));
        }
    }
}

#[test]
fn serializers_keep_independent_shape_numbers() {
    let registry = graph_registry();
    let mut host = world(&registry, 100);
    for _ in 0..2 {
        spawn(&mut host, 0);
    }
    graph(&mut host, 0, Value::object([("first", 1.into())]));
    graph(&mut host, 1, Value::Null);
    let (mut a, mut first) = baseline(&registry, &mut host);
    graph(&mut host, 0, Value::object([("second", 1.into())]));
    let (mut b, mut second) = baseline(&registry, &mut host);
    graph(&mut host, 1, Value::object([("first", 2.into())]));
    send(&mut a, &mut host, &mut first);
    send(&mut b, &mut host, &mut second);
    for copy in [&first, &second] {
        assert_eq!(raw(copy, 0).get("second"), Some(1.into()));
        assert_eq!(raw(copy, 1).get("first"), Some(2.into()));
    }
}

#[test]
fn projected_values_shared_twice_keep_the_same_identity_after_numbering_growth() {
    let registry = graph_registry();
    for count in [1, 7, 8, 9, 30] {
        let mut host = world(&registry, 100);
        let projected: Value = Node::Projected {
            source: count.into(),
            to_json: |n| {
                let Value::Number(n) = n else { panic!("count") };
                Ok(Value::array(
                    (0..*n as i32).map(|i| Value::object([("i", i.into())])),
                ))
            },
        }
        .into();
        for _ in 0..2 {
            spawn(&mut host, 0);
        }
        graph(&mut host, 0, projected.clone());
        graph(&mut host, 1, Value::array([projected.clone(), projected]));
        for mode in [SerialMode::Binary, SerialMode::Base64] {
            let payload = host.serialize_world(mode).unwrap();
            let copy = registry
                .deserialize_world(&payload, Default::default())
                .unwrap();
            let first = raw(&copy, 0);
            assert_eq!(first.get("length"), Some(count.into()));
            assert!(raw(&copy, 1).get("0").unwrap().same(&first));
            assert!(raw(&copy, 1).get("1").unwrap().same(&first));
        }
    }
}

#[test]
fn deleted_last_member_is_released_for_use_elsewhere() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    let y = Value::object([("y", 1.into())]);
    for _ in 0..2 {
        spawn(&mut host, 0);
    }
    graph(
        &mut host,
        0,
        Value::object([("a", Value::object([("x", 1.into())])), ("b", y.clone())]),
    );
    graph(&mut host, 1, Value::Null);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    assert!(host.read(0, 0, 0).unwrap().delete("b"));
    send(&mut stream, &mut host, &mut peer);
    assert!(raw(&peer, 0).get("b").is_none());
    graph(&mut host, 1, Value::object([("c", y)]));
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(raw(&peer, 1).get("c").unwrap().get("y"), Some(1.into()));
}

#[test]
fn short_texts_that_outgrow_the_buffer() {
    let registry = graph_registry();
    let mut host = world(&registry, 40000);
    for i in 0..40000 {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, format!("{i:->60}").into());
    }
    let bytes = host.serialize_binary().unwrap();
    assert!(bytes.len() > 2_400_000);
    let copy = registry
        .deserialize_binary(&bytes, Default::default())
        .unwrap();
    for i in 0..40000 {
        assert_eq!(raw(&copy, i), format!("{i:->60}").into());
    }
}
