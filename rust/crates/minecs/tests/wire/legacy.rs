use super::*;
use minecs::{Node, payload_size};

// Base64 payloads from test/parity/legacy.test.ts, emitted by 0.2.4.
const FULL: &str = "AAUAAgAEAAAAAQAEAAMAAQACAAUAMgAAABAAAAAMAAQABkxnRGF0YQAAAAAAAAABAAVMZ1BvcwAAAAAAAAACAAVMZ1RhZwAAAAAAAAAEAAVMZ1ZlYwAAAAAAAAAIAAEAC0xnUG9zfExnVGFnAAMAAAACAAQAAQACAAtMZ1Bvc3xMZ1RhZwABAAAAAEAYAAAAAAAAAAEAAAAAAAAAAAABAAtMZ1Bvc3xMZ1RhZwAAAOEAAAAAAAEAAAADAAAAAAAAAAAAAQAAAAEAAAADAAVo6WxsbwACAAAAAQAAAAMAAAMAAAABAAAAAwAAAgBAEAAAAAAAAABAFAAAAAAAAAAEAAAABAAAAAA/4AAAAAAAAAAAAAE/+AAAAAAAAAAAAARAEgAAAAAAAAAAAANADAAAAAAAAAAFAAAABAAAAABAHAAAAAAAAAAAAAFAHAAAAAAAAAAAAARAHAAAAAAAAAAAAANAHAAAAAAAAAAGAAAAAgAAAAAAAAAEAAcAAAABAAAAAQMAP4AAAAFAAAAAAkBAAAAAAAAweyIzIjp7IkxnRGF0YSI6eyJvIjp7ImEiOlsxLHsiYiI6Mn1dLCJtIjoieCJ9fX19";
const DELTA: &str = "AAUBAgAFAAAAAQAEAAMABQABAAIABgAyAAAAEAAAAA0ABAAGTGdEYXRhAAAAAAAAAAEABUxnUG9zAAAAAAAAAAIABUxnVGFnAAAAAAAAAAQABUxnVmVjAAAAAAAAAAgAAQALTGdQb3N8TGdUYWcAAwAAAAIABAABAAIAC0xnUG9zfExnVGFnAAEAAAAAQBgAAAAAAAAAAQAAAAAAAAAAAAEAC0xnUG9zfExnVGFnAAAAOwABAAAAAQAAAAMAA2J5ZQAEAAAAAQAAAABAWMAAAAAAAAAGAAAAAQAAAAUABwAAAAEAAAABAQHBAAAAAAAAAnt9";

fn legacy_registry() -> Registry {
    registry([
        Schema::new("LgPos")
            .field(Field::new("x", T::Number))
            .field(Field::new("y", T::Number).default_value(7)),
        Schema::new("LgVec").field(Field::new("v", T::Fixed(Box::new(T::Float32), 3))),
        Schema::new("LgTag"),
        Schema::new("LgData")
            .field(Field::new("s", T::String))
            .field(Field::new("o", T::Object))
            .field(Field::new("n", T::Number).nullable())
            .field(Field::new("list", T::Array(Box::new(T::Number)))),
    ])
}

fn payload(text: &str, version: u8) -> Vec<u8> {
    let mut bytes = STANDARD.decode(text).unwrap();
    if version == 4 {
        bytes[1] = 4;
        bytes.remove(3);
    }
    bytes
}

#[test]
fn full_and_delta_from_both_legacy_versions_relay_through_current_serializer() {
    let registry = legacy_registry();
    for version in [4, 5] {
        let mut host = world(&registry, 50);
        let (mut stream, mut replica) = baseline(&registry, &mut host);
        let full = payload(FULL, version);
        assert_eq!(payload_size(&full).unwrap(), Some(50));
        host.load_binary(&full).unwrap();
        assert_eq!(host.frame(), 12.0);
        assert_eq!(host.entities(), [0, 1, 4, 3]);
        assert_eq!(host.removed(), [2]);
        for eid in [0, 1, 3, 4] {
            assert_eq!(host.number(1, eid, 0), eid as f64 + 0.5);
            assert_eq!(host.number(1, eid, 1), 7.0);
            assert_eq!(host.has_component(2, eid), eid == 0 || eid == 4);
        }
        assert_eq!([0, 1, 2].map(|i| host.element(3, 1, 0, i)), [1.0, 2.0, 3.0]);
        assert_eq!(host.read_raw(0, 3, 0).unwrap(), 0.into());
        assert_eq!(host.read_raw(0, 3, 1).unwrap(), "héllo".into());
        assert_eq!(
            host.read_raw(0, 3, 2).unwrap().to_json(),
            serde_json::json!({"a":[1,{"b":2}],"m":"x"})
        );
        assert_eq!(
            host.read_raw(0, 3, 3).unwrap().to_json(),
            serde_json::json!([4, 5])
        );
        assert_eq!(host.query(&[1, 2]).unwrap(), [0, 4]);
        send(&mut stream, &mut host, &mut replica);
        assert_eq!(
            replica.serialize_binary().unwrap(),
            host.serialize_binary().unwrap()
        );

        host.apply_delta(&payload(DELTA, version)).unwrap();
        assert_eq!(host.frame(), 13.0);
        assert_eq!(host.number(1, 0, 0), 99.0);
        assert_eq!(
            [0, 1, 2].map(|i| host.element(3, 1, 0, i)),
            [1.0, -8.0, 3.0]
        );
        assert_eq!(host.read_raw(0, 3, 1).unwrap(), "bye".into());
        assert!(host.has_component(2, 5));
        send(&mut stream, &mut host, &mut replica);
        assert_eq!(
            replica.serialize_binary().unwrap(),
            host.serialize_binary().unwrap()
        );
        assert_eq!(host.add_entity().unwrap(), 6);
    }
}

#[test]
fn older_latin1_inline_nested_schema_and_json_reviver() {
    // Captured from 73e7fa2's serializeWorld and checked against the current
    // TypeScript decoder. Typed fields are interleaved in the nested declaration.
    let bytes = STANDARD.decode("AAUAAgABAAAAAAABAAwAAAAEAAAAAAACAAVDaGlsZAAAAAAAAAABAAREYXRhAAAAAAAAAAIAAAAAAAAATgADAAAAAQAAAAAAAAGjAAEAQAwAAAAAAAD/AAQAAAABAAAAAAAABQAAAAEAAAAAAAADAAEAAAABAAYAAAABAAAAAP4ABwAAAAEAAAAA/wAAAFx7IjAiOnsiRGF0YSI6eyJvYmoiOnsiZGF0YVR5cGUiOiJNYXAiLCJ2YWx1ZSI6W1siaCIseyJkYXRhVHlwZSI6IlNldCIsInZhbHVlIjpbMSwyLDNdfV1dfX19fQ==").unwrap();
    let child = Schema::new("Child")
        .field(Field::new("name", T::String))
        .field(Field::new("flag", T::Boolean))
        .field(Field::new("x", T::Number));
    // Declaring an explicit final string named type has the same legacy
    // object layout as the implicit component name. Consume it exactly once.
    let explicit = child.clone().field(Field::new("type", T::String));
    for child in [child, explicit] {
        let data = Schema::new("Data")
            .field(Field::new("child", T::Nested(Box::new(child.clone()))))
            .field(Field::new("obj", T::Object))
            .field(Field::new("tags", T::Array(Box::new(T::Boolean))))
            .field(Field::new("nul", T::String))
            .field(Field::new("missing", T::String));
        let registry = registry([child, data]);
        let copy = registry
            .deserialize_binary(&bytes, WorldOptions::default())
            .unwrap();
        let child = copy.read_raw(1, 0, 0).unwrap();
        assert_eq!(
            child.to_json(),
            serde_json::json!({"name":"£","flag":true,"x":3.5})
        );
        assert_eq!(child.get("type"), Some(Value::Undefined));
        let expected: Value = Node::Map(vec![(
            "h".into(),
            Node::Set(vec![1.into(), 2.into(), 3.into()]).into(),
        )])
        .into();
        assert!(expected.deep_equal(&copy.read_raw(1, 0, 1).unwrap()));
        assert_eq!(
            copy.read_raw(1, 0, 2).unwrap().to_json(),
            serde_json::json!([true, false, true])
        );
        assert_eq!(copy.read_raw(1, 0, 3).unwrap(), Value::Null);
        assert_eq!(copy.read_raw(1, 0, 4).unwrap(), Value::Undefined);
    }
}

#[test]
fn header_only_legacy_empty_world_clears_stores_and_relay() {
    let registry = legacy_registry();
    let mut host = world(&registry, 100);
    host.set_frame(123.0);
    spawn(&mut host, 1);
    host.query(&[1]).unwrap();
    let (mut stream, mut replica) = baseline(&registry, &mut host);
    assert_eq!(payload_size(&[0, 4, 0]).unwrap(), None);
    host.load_binary(&[0, 4, 0]).unwrap();
    assert_eq!(host.size(), 100);
    assert_eq!(host.frame(), 123.0);
    assert!(host.entities().is_empty());
    assert!(host.query(&[1]).unwrap().is_empty());
    assert_eq!(host.number(1, 0, 1), 0.0);
    send(&mut stream, &mut host, &mut replica);
    assert_eq!(
        replica.serialize_binary().unwrap(),
        host.serialize_binary().unwrap()
    );
}

#[test]
fn shrinking_a_legacy_replica_while_adding_mask_generations() {
    let registry = legacy_registry();
    for version in [4, 5] {
        let mut host = world(&registry, 64);
        for _ in 0..64 {
            spawn(&mut host, 1);
        }
        assert!(host.has_component(1, 63));
        let mut delta = payload(DELTA, version);
        // Move LgData to a new mask generation in this 50-slot packet.
        let name = b"LgData";
        let generation = delta
            .windows(name.len())
            .position(|part| part == name)
            .unwrap()
            + name.len();
        delta[generation..generation + 4].copy_from_slice(&2_u32.to_be_bytes());
        host.apply_delta(&delta).unwrap();
        assert_eq!(host.size(), 50);
        assert_eq!(
            host.entity_masks().iter().map(Vec::len).collect::<Vec<_>>(),
            [64, 50, 50]
        );
        assert!(!host.has_component(1, 63));
        assert!(host.has_component(0, 3));
        assert_eq!(host.read_raw(0, 3, 1).unwrap(), "bye".into());
    }
}
