//! Object identity and shape sequences from test/parity/{shared,objects}.test.ts.
use super::*;
use minecs::{Node, SerialMode, TypedArray};

fn hp(n: i32) -> Value {
    Value::object([("hp", n.into())])
}

#[test]
fn identity_across_entities_components_fields_and_residual_slots_but_not_worlds() {
    let registry = registry([
        Schema::new("A")
            .field(Field::new("o", T::Object))
            .field(Field::new("p", T::Object)),
        Schema::new("B").field(Field::new("o", T::Object)),
    ]);
    let mut host = world(&registry, 20);
    let shared = hp(1);
    for _ in 0..4 {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, shared.clone());
    }
    add(&mut host, 1, 3);
    host.write(1, 3, 0, &shared).unwrap();
    let extra = Value::object([
        ("left", shared.clone()),
        ("right", shared.clone()),
        ("other", hp(1)),
    ]);
    host.write(0, 3, 1, &extra).unwrap();
    host.remove_component(0, 0).unwrap();
    host.disable_component(0, 1).unwrap();
    host.remove_entity(2).unwrap();

    for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
        let packet = host.serialize_world(mode).unwrap();
        let mut copy = registry
            .deserialize_world(&packet, WorldOptions::default())
            .unwrap();
        let other = registry
            .deserialize_world(&packet, WorldOptions::default())
            .unwrap();
        assert_eq!(
            host.serialize_binary().unwrap(),
            copy.serialize_binary().unwrap()
        );
        copy.read(1, 3, 0).unwrap().set("hp", 9.into()).unwrap();
        copy.add_component(0, 0, &Value::Undefined, false).unwrap();
        let target = raw(&copy, 3);
        let value = copy.read_raw(0, 3, 1).unwrap();
        assert_eq!(target.get("hp"), Some(9.into()));
        assert!(value.get("left").unwrap().same(&target));
        assert!(value.get("right").unwrap().same(&target));
        assert!(!value.get("other").unwrap().same(&target));
        assert_eq!(value.get("other").unwrap().get("hp"), Some(1.into()));
        for eid in 0..4 {
            assert!(raw(&copy, eid).same(&target));
            assert!(!raw(&other, eid).same(&target));
            assert!(!raw(&host, eid).same(&target));
            assert_eq!(raw(&other, eid).get("hp"), Some(1.into()));
        }
    }
}

#[test]
fn reference_order_across_cycles_projected_objects_map_keys_and_sets() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    let key = hp(1);
    let last = hp(2);
    let projected: Value = Node::Projected {
        source: true.into(),
        to_json: |_| Ok(Value::object([("from", "json".into())])),
    }
    .into();
    let left = Value::array([]);
    let right = Value::object([("left", left.clone())]);
    left.set("0", right.clone()).unwrap();
    let cycle = hp(3);
    cycle.set("self", cycle.clone()).unwrap();
    let map = Node::Map(vec![
        (key.clone(), last.clone()),
        ("back".into(), key.clone()),
    ]);
    let set = Node::Set(vec![key.clone(), last.clone()]);
    let list = Value::array([
        projected.clone(),
        map.into(),
        set.into(),
        left,
        cycle.clone(),
        last.clone(),
    ]);
    let a = spawn(&mut host, 0);
    let b = spawn(&mut host, 0);
    graph(&mut host, a, list);
    host.write(0, a, 1, &Value::array([projected.clone(), projected]))
        .unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    let first = raw(&peer, a);
    let projected = first.get("0").unwrap();
    assert_eq!(projected.get("from"), Some("json".into()));
    for i in ["0", "1"] {
        assert!(projected.same(&peer.read_raw(0, a, 1).unwrap().get(i).unwrap()));
    }
    graph(&mut host, b, last);
    host.write(0, b, 1, &Value::array([key, cycle, right]))
        .unwrap();
    send(&mut stream, &mut host, &mut peer);
    let other = peer.read_raw(0, b, 1).unwrap();
    let key = other.get("0").unwrap();
    let cycle = other.get("1").unwrap();
    let right = other.get("2").unwrap();
    assert!(cycle.get("self").unwrap().same(&cycle));
    assert!(cycle.same(&first.get("4").unwrap()));
    assert!(right.get("left").unwrap().same(&first.get("3").unwrap()));
    assert!(right.same(&first.get("3").unwrap().get("0").unwrap()));
    assert!(raw(&peer, b).same(&first.get("5").unwrap()));
    let Value::Object(map) = first.get("1").unwrap() else {
        panic!("expected Map")
    };
    let Node::Map(pairs) = &*map.read() else {
        panic!("expected Map")
    };
    assert!(pairs[0].0.same(&key));
    assert!(pairs[0].1.same(&raw(&peer, b)));
    assert!(pairs[1].1.same(&key));
    let Value::Object(set) = first.get("2").unwrap() else {
        panic!("expected Set")
    };
    let Node::Set(items) = &*set.read() else {
        panic!("expected Set")
    };
    assert!(items[0].same(&key));
    assert!(items[1].same(&raw(&peer, b)));
}

#[test]
fn shared_collection_objects_remain_mutable_through_any_alias() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    let values: [Value; 4] = [
        Node::Map(vec![("key".into(), 1.into())]).into(),
        Node::Set(vec![1.into()]).into(),
        Node::Typed(TypedArray::F32(vec![0.0, 1.5])).into(),
        Node::Date(5.0).into(),
    ];
    for _ in 0..2 {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, Value::array(values.clone()));
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    let source = host.read(0, 0, 0).unwrap();
    for (i, replacement) in [
        Node::Map(vec![("key".into(), 2.into())]),
        Node::Set(vec![1.into(), 2.into()]),
        Node::Typed(TypedArray::F32(vec![3.0, 4.5])),
        Node::Date(6.0),
    ]
    .into_iter()
    .enumerate()
    {
        let Value::Object(o) = source.get(&i.to_string()).unwrap() else {
            panic!("object")
        };
        *o.write() = replacement;
    }
    send(&mut stream, &mut host, &mut peer);
    for i in ["0", "1", "2", "3"] {
        let a = raw(&peer, 0).get(i).unwrap();
        assert!(a.same(&raw(&peer, 1).get(i).unwrap()));
        assert!(a.deep_equal(&source.get(i).unwrap()));
    }
}

#[test]
fn equal_copies_become_aliases_and_split_again() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    for _ in 0..3 {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, hp(1));
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    assert!(!raw(&peer, 0).same(&raw(&peer, 1)));
    let shared = host.read(0, 0, 0).unwrap();
    for eid in [1, 2] {
        graph(&mut host, eid, shared.clone());
        send(&mut stream, &mut host, &mut peer);
        assert!(raw(&peer, 0).same(&raw(&peer, eid)));
    }
    let idle = send(&mut stream, &mut host, &mut peer);
    for eid in 0..3 {
        host.read(0, eid, 0).unwrap();
        assert_eq!(send(&mut stream, &mut host, &mut peer), idle);
    }
    graph(&mut host, 1, hp(1));
    send(&mut stream, &mut host, &mut peer);
    assert!(!raw(&peer, 0).same(&raw(&peer, 1)));
    host.read(0, 2, 0).unwrap().set("hp", 2.into()).unwrap();
    assert!(send(&mut stream, &mut host, &mut peer) > idle);
    assert_eq!(raw(&peer, 1).get("hp"), Some(1.into()));
    assert_eq!(raw(&peer, 0).get("hp"), Some(2.into()));
    assert_eq!(send(&mut stream, &mut host, &mut peer), idle);
}

#[test]
fn edited_holder_releases_an_object_then_others_continue_sharing() {
    let registry = graph_registry();
    for replacement in [
        Value::Null,
        Value::Undefined,
        Value::object([("other", true.into())]),
    ] {
        let mut host = world(&registry, 20);
        let shared = hp(1);
        for _ in 0..2 {
            let eid = spawn(&mut host, 0);
            graph(&mut host, eid, shared.clone());
        }
        spawn(&mut host, 0);
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        host.read(0, 0, 0).unwrap().set("hp", 2.into()).unwrap();
        graph(&mut host, 0, replacement.clone());
        send(&mut stream, &mut host, &mut peer);
        assert!(raw(&peer, 0).deep_equal(&replacement));
        assert_eq!(raw(&peer, 1).get("hp"), Some(2.into()));
        graph(&mut host, 2, shared.clone());
        host.read(0, 2, 0).unwrap().set("hp", 3.into()).unwrap();
        send(&mut stream, &mut host, &mut peer);
        assert_eq!(raw(&peer, 1).get("hp"), Some(3.into()));
        assert!(raw(&peer, 1).same(&raw(&peer, 2)));
        host.remove_component(0, 1).unwrap();
        host.remove_entity(2).unwrap();
        send(&mut stream, &mut host, &mut peer);
        host.read(0, 1, 0).unwrap().set("hp", 4.into()).unwrap();
        host.add_component(0, 1, &Value::Undefined, false).unwrap();
        send(&mut stream, &mut host, &mut peer);
        assert_eq!(raw(&peer, 2).get("hp"), Some(4.into()));
        assert!(raw(&peer, 1).same(&raw(&peer, 2)));
    }
}

#[test]
fn edit_at_one_end_of_chained_sharing() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    let [x, y, z] = [hp(1), hp(1), hp(1)];
    for value in [
        Value::object([("x", x.clone())]),
        Value::object([("x", x), ("y", y.clone())]),
        Value::object([("y", y), ("z", z.clone())]),
        Value::object([("z", z.clone())]),
    ] {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, value);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    for (eid, key, n) in [(0, "x", 2), (3, "z", 3), (0, "x", 4)] {
        let holder = host.read(0, eid, 0).unwrap();
        if n == 4 {
            holder.set(key, z.clone()).unwrap();
        }
        holder.get(key).unwrap().set("hp", n.into()).unwrap();
        send(&mut stream, &mut host, &mut peer);
        for i in 0..4 {
            assert!(raw(&peer, i).deep_equal(&raw(&host, i)));
        }
        for (left, right, key) in [(0, 1, "x"), (1, 2, "y"), (2, 3, "z")] {
            assert_eq!(
                raw(&peer, left)
                    .get(key)
                    .unwrap()
                    .same(&raw(&peer, right).get(key).unwrap()),
                raw(&host, left)
                    .get(key)
                    .unwrap()
                    .same(&raw(&host, right).get(key).unwrap())
            );
        }
    }
    assert!(
        raw(&peer, 0)
            .get("x")
            .unwrap()
            .same(&raw(&peer, 3).get("z").unwrap())
    );
}

#[test]
fn many_held_references_use_their_positions_inside_one_large_value() {
    let registry = graph_registry();
    let mut host = world(&registry, 100);
    let counter: Value = Node::Projected {
        source: hp(0),
        to_json: |source| {
            let Some(Value::Number(n)) = source.get("hp") else {
                panic!("counter")
            };
            source.set("hp", (n + 1.0).into())?;
            Ok("counted".into())
        },
    }
    .into();
    let parts = (0..40).map(hp).collect::<Vec<_>>();
    spawn(&mut host, 0);
    graph(
        &mut host,
        0,
        Value::array(std::iter::once(counter.clone()).chain(parts.clone())),
    );
    for _ in 0..40 {
        spawn(&mut host, 0);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    for (i, item) in parts.into_iter().rev().enumerate() {
        graph(&mut host, 1 + i as u32, Value::array([item]));
    }
    let Value::Object(counter) = counter else {
        panic!("counter")
    };
    let Node::Projected { source, .. } = &*counter.read() else {
        panic!("projection")
    };
    source.set("hp", 0.into()).unwrap();
    send(&mut stream, &mut host, &mut peer);
    let Some(Value::Number(calls)) = source.get("hp") else {
        panic!("counter")
    };
    assert!(calls < 5.0);
    for i in 1..=40 {
        let held = raw(&peer, i).get("0").unwrap();
        assert!(held.same(&raw(&peer, 0).get(&(41 - i).to_string()).unwrap()));
        assert_eq!(held.get("hp"), Some((40 - i).into()));
    }
}

#[test]
fn held_references_use_the_current_wire_column_after_layout_reordering() {
    let registry = registry([
        Schema::new("A")
            .field(Field::new("o", T::Object))
            .field(Field::new("p", T::Object)),
        Schema::new("B").field(Field::new("o", T::Object)),
    ]);
    let build = |first: &str| {
        let mut w = registry
            .create_world(
                20,
                WorldOptions {
                    components: Some(vec![first.into()]),
                    systems: None,
                },
            )
            .unwrap();
        spawn(&mut w, 0);
        add(&mut w, 1, 0);
        w
    };
    let mut host = build("A");
    graph(&mut host, 0, hp(1));
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    let mut other = build("B");
    other.write(1, 0, 0, &hp(5)).unwrap();
    host.load_binary(&other.serialize_binary().unwrap())
        .unwrap();
    assert_eq!(host.component_list(), &[1, 0]);
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(peer.component_list(), &[1, 0]);
    assert_eq!(raw(&peer, 0), Value::Undefined);
    let now = host.read(1, 0, 0).unwrap();
    graph(&mut host, 0, now);
    send(&mut stream, &mut host, &mut peer);
    assert!(raw(&peer, 0).same(&peer.read_raw(1, 0, 0).unwrap()));
    host.read(0, 0, 0).unwrap().set("hp", 6.into()).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(peer.read_raw(1, 0, 0).unwrap().get("hp"), Some(6.into()));
    assert_eq!(
        peer.serialize_binary().unwrap(),
        host.serialize_binary().unwrap()
    );
}

#[test]
fn skipped_delta_with_a_missing_held_reference_reports_the_right_error() {
    let registry = graph_registry();
    for change_layout in [false, true] {
        let mut host = world(&registry, 20);
        for _ in 0..2 {
            spawn(&mut host, 0);
        }
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        let value = hp(1);
        graph(&mut host, 0, value.clone());
        stream.serialize(&mut host).unwrap();
        graph(&mut host, 1, value);
        if change_layout {
            host.query(&[0]).unwrap();
        }
        let next = stream.serialize(&mut host).unwrap();
        let expected = if change_layout {
            "does not have; was one skipped?"
        } else {
            "does not follow a payload with whole lists; was one skipped?"
        };
        assert!(peer.apply_delta(&next).unwrap_err().contains(expected));
    }
}

#[test]
fn alias_into_a_large_graph_uses_the_number_after_projection() {
    let registry = graph_registry();
    let mut host = world(&registry, 1100);
    let parts = (0..1000).map(hp).collect::<Vec<_>>();
    let projection = Node::Projected {
        source: hp(0),
        to_json: |o| Ok(o.clone()),
    };
    spawn(&mut host, 0);
    graph(
        &mut host,
        0,
        Value::array(std::iter::once(projection.into()).chain(parts.clone())),
    );
    for _ in &parts {
        spawn(&mut host, 0);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    for (i, part) in parts.into_iter().rev().enumerate() {
        graph(&mut host, i as u32 + 1, part);
    }
    send(&mut stream, &mut host, &mut peer);
    for i in 1..=1000 {
        let item = raw(&peer, i);
        assert!(item.same(&raw(&peer, 0).get(&(1001 - i).to_string()).unwrap()));
        assert_eq!(item.get("hp"), Some((1000 - i).into()));
    }
}

#[test]
fn alias_forwarded_without_reading_the_first_holder() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    let original = hp(1);
    for _ in 0..2 {
        spawn(&mut host, 0);
    }
    graph(&mut host, 0, original.clone());
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    graph(&mut host, 1, original);
    host.read(0, 1, 0).unwrap().set("hp", 2.into()).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert!(raw(&peer, 0).same(&raw(&peer, 1)));
    assert_eq!(raw(&peer, 0).get("hp"), Some(2.into()));
}
