//! Membership, resend, relay and failure recovery from test/parity/delta.test.ts.
use super::*;
use minecs::{Node, SerialMode};

fn mixed() -> Registry {
    registry([
        Schema::new("Body")
            .field(Field::new("x", T::Number))
            .field(Field::new("y", T::Number).default_value(7))
            .field(Field::new("v", T::Fixed(Box::new(T::Float32), 3)))
            .field(Field::new("name", T::String))
            .field(Field::new("data", T::Object)),
        Schema::new("Tag"),
    ])
}

fn body(host: &mut World, n: u32) -> u32 {
    let id = spawn(host, 0);
    host.set_number(0, id, 0, n as f64);
    host.set_element(0, id, 2, 1, n as f64);
    host.write(0, id, 3, &Value::from(format!("p{n}"))).unwrap();
    host.write(0, id, 4, &Value::object([("n", n.into())]))
        .unwrap();
    id
}

fn assert_state(a: &World, b: &World) {
    assert_eq!(a.size(), b.size());
    assert_eq!(a.entity_cursor(), b.entity_cursor());
    assert_eq!(a.entities(), b.entities());
    assert_eq!(a.removed(), b.removed());
    for eid in 0..a.entity_cursor() {
        assert_eq!(a.has_component(0, eid), b.has_component(0, eid));
        assert_eq!(a.has_component(1, eid), b.has_component(1, eid));
        for i in 0..5 {
            let x = a.read_raw(0, eid, i).unwrap();
            let y = b.read_raw(0, eid, i).unwrap();
            assert!(
                x.deep_equal(&y),
                "field {i} of entity {eid}: {x:?} vs {y:?}"
            );
        }
    }
}

#[test]
fn removing_disabling_and_readding_in_one_or_many_frames_preserves_residuals() {
    let registry = mixed();
    let mut host = world(&registry, 64);
    host.query(&[0]).unwrap();
    host.query(&[1]).unwrap();
    for eid in 0..5 {
        body(&mut host, 3 + eid);
        add(&mut host, 1, eid);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    host.remove_component(0, 0).unwrap();
    host.remove_component(1, 1).unwrap();
    host.disable_component(0, 2).unwrap();
    host.remove_entity(3).unwrap();
    host.remove_component(0, 4).unwrap();
    host.add_component(0, 4, &Value::Undefined, false).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_state(&host, &peer);
    assert_eq!(peer.query(&[0]).unwrap(), host.query(&[0]).unwrap());
    assert!(peer.query_has(&[0], 2));
    assert!(!peer.has_component(0, 2));
    assert_eq!(peer.number(0, 4, 0), 7.0);

    host.set_number(0, 0, 0, 21.0);
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(peer.number(0, 0, 0), 21.0);
    host.add_component(0, 0, &Value::Undefined, false).unwrap();
    host.add_component(0, 2, &Value::object([("y", 11.into())]), true)
        .unwrap();
    for n in [7, 8] {
        host.remove_component(0, 4).unwrap();
        host.add_component(
            0,
            4,
            &Value::object([("x", 7.into()), ("y", n.into())]),
            true,
        )
        .unwrap();
        send(&mut stream, &mut host, &mut peer);
        assert_state(&host, &peer);
    }
    assert_eq!(peer.number(0, 0, 0), 21.0);
    assert_eq!(peer.element(0, 0, 2, 1), 3.0);
    assert_eq!(peer.number(0, 2, 1), 11.0);
    assert_eq!(peer.number(0, 2, 0), 0.0);
}

#[test]
fn recycled_ids_drop_all_old_mask_generations_even_when_values_match() {
    let registry = registry((0..95).map(|i| Schema::new(format!("T{i:02}"))));
    let mut host = world(&registry, 64);
    let eid = host.add_entity().unwrap();
    for i in 0..95 {
        add(&mut host, i, eid);
    }
    host.query(&[94, 1, 31, 62]).unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    assert_eq!(peer.entity_masks().len(), 4);
    for i in (1..95).step_by(2) {
        host.remove_component(i, eid).unwrap();
    }
    send(&mut stream, &mut host, &mut peer);
    for i in 0..95 {
        assert_eq!(peer.has_component(i, eid), i % 2 == 0);
    }
    for send_before_reuse in [false, true] {
        let filler = host.add_entity().unwrap();
        host.remove_entity(filler).unwrap();
        host.remove_entity(eid).unwrap();
        if send_before_reuse {
            send(&mut stream, &mut host, &mut peer);
            assert!(!peer.entity_exists(eid));
        }
        assert_eq!(host.add_entity().unwrap(), eid);
        add(&mut host, 1, eid);
        send(&mut stream, &mut host, &mut peer);
        for i in 0..95 {
            assert_eq!(peer.has_component(i, eid), i == 1);
        }
        assert_eq!(host.entities(), peer.entities());
    }
}

#[test]
fn different_send_rates_resets_and_new_consumers_preserve_pending_changes() {
    let registry = mixed();
    let mut host = world(&registry, 8);
    for i in 0..3 {
        body(&mut host, i);
    }
    let (mut fast, mut first) = baseline(&registry, &mut host);
    host.set_number(0, 0, 0, 60.0);
    host.remove_component(0, 0).unwrap();
    let (mut slow, mut second) = baseline(&registry, &mut host);
    send(&mut fast, &mut host, &mut first);
    assert_state(&host, &first);
    assert_state(&host, &second);
    for frame in 0..50 {
        for eid in 0..3 {
            host.set_number(0, eid, 0, (frame + eid) as f64);
            host.write(0, eid, 4, &Value::object([("frame", frame.into())]))
                .unwrap();
        }
        if frame == 5 {
            host.remove_entity(1).unwrap();
        }
        if frame == 7 {
            body(&mut host, 99);
        }
        if frame == 17 {
            fast.reset();
            let full = fast.serialize(&mut host).unwrap();
            assert_eq!(full[2], 0);
            first.load_binary(&full).unwrap();
        }
        send(&mut fast, &mut host, &mut first);
        assert_state(&host, &first);
        if frame % 5 == 4 {
            send(&mut slow, &mut host, &mut second);
            assert_state(&host, &second);
        }
    }
}

#[test]
fn delta_relay_forwards_mask_numeric_array_object_and_shared_edits() {
    let registry = mixed();
    let mut host = world(&registry, 64);
    body(&mut host, 1);
    body(&mut host, 2);
    let (mut stream, mut relay) = baseline(&registry, &mut host);
    let (mut downstream, mut peer) = baseline(&registry, &mut relay);
    for frame in 0..6 {
        match frame {
            0 => {
                host.set_element(0, 0, 2, 2, 9.0);
                host.set_number(0, 1, 0, 5.0);
                add(&mut host, 1, 0);
            }
            1 => {
                let v = host.read(0, 0, 4).unwrap();
                host.write(0, 1, 4, &v).unwrap();
            }
            2 => host.read(0, 1, 4).unwrap().set("n", 7.into()).unwrap(),
            3 => host.remove_component(0, 0).unwrap(),
            4 => {
                body(&mut host, 8);
            }
            _ => host.remove_entity(1).unwrap(),
        }
        send(&mut stream, &mut host, &mut relay);
        send(&mut downstream, &mut relay, &mut peer);
        assert_state(&host, &relay);
        assert_state(&host, &peer);
        if frame >= 1 {
            assert!(
                peer.read_raw(0, 0, 4)
                    .unwrap()
                    .same(&peer.read_raw(0, 1, 4).unwrap())
            );
        }
    }
}

#[test]
fn loading_over_a_source_replicates_clears_and_capacity_changes() {
    let registry = mixed();
    for mode in [SerialMode::Binary, SerialMode::Json, SerialMode::Base64] {
        let mut host = world(&registry, 64);
        for i in 0..40 {
            body(&mut host, i);
        }
        let original = host.serialize_world(mode).unwrap();
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        send(&mut stream, &mut host, &mut peer);
        let mut small = world(&registry, 8);
        small.add_entity().unwrap();
        host.deserialize_world(&small.serialize_world(mode).unwrap())
            .unwrap();
        send(&mut stream, &mut host, &mut peer);
        assert_state(&host, &peer);
        assert_eq!(peer.size(), 8);
        assert_eq!(peer.number(0, 39, 0), 0.0);
        assert_eq!(peer.read_raw(0, 39, 4).unwrap(), Value::Undefined);
        host.deserialize_world(&original).unwrap();
        send(&mut stream, &mut host, &mut peer);
        assert_state(&host, &peer);
        assert_eq!(peer.number(0, 39, 0), 39.0);
    }
}

#[test]
fn changes_that_return_to_the_previous_value_are_forced_for_a_snapshot_joiner() {
    let registry = mixed();
    let mut host = world(&registry, 10);
    for eid in 0..3 {
        body(&mut host, eid);
    }
    let shared = host.read(0, 0, 4).unwrap();
    host.write(0, 1, 4, &Value::array([shared])).unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    host.set_number(0, 0, 0, 4.0);
    host.set_element(0, 1, 2, 1, 5.0);
    host.write(0, 1, 3, &Value::Undefined).unwrap();
    host.read(0, 0, 4).unwrap().set("n", 22.into()).unwrap();
    host.remove_component(0, 2).unwrap();
    let mut scratch = Vec::new();
    let bytes = host.serialize_world_view(&mut scratch).unwrap();
    let mut joiner = registry
        .deserialize_binary(bytes, WorldOptions::default())
        .unwrap();
    host.set_number(0, 0, 0, 0.0);
    host.set_element(0, 1, 2, 1, 1.0);
    host.write(0, 1, 3, &"p1".into()).unwrap();
    host.read(0, 0, 4).unwrap().set("n", 0.into()).unwrap();
    host.add_component(0, 2, &Value::Undefined, false).unwrap();
    let patch = stream.serialize(&mut host).unwrap();
    assert_eq!(patch[2], 1);
    for target in [&mut peer, &mut joiner] {
        target.apply_delta(&patch).unwrap();
        assert_state(&host, target);
        assert!(
            target
                .read_raw(0, 1, 4)
                .unwrap()
                .get("0")
                .unwrap()
                .same(&target.read_raw(0, 0, 4).unwrap())
        );
    }
}

#[test]
fn snapshot_between_loads_and_overflowing_pending_ids_for_slow_consumer() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    for _ in 0..10 {
        spawn(&mut host, 0);
    }
    let before = host.serialize_binary().unwrap();
    let (mut slow, _) = baseline(&registry, &mut host);
    let mut update = world(&registry, 20);
    spawn(&mut update, 0);
    graph(&mut update, 0, Value::object([("hp", 5.into())]));
    host.load_binary(&update.serialize_binary().unwrap())
        .unwrap();
    let mut peer = registry
        .deserialize_binary(&host.serialize_binary().unwrap(), WorldOptions::default())
        .unwrap();
    host.load_binary(&before).unwrap();
    send(&mut slow, &mut host, &mut peer);
    assert_eq!(peer.serialize_binary().unwrap(), before);
    let (mut fast, mut second) = baseline(&registry, &mut host);
    for n in 0..5 {
        for i in 0..10 {
            graph(&mut host, i, Value::object([("n", n.into())]));
        }
        send(&mut fast, &mut host, &mut second);
    }
    peer.load_binary(&host.serialize_binary().unwrap()).unwrap();
    for eid in 0..10 {
        graph(&mut host, eid, Value::Undefined);
    }
    send(&mut slow, &mut host, &mut peer);
    assert_eq!(peer.serialize_binary().unwrap(), before);
}

#[test]
fn hundreds_of_changes_in_one_frame() {
    let registry = mixed();
    let mut host = world(&registry, 1000);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    for i in 0..500 {
        body(&mut host, i);
    }
    send(&mut stream, &mut host, &mut peer);
    for i in 0..500 {
        host.set_number(0, i, 0, (1000 + i).into());
        if i % 2 == 1 {
            add(&mut host, 1, i);
        }
    }
    send(&mut stream, &mut host, &mut peer);
    assert_state(&host, &peer);
}

fn projection(fail: &Value) -> Value {
    Node::Projected {
        source: fail.clone(),
        to_json: |state| {
            if state.get("fail") == Some(true.into()) {
                Err("not now".into())
            } else {
                Ok(Value::object([("ok", 1.into())]))
            }
        },
    }
    .into()
}

#[test]
fn a_failed_first_packet_retries_as_full_and_a_failed_patch_retries_with_whole_lists() {
    let registry = mixed();
    let mut host = world(&registry, 16);
    for i in 0..4 {
        body(&mut host, i);
    }
    let fail = Value::object([("fail", true.into())]);
    host.write(0, 1, 4, &projection(&fail)).unwrap();
    let mut stream = DeltaSerializer::new();
    assert_eq!(stream.serialize(&mut host).unwrap_err(), "not now");
    fail.set("fail", false.into()).unwrap();
    let full = stream.serialize(&mut host).unwrap();
    assert_eq!(full[2], 0);
    let mut peer = registry
        .deserialize_binary(&full, WorldOptions::default())
        .unwrap();
    assert_eq!(peer.read_raw(0, 1, 4).unwrap().get("ok"), Some(1.into()));
    send(&mut stream, &mut host, &mut peer);
    host.set_number(0, 0, 0, 6.0);
    host.set_element(0, 1, 2, 1, 3.0);
    host.write(0, 0, 4, &"changed".into()).unwrap();
    fail.set("fail", true.into()).unwrap();
    host.read(0, 1, 4).unwrap();
    add(&mut host, 1, 2);
    host.remove_entity(3).unwrap();
    assert_eq!(stream.serialize(&mut host).unwrap_err(), "not now");
    host.set_number(0, 0, 0, 0.0);
    host.set_element(0, 1, 2, 1, 0.0);
    host.write(0, 0, 4, &Value::Undefined).unwrap();
    fail.set("fail", false.into()).unwrap();
    let next = stream.serialize(&mut host).unwrap();
    assert_eq!(&next[2..5], &[1, 2, 2]);
    peer.apply_delta(&next).unwrap();
    assert_eq!(peer.read_raw(0, 0, 4).unwrap(), Value::Undefined);
    assert_eq!(peer.element(0, 1, 2, 1), 0.0);
    assert!(peer.has_component(1, 2));
    assert!(!peer.entity_exists(3));
    let idle = send(&mut stream, &mut host, &mut peer);
    host.set_number(0, 0, 0, 1.0);
    assert!(send(&mut stream, &mut host, &mut peer) - idle < 30);
}

#[test]
fn error_when_following_a_shared_object_still_retries_every_untouched_alias() {
    let registry = graph_registry();
    let mut host = world(&registry, 20);
    let shared = Value::object([("n", 1.into())]);
    let fail = Value::object([("fail", false.into())]);
    for value in [
        shared.clone(),
        shared.clone(),
        Value::array([shared, projection(&fail)]),
    ] {
        let eid = spawn(&mut host, 0);
        graph(&mut host, eid, value);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    host.read(0, 0, 0).unwrap().set("n", 2.into()).unwrap();
    fail.set("fail", true.into()).unwrap();
    assert_eq!(stream.serialize(&mut host).unwrap_err(), "not now");
    fail.set("fail", false.into()).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert!(raw(&peer, 0).same(&raw(&peer, 1)));
    assert!(raw(&peer, 0).same(&raw(&peer, 2).get("0").unwrap()));
    assert_eq!(raw(&peer, 0).get("n"), Some(2.into()));
}

#[test]
fn dynamic_deltas_preserve_order_and_distinguish_absence_undefined_and_both_zeros() {
    let registry = mixed();
    let mut host = world(&registry, 10);
    body(&mut host, 0);
    let mut stream = DeltaSerializer::new();
    let mut peer = registry
        .deserialize_binary(
            stream.serialize_view(&mut host).unwrap(),
            Default::default(),
        )
        .unwrap();
    send(&mut stream, &mut host, &mut peer);
    let idle = send(&mut stream, &mut host, &mut peer);
    let collections = |keys: [&str; 2]| {
        Value::object([
            (
                "m",
                Node::Map(keys.into_iter().map(|k| (k.into(), 1.into())).collect()).into(),
            ),
            (
                "s",
                Node::Set(keys.into_iter().map(Value::from).collect()).into(),
            ),
        ])
    };
    for (field, value) in [
        (4, Value::object([("a", 0.into()), ("b", 1.into())])),
        (4, Value::object([("a", (-0.0).into()), ("b", 1.into())])),
        (4, Value::object([("b", 1.into()), ("a", 0.into())])),
        (4, Value::object([("a", 0.into()), ("b", 1.into())])),
        (4, Value::object([("a", 0.into()), ("b", Value::Undefined)])),
        (4, Value::object([("a", 0.into())])),
        (4, Value::Undefined),
        (3, Value::Undefined),
        (3, "日本語 🎮".into()),
        (3, "a".repeat(300).into()),
        (4, Value::array([0.into(), 2.into()])),
        (4, Value::array([(-0.0).into(), 2.into()])),
        (4, collections(["a", "b"])),
        (4, collections(["b", "a"])),
    ] {
        host.write(0, 0, field, &value).unwrap();
        assert!(send(&mut stream, &mut host, &mut peer) > idle);
        let result = peer.read_raw(0, 0, field).unwrap();
        assert!(result.deep_equal(&value));
        if matches!(value, Value::Object(_)) {
            assert!(!result.same(&value));
        }
        // Compare full bytes of a separate serializer-free reference. A full
        // snapshot of the live source here would change forced resend behavior.
        let mut expected = world(&registry, 10);
        body(&mut expected, 0);
        for i in [3, 4] {
            expected
                .write(0, 0, i, &host.read_raw(0, 0, i).unwrap())
                .unwrap();
        }
        assert_eq!(
            peer.serialize_binary().unwrap(),
            expected.serialize_binary().unwrap()
        );
        assert_eq!(send(&mut stream, &mut host, &mut peer), idle);
    }
    host.write(0, 0, 1, &Value::Null).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(peer.number(0, 0, 1), 0.);
    host.write(0, 0, 1, &Value::Undefined).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert!(peer.number(0, 0, 1).is_nan());
}

#[test]
fn in_place_nested_edits_and_array_appends_are_independent_on_the_replica() {
    let registry = graph_registry();
    let mut host = world(&registry, 10);
    spawn(&mut host, 0);
    graph(
        &mut host,
        0,
        Value::from_json(&serde_json::json!({"deep":[{"n":1}]})),
    );
    host.write(0, 0, 1, &Value::array([1.into()])).unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    host.read(0, 0, 0)
        .unwrap()
        .get("deep")
        .unwrap()
        .get("0")
        .unwrap()
        .set("n", 2.into())
        .unwrap();
    host.read(0, 0, 1).unwrap().set("1", 5.into()).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(
        raw(&peer, 0).to_json(),
        serde_json::json!({"deep":[{"n":2}]})
    );
    assert_eq!(
        peer.read_raw(0, 0, 1).unwrap().to_json(),
        serde_json::json!([1, 5])
    );
    assert!(!raw(&host, 0).same(&raw(&peer, 0)));
}

#[test]
fn first_delta_compares_each_dirty_column_to_the_baseline() {
    let registry = mixed();
    let mut host = world(&registry, 10);
    body(&mut host, 42);
    add(&mut host, 1, 0);
    let mut stream = DeltaSerializer::new();
    let full = stream.serialize(&mut host).unwrap();
    let mut peer = registry
        .deserialize_binary(&full, Default::default())
        .unwrap();
    host.set_number(0, 0, 0, 42.);
    host.read(0, 0, 2).unwrap();
    host.write(0, 0, 3, &"p42".into()).unwrap();
    host.read(0, 0, 4).unwrap();
    let first = stream.serialize(&mut host).unwrap();
    assert!(first.len() < full.len());
    // No mask changes, shape definitions or body columns.
    assert_eq!(
        &first[first.len() - 12..],
        &[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    peer.apply_delta(&first).unwrap();
    assert_state(&host, &peer);
}
