//! Same operations as ../wire_golden.mjs, including reads which mark object slots.
use super::*;
use minecs::{Node, SerialMode, TypedArray};

const FLAG: usize = 0;
const SMALL: usize = 1;
const X: usize = 2;
const V: usize = 3;
const TITLE: usize = 4;
const GRAPH: usize = 5;

pub(super) fn data_registry() -> Registry {
    registry([
        Schema::new("地球🚀"),
        Schema::new("Data")
            .field(Field::new("title", T::String))
            .field(Field::new("graph", T::Object))
            .field(Field::new("flag", T::Boolean))
            .field(Field::new("small", T::Int16))
            .field(Field::new("x", T::Number))
            .field(Field::new("v", T::Fixed(Box::new(T::Float32), 3))),
    ])
}

fn compare_delta(name: &str, stream: &mut DeltaSerializer, host: &mut World, replica: &mut World) {
    let actual = stream.serialize_view(host).unwrap();
    assert_golden(name, actual);
    replica.apply_delta(&golden(name)).unwrap();
}

#[test]
fn typescript_reference_matches_every_snapshot_and_delta_byte() {
    let registry = data_registry();
    let mut host = world(&registry, 128);
    assert_golden("empty", &host.serialize_binary().unwrap());
    host.query(&[1, 0]).unwrap();
    for _ in 0..4 {
        let eid = spawn(&mut host, 0);
        add(&mut host, 1, eid);
    }
    let title = Value::from("ß\0Ā🚀");
    host.write(0, 0, TITLE, &title).unwrap();
    host.set_number(0, 0, X, -0.0);
    host.write(
        0,
        0,
        V,
        &Value::array([0.into(), 0.1.into(), f64::NEG_INFINITY.into()]),
    )
    .unwrap();
    host.set_number(0, 0, SMALL, -32000.0);
    host.write(0, 0, FLAG, &true.into()).unwrap();
    let node = Value::object([("value", 7.into())]);
    let tail = Value::array([
        node.clone(),
        Value::Hole,
        Value::Undefined,
        Value::Null,
        (-0.0).into(),
        Value::BigInt("8".into()),
    ]);
    host.write(
        0,
        0,
        GRAPH,
        &Value::object([("node", node.clone()), ("tail", tail)]),
    )
    .unwrap();
    let typed = Node::Typed(TypedArray::U32(vec![u32::MAX, 31]));
    host.write(0, 1, GRAPH, &Value::array([node.clone(), typed.into()]))
        .unwrap();
    let things = Node::Map(vec![(
        node.clone(),
        Node::Set(vec![1.into(), 2.into()]).into(),
    )]);
    host.write(
        0,
        2,
        GRAPH,
        &Value::object([
            ("date", Node::Date(123456.0).into()),
            ("things", things.into()),
        ]),
    )
    .unwrap();
    let cycle: Value = Node::Object(Vec::new()).into();
    cycle.set("self", cycle.clone()).unwrap();
    host.write(0, 3, GRAPH, &cycle).unwrap();
    let mut stream = DeltaSerializer::new();
    assert_golden("baseline", &stream.serialize(&mut host).unwrap());
    let mut replica = registry
        .deserialize_binary(&golden("baseline"), WorldOptions::default())
        .unwrap();
    assert_golden("baseline", &replica.serialize_binary().unwrap());
    compare_delta("whole_lists", &mut stream, &mut host, &mut replica);
    compare_delta("idle", &mut stream, &mut host, &mut replica);

    host.step().unwrap();
    host.write(0, 3, GRAPH, &Value::object([("same", node.clone())]))
        .unwrap();
    host.set_element(0, 0, V, 1, 0.0);
    host.set_number(0, 0, X, f64::NAN);
    host.disable_component(1, 2).unwrap();
    host.remove_entity(1).unwrap();
    compare_delta("held_and_removed", &mut stream, &mut host, &mut replica);
    let shared = replica.read_raw(0, 3, GRAPH).unwrap().get("same").unwrap();
    assert!(shared.same(&replica.read_raw(0, 0, GRAPH).unwrap().get("node").unwrap()));
    assert!(!shared.same(&node));

    host.step().unwrap();
    host.query(&[1, 0]).unwrap();
    host.read(0, 0, GRAPH)
        .unwrap()
        .get("node")
        .unwrap()
        .set("value", 11.into())
        .unwrap();
    host.write(0, 0, V, &Value::array([1.into(), 2.into(), 3.into()]))
        .unwrap();
    host.set_number(0, 2, X, 9.0);
    host.set_number(0, 1, X, 7.0);
    compare_delta("shared_and_reordered", &mut stream, &mut host, &mut replica);
    host.set_number(0, 0, X, 1.0);
    host.write(0, 0, TITLE, &"temp".into()).unwrap();
    assert_golden("snapshot", &host.serialize_binary().unwrap());
    host.set_number(0, 0, X, f64::NAN);
    host.write(0, 0, TITLE, &title).unwrap();
    compare_delta("forced_resend", &mut stream, &mut host, &mut replica);
    host.query(&[0]).unwrap();
    compare_delta("new_query", &mut stream, &mut host, &mut replica);
    stream.reset();
    assert_golden("reset", &stream.serialize(&mut host).unwrap());
    assert_golden("reset", &replica.serialize_binary().unwrap());
    compare_delta("after_reset", &mut stream, &mut host, &mut replica);
}

#[test]
fn narrow_and_wide_index_boundaries_and_unicode_component_names() {
    let registry = data_registry();
    for size in [65535, 65536] {
        let options = WorldOptions {
            components: Some(vec!["地球🚀".into()]),
            systems: None,
        };
        let mut sender = registry.create_world(size, options.clone()).unwrap();
        spawn(&mut sender, 1);
        let bytes = sender.serialize_binary().unwrap();
        assert_eq!(bytes[3], if size == 65536 { 4 } else { 2 });
        if size == 65536 {
            assert_golden("wide", &bytes);
        }
        let mut copy = registry.deserialize_binary(&bytes, options).unwrap();
        assert_eq!(copy.size(), size);
        assert_eq!(copy.serialize_binary().unwrap(), bytes);
    }
}

#[test]
fn empty_cached_shape_list_aliases_the_next_visited_shape() {
    let registry = data_registry();
    let mut host = world(&registry, 3);
    for _ in 0..3 {
        host.add_entity().unwrap();
    }
    host.write(0, 2, GRAPH, &Value::object([("name", "X".into())]))
        .unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    host.write(0, 0, GRAPH, &Value::object([("k", 1.into())]))
        .unwrap();
    host.write(0, 1, GRAPH, &Node::Map(vec![(1.into(), 2.into())]).into())
        .unwrap();
    host.read(0, 2, GRAPH).unwrap();
    compare_delta("shape_alias", &mut stream, &mut host, &mut peer);
}

#[test]
fn failed_validation_marks_nothing_but_partial_copy_failure_marks_every_field() {
    let registry = data_registry();
    let mut host = world(&registry, 8);
    host.add_entity().unwrap();
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    let invalid = Value::object([("x", "bad".into())]);
    assert!(host.add_component(0, 0, &invalid, true).is_err());
    host.serialize_binary().unwrap();
    compare_delta("invalid_before_snapshot", &mut stream, &mut host, &mut peer);
    let partial = Value::object([
        ("x", 9.into()),
        ("v", Value::array([1.into(), 2.into(), 3.into(), 4.into()])),
    ]);
    assert!(host.add_component(0, 0, &partial, true).is_err());
    host.serialize_binary().unwrap();
    compare_delta("partial_before_snapshot", &mut stream, &mut host, &mut peer);
    assert_eq!(peer.number(0, 0, X), 9.0);
    assert!(!peer.has_component(0, 0));
}

#[test]
fn sequence_can_cross_the_32_bit_boundary() {
    // Same reframing as wire_golden.mjs, verified by TypeScript applyDelta.
    let registry = data_registry();
    let mut peer = registry
        .deserialize_binary(&golden("baseline"), Default::default())
        .unwrap();
    for (name, sequence) in [
        ("whole_lists", [255, 255, 255, 255, 15]),
        ("idle", [128, 128, 128, 128, 16]),
    ] {
        let mut bytes = golden(name);
        bytes.splice(4..5, sequence);
        peer.apply_delta(&bytes).unwrap();
    }
    assert_golden("baseline", &peer.serialize_binary().unwrap());
}

#[test]
fn json_omits_the_trailing_mask_row_that_binary_preserves() {
    // Same registration boundary probe as wire_golden.mjs. JSON drops the
    // empty trailing generation, so a later lazy registration can alias bit 1.
    let registry = registry((0..63).map(|i| Schema::new(format!("Tag{i:02}"))));
    for count in [31, 62] {
        let options = WorldOptions {
            components: Some((0..count).map(|i| format!("Tag{i:02}")).collect()),
            systems: Some(Vec::new()),
        };
        let mut host = registry.create_world(4, options.clone()).unwrap();
        for _ in 0..3 {
            spawn(&mut host, count - 31);
        }
        for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
            let packet = host.serialize_world(mode).unwrap();
            let mut peer = registry
                .deserialize_world(&packet, options.clone())
                .unwrap();
            let json = mode == SerialMode::Json;
            assert_eq!(peer.entity_masks().len(), count / 31 + usize::from(!json));
            assert!(!peer.has_component(count, 0));
            add(&mut peer, count, 2);
            assert_eq!(
                peer.component_layout(count),
                (count / 31 - usize::from(json), 1)
            );
            assert_eq!(peer.has_component(count, 0), json);
        }
    }
}
