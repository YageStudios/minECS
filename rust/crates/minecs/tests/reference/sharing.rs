//! Snapshot identity across all modes and shared values across a stream reset.
//! See test/parity/{names,shared,loading,objects}.test.ts.
use super::*;
use serde_json::json;

const NAME: &str = "NmÜñí_座標";
const X: usize = 0;
const OBJECT: usize = 1;
const PARTS: usize = 2;
const LIST: usize = 3;

fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(
        Schema::new(NAME)
            .field(Field::new("x", FieldType::Number))
            .field(Field::new("o", FieldType::Object))
            .field(Field::new("parts", FieldType::Object))
            .field(
                Field::new("list", FieldType::Array(Box::new(FieldType::Number)))
                    .default_value(Value::array([1.into(), 2.into()])),
            ),
    )?;
    Ok(r)
}

#[test]
fn snapshots_preserve_map_keys_self_references_and_aliases_between_distinct_roots() -> Result<()> {
    let r = registry()?;
    let mut host = r.create_world(32, Default::default())?;
    host.query(&[0])?;
    let a = spawn(&mut host, 0)?;
    let b = spawn(&mut host, 0)?;
    host.set_number(0, a, X, 5.);
    let item = Value::object([("n", 1.into())]);
    let map = Object::new(Node::Map(vec![]));
    *map.write() = Node::Map(vec![
        (item.clone(), 1.into()),
        ("v".into(), item.clone()),
        ("me".into(), Value::Object(map.clone())),
    ]);
    let set = Value::from(Node::Set(vec![item.clone()]));
    let date = Value::from(Node::Date(5.));
    let array = Value::from(Node::Typed(TypedArray::F32(vec![0., 0.])));
    host.write(0, a, OBJECT, &Value::Object(map.clone()))?;
    host.write(0, b, OBJECT, &item)?;
    for eid in [a, b] {
        let parts = Value::object([
            ("m", Value::Object(map.clone())),
            ("s", set.clone()),
            ("t", array.clone()),
            ("d", date.clone()),
        ]);
        host.write(0, eid, PARTS, &parts)?;
    }
    let shared_list = host.read(0, a, LIST)?;
    host.write(0, b, LIST, &shared_list)?;
    for mode in MODES {
        let packet = host.serialize_world(mode)?;
        let mut copy = r.deserialize_world(&packet, Default::default())?;
        assert_eq!(copy.queries()[0].name, NAME);
        assert_eq!(copy.query(&[0])?, [a, b]);
        assert_eq!(copy.number(0, a, X), 5.);
        assert_eq!(host.serialize_binary()?, copy.serialize_binary()?);
        let object = copy.read(0, b, OBJECT)?;
        object.set("n", 2.into())?;
        assert_eq!(item.get("n"), Some(1.into()));
        let left = copy.read(0, a, PARTS)?;
        let right = copy.read(0, b, PARTS)?;
        assert_ne!(left, right);
        for key in ["m", "s", "t", "d"] {
            assert_eq!(left.get(key), right.get(key), "{mode:?}, {key}");
        }
        let Value::Object(cloned) = copy.read(0, a, OBJECT)? else {
            panic!("missing map")
        };
        let Node::Map(pairs) = &*cloned.read() else {
            panic!("lost map")
        };
        assert_eq!(pairs[0].0, object);
        assert_eq!(pairs[1].1, object);
        assert_eq!(pairs[2].1, Value::Object(cloned.clone()));
        assert_eq!(left.get("m"), Some(Value::Object(cloned.clone())));
        let Some(Value::Object(set)) = left.get("s") else {
            panic!("missing set")
        };
        let Node::Set(members) = &*set.read() else {
            panic!("lost set")
        };
        assert_eq!(members[0], object);
        left.get("t").unwrap().set("1", 1.5.into())?;
        assert_eq!(right.get("t").unwrap().get("1"), Some(1.5.into()));
        assert_eq!(array.get("1"), Some(0.into()));
        let Some(Value::Object(peer_date)) = left.get("d") else {
            panic!("missing date")
        };
        *peer_date.write() = Node::Date(6.);
        assert!(right.get("d").unwrap().deep_equal(&Node::Date(6.).into()));
        copy.read(0, a, LIST)?.set("2", 3.into())?;
        assert_eq!(copy.read(0, b, LIST)?.to_json(), json!([1, 2, 3]));
        assert_eq!(shared_list.to_json(), json!([1, 2]));
    }
    Ok(())
}

#[test]
fn text_snapshots_relink_nested_aliases_across_removed_component_slots() -> Result<()> {
    let r = registry()?;
    let mut host = r.create_world(20, Default::default())?;
    let a = spawn(&mut host, 0)?;
    let b = spawn(&mut host, 0)?;
    let gone = spawn(&mut host, 0)?;
    assert!(host.serialize_json()?.get("shared").is_none());
    let part = Value::object([("n", 1.into())]);
    let parent = Value::object([("hp", 1.into()), ("parts", Value::array([part.clone()]))]);
    host.write(0, a, OBJECT, &parent)?;
    host.write(0, a, PARTS, &Value::object([("again", parent.clone())]))?;
    host.write(0, b, OBJECT, &part)?;
    host.write(0, gone, OBJECT, &parent)?;
    host.remove_component(0, gone)?;
    let packet = Value::parse_json(&host.serialize_json()?.stringify()?)?;
    let mut copy = r.world()?;
    copy.load_json(&packet)?;
    assert_eq!(copy.serialize_binary()?, host.serialize_binary()?);
    copy.read(0, b, OBJECT)?.set("n", 2.into())?;
    let again = copy.read(0, a, PARTS)?.get("again").unwrap();
    assert_eq!(again, copy.read(0, a, OBJECT)?);
    assert_eq!(again, copy.read(0, gone, OBJECT)?);
    assert_eq!(
        again.get("parts").unwrap().get("0").unwrap().get("n"),
        Some(2.into())
    );
    assert_eq!(part.get("n"), Some(1.into()));
    copy.read(0, a, LIST)?.set("2", 3.into())?;
    assert_eq!(copy.read(0, b, LIST)?.to_json(), json!([1, 2]));
    Ok(())
}

#[test]
fn reset_discards_old_shared_holders_without_interrupting_a_second_stream() -> Result<()> {
    let r = registry()?;
    let mut host = r.create_world(32, Default::default())?;
    host.query(&[0])?;
    let a = spawn(&mut host, 0)?;
    let b = spawn(&mut host, 0)?;
    let hp = Value::object([("hp", 1.into())]);
    host.write(0, a, OBJECT, &hp)?;
    host.write(0, b, OBJECT, &hp)?;
    let mut reset = DeltaSerializer::new();
    let mut regular = DeltaSerializer::new();
    let mut live = r.deserialize_binary(regular.serialize_view(&mut host)?, Default::default())?;
    reset.serialize_view(&mut host)?;
    host.write(0, b, OBJECT, &hp.deep_clone())?;
    reset.reset();
    let mut restarted =
        r.deserialize_binary(reset.serialize_view(&mut host)?, Default::default())?;
    live.apply_delta(regular.serialize_view(&mut host)?)?;
    for peer in [&mut restarted, &mut live] {
        assert_ne!(peer.read(0, a, OBJECT)?, peer.read(0, b, OBJECT)?);
    }
    host.set_number(0, a, X, 6.);
    host.read(0, a, OBJECT)?.set("hp", 2.into())?;
    for (stream, peer) in [(&mut reset, &mut restarted), (&mut regular, &mut live)] {
        peer.apply_delta(stream.serialize_view(&mut host)?)?;
        assert_eq!(peer.number(0, a, X), 6.);
        assert_eq!(peer.read(0, a, OBJECT)?.get("hp"), Some(2.into()));
        assert_eq!(peer.read(0, b, OBJECT)?.get("hp"), Some(1.into()));
    }
    host.remove_component(0, a)?;
    for (stream, peer) in [(&mut reset, &mut restarted), (&mut regular, &mut live)] {
        peer.apply_delta(stream.serialize_view(&mut host)?)?;
        assert_eq!(peer.queries()[0].name, NAME);
        assert_eq!(peer.queries()[0].to_remove.dense, [a]);
        assert_eq!(peer.query(&[0])?, [b]);
    }
    Ok(())
}

#[test]
fn partial_json_rows_get_fresh_defaults_and_replace_dynamic_typed_values() -> Result<()> {
    let mut r = Registry::new();
    r.register(
        Schema::new("Defaults")
            .field(Field::new("n", FieldType::Number).default_value(7))
            .field(
                Field::new("v", FieldType::Fixed(Box::new(FieldType::Float32), 3))
                    .default_value(Value::array([1.into(), 2.into(), 3.into()])),
            )
            .field(
                Field::new("o", FieldType::Object).default_value(Value::object([("hp", 1.into())])),
            ),
    )?;
    r.register(
        Schema::new("Typed").field(
            Field::new("o", FieldType::Object)
                .default_value(Node::Typed(TypedArray::F32(vec![1., 2., 3.]))),
        ),
    )?;
    let mut host = r.create_world(32, Default::default())?;
    for _ in 0..3 {
        host.add_entity()?;
    }
    let mut data = host.serialize_json()?.try_to_json()?;
    data["entities"][0]["components"] = json!({"Defaults":{},"Typed":{"o":[9]}});
    data["entities"][1]["components"] = json!({"Defaults":{"n":2}});
    data["entities"][2]["components"] = json!({"Defaults":{"v":[9],"o":null}});
    let payload = SerializedWorld::Json(Value::from_json(&data));
    let mut a = r.deserialize_world(&payload, Default::default())?;
    let mut b = r.deserialize_world(&payload, Default::default())?;
    let item = a.read(0, 0, 2)?;
    assert_ne!(item, a.read(0, 1, 2)?);
    assert_ne!(item, b.read(0, 0, 2)?);
    item.set("hp", 10.into())?;
    assert_eq!(a.read(0, 1, 2)?.get("hp"), Some(1.into()));
    assert_eq!(b.read(0, 0, 2)?.get("hp"), Some(1.into()));
    assert_eq!(a.read(0, 2, 2)?, Value::Null);
    assert_eq!([0, 1, 2].map(|eid| a.number(0, eid, 0)), [7., 2., 7.]);
    assert_eq!([0, 1, 2].map(|i| a.element(0, 2, 1, i)), [9., 2., 3.]);
    assert_eq!(a.read(1, 0, 0)?.try_to_json()?, json!([9]));
    Ok(())
}

#[test]
fn json_omits_undefined_fields_and_skips_zeroed_residual_columns() -> Result<()> {
    let mut r = Registry::new();
    r.register(
        Schema::new("Mixed")
            .field(Field::new("flag", FieldType::Boolean))
            .field(Field::new("n", FieldType::Number))
            .field(Field::new(
                "v",
                FieldType::Fixed(Box::new(FieldType::Float32), 3),
            ))
            .field(Field::new("o", FieldType::Object)),
    )?;
    let mut host = r.create_world(20, Default::default())?;
    let id = host.add_entity()?;
    for flag in [true, false] {
        let input = Value::from_json(&json!({"flag":flag,"n":5,"v":[0,0,0]}));
        host.add_component(0, id, &input, true)?;
        let live = host
            .serialize_json()?
            .get("entities")
            .and_then(|v| v.get("0"))
            .and_then(|v| v.get("components"))
            .and_then(|v| v.get("Mixed"))
            .unwrap();
        // Stringifying here would erase the distinction between omitted and undefined.
        assert_eq!(live.get("flag"), Some(Value::Bool(flag)));
        assert_eq!(live.get("o"), None);
        assert_eq!(live.get("v").unwrap().get("2"), Some(0.into()));
        host.remove_component(0, id)?;
    }
    let packet = host.serialize_json()?;
    let residual = packet.get("residual").unwrap();
    assert_eq!(
        residual.try_to_json()?,
        json!([{"entityId":0,"components":{"Mixed":{"n":5}}}])
    );
    let mut peer = r.world()?;
    peer.load_json(&packet)?;
    assert_eq!(host.serialize_binary()?, peer.serialize_binary()?);
    Ok(())
}

#[test]
fn projections_stay_live_in_memory_and_share_their_wire_result() -> Result<()> {
    let r = registry()?;
    let mut host = r.create_world(20, Default::default())?;
    let a = spawn(&mut host, 0)?;
    let b = spawn(&mut host, 0)?;
    let state = Value::object([("hp", 3.into()), ("armor", 7.into()), ("calls", 0.into())]);
    let unit = Value::from(Node::Projected {
        source: state.clone(),
        to_json: |source| {
            let calls = source.get("calls").unwrap().to_number()?;
            source.set("calls", (calls + 1.).into())?;
            Ok(Value::object([("hp", source.get("hp").unwrap())]))
        },
    });
    host.write(0, a, OBJECT, &unit)?;
    host.write(0, b, OBJECT, &unit)?;
    let snapshot = host.serialize_world(SerialMode::Json)?;
    let mut copy = r.deserialize_world(&snapshot, Default::default())?;
    let first = copy.read(0, a, OBJECT)?;
    assert_ne!(first, unit);
    assert_eq!(first, copy.read(0, b, OBJECT)?);
    let Value::Object(object) = &first else {
        panic!("missing cloned object")
    };
    let Node::Projected { source, .. } = &*object.read() else {
        panic!("lost projection")
    };
    assert_ne!(*source, state);
    assert_eq!(source.get("armor"), Some(7.into()));
    assert_eq!(source.get("calls"), Some(0.into()));
    source.set("hp", 5.into())?;
    assert_eq!(first.stringify()?, r#"{"hp":5}"#);
    assert_eq!(source.get("calls"), Some(1.into()));
    assert_eq!(state.get("calls"), Some(0.into()));
    for mode in [SerialMode::Binary, SerialMode::Base64] {
        let mut peer = r.deserialize_world(&host.serialize_world(mode)?, Default::default())?;
        let left = peer.read(0, a, OBJECT)?;
        let right = peer.read(0, b, OBJECT)?;
        assert_eq!(left, right);
        assert_eq!(left.get("hp"), Some(3.into()));
        assert!(left.get("armor").is_none());
    }
    Ok(())
}
