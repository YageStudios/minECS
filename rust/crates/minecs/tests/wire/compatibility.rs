//! End-to-end contracts from Serialization, Serialization.extended, EdgeCases and Coverage.tail.
use super::*;
use minecs::{SerialMode, System, SystemDescriptor};

const MODES: [SerialMode; 3] = [SerialMode::Binary, SerialMode::Json, SerialMode::Base64];

#[test]
fn declared_nested_component_state_matches_the_original_examples() {
    let position = Schema::new("Position")
        .field(Field::new("x", T::Number).default_value(0))
        .field(Field::new("y", T::Number).default_value(30));
    let complex = Schema::new("Complex")
        .field(Field::new(
            "position",
            T::Nested(Box::new(position.clone())),
        ))
        .field(Field::new("message", T::String).default_value("hello"))
        .field(Field::new("numbers", T::Array(Box::new(T::Number))))
        .field(Field::new("flag", T::Boolean).default_value(true))
        .field(Field::new("obj", T::Object))
        .field(Field::new("nullableString", T::String).nullable());
    let kind = T::Nested(Box::new(complex.clone()));
    let nested = Schema::new("NestedComplex")
        .field(Field::new("complex", kind.clone()))
        .field(Field::new("complexes", T::Array(Box::new(kind.clone()))))
        .field(Field::new("complexSet", T::Map(Box::new(kind))))
        .field(Field::new("entities", T::EntityArray));
    assert_eq!(nested.entity_types().collect::<Vec<_>>(), ["entities"]);
    let registry = registry([position, complex, nested]);
    let mut host = world(&registry, 1000);
    let eid = host.add_entity().unwrap();
    let instance = serde_json::json!({
        "position":{"x":5,"y":30},"message":"hello","numbers":[1,2,3],"flag":true,
        "obj":{"a":1},"nullableString":null
    });
    let state = [
        ("Position", serde_json::json!({"x":5,"y":30})),
        (
            "Complex",
            serde_json::json!({
                "position":{"x":35,"y":530},"message":"helloa","numbers":[1,2,3,4],
                "flag":false,"obj":{"a":3},"nullableString":null
            }),
        ),
        (
            "NestedComplex",
            serde_json::json!({
                "complex":instance,"complexes":[instance,instance],"complexSet":{"a":instance},"entities":[1]
            }),
        ),
    ];
    for (name, data) in &state {
        let cid = host.component_id(name).unwrap();
        host.add_component(cid, eid, &Value::from_json(data), true)
            .unwrap();
    }
    let expected = host.serialize_json().unwrap();
    for mode in MODES {
        let packet = host.serialize_world(mode).unwrap();
        let mut peer = registry
            .deserialize_world(&packet, Default::default())
            .unwrap();
        assert!(peer.serialize_json().unwrap().deep_equal(&expected));
        for (name, data) in &state {
            let cid = peer.component_id(name).unwrap();
            let snapshot = peer.snapshot_component(cid, eid).unwrap();
            let value = Value::from_json(data);
            value.set("type", (*name).into()).unwrap();
            assert!(snapshot.deep_equal(&value), "{name}");
        }
    }
}

struct Increment;
impl System for Increment {
    fn init(&self, w: &mut World, eid: u32) -> minecs::Result<()> {
        self.run(w, eid)
    }
    fn run(&self, w: &mut World, eid: u32) -> minecs::Result<()> {
        w.set_number(0, eid, 0, w.number(0, eid, 0) + 1.);
        Ok(())
    }
}

#[test]
fn system_query_accessor_and_fixed_view_survive_loading_without_an_extra_init() {
    let mut registry = registry([Schema::new("TestComponent")
        .field(Field::new("x", T::Number).default_value(5))
        .field(Field::new("v", T::Fixed(Box::new(T::Int16), 2)))
        .field(Field::new("meta", T::Object).nullable())]);
    registry
        .system(SystemDescriptor::new(
            "TestSystem",
            vec!["TestComponent".into()],
            || Increment,
        ))
        .unwrap();
    let mut host = world(&registry, 1000);
    spawn(&mut host, 0);
    host.write(0, 0, 1, &Value::array([3.into(), 4.into()]))
        .unwrap();
    host.write(
        0,
        0,
        2,
        &Value::object([("tags", Value::array(["a".into()]))]),
    )
    .unwrap();
    host.step().unwrap();
    for mode in MODES {
        let mut peer = world(&registry, 1000);
        spawn(&mut peer, 0);
        let accessor = peer.accessor(0, 0).unwrap();
        let view = accessor.read(&mut peer, 1).unwrap();
        let query = peer.define_query(&[0]).unwrap();
        peer.deserialize_world(&host.serialize_world(mode).unwrap())
            .unwrap();
        assert_eq!(query.execute(&mut peer).unwrap(), &[0]);
        assert_eq!(peer.accessor(0, 0).unwrap(), accessor);
        assert_eq!(accessor.read(&mut peer, 0).unwrap(), 7.into());
        assert!(view.same(&accessor.read(&mut peer, 1).unwrap()));
        assert_eq!(view.get("0"), Some(3.into()));
        assert_eq!(view.get("1"), Some(4.into()));
        assert_eq!(
            accessor
                .read(&mut peer, 2)
                .unwrap()
                .get("tags")
                .unwrap()
                .get("0"),
            Some("a".into())
        );
        let next = spawn(&mut peer, 0);
        assert_eq!(peer.number(0, next, 0), 6.);
        peer.step().unwrap();
        assert_eq!(peer.number(0, 0, 0), 8.);
        assert_eq!(peer.number(0, next, 0), 7.);
        peer.remove_component(0, 0).unwrap();
        add(&mut peer, 0, 0);
        assert_eq!(view.get("0"), Some(0.into()));
        assert_eq!(host.element(0, 0, 1, 0), 3.);
    }
}

#[test]
fn empty_world_and_last_entity_removed_have_different_cursors_and_reuse() {
    let registry =
        registry([Schema::new("Pos").field(Field::new("x", T::Number).default_value(1))]);
    let mut host = world(&registry, 16);
    let mut empty = world(&registry, 16);
    empty.set_frame(7.0);
    for _ in 0..2 {
        spawn(&mut host, 0);
    }
    host.query(&[0]).unwrap();
    for mode in MODES {
        let mut peer = registry
            .deserialize_world(&host.serialize_world(mode).unwrap(), Default::default())
            .unwrap();
        peer.deserialize_world(&empty.serialize_world(mode).unwrap())
            .unwrap();
        assert!(peer.entities().is_empty());
        assert_eq!(peer.frame(), 7.0);
        assert!(peer.query(&[0]).unwrap().is_empty());
        assert!(!peer.has_component(0, 0));
        assert_eq!(spawn(&mut peer, 0), 0);
        assert_eq!(peer.number(0, 0, 0), 1.);
        assert_eq!(peer.query(&[0]).unwrap(), &[0]);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    for id in 0..2 {
        host.remove_entity(id).unwrap();
    }
    send(&mut stream, &mut host, &mut peer);
    let mut copy = registry
        .deserialize_binary(&host.serialize_binary().unwrap(), Default::default())
        .unwrap();
    for w in [&mut host, &mut copy, &mut peer] {
        assert!(w.entities().is_empty());
        assert!(w.query(&[0]).unwrap().is_empty());
        assert_eq!(w.entity_cursor(), 2);
        assert_eq!(w.removed(), &[0, 1]);
        assert_eq!(w.add_entity().unwrap(), 1);
        assert!(!w.has_component(0, 1));
    }
}

#[test]
fn payload_mask_generation_can_have_gaps() {
    let registry = registry([Schema::new("Scalar").field(Field::new("x", T::Number))]);
    let mut host = world(&registry, 16);
    spawn(&mut host, 0);
    host.set_number(0, 0, 0, 3.);
    let json = host.serialize_json().unwrap();
    json.get("componentMap")
        .unwrap()
        .get("0")
        .unwrap()
        .get("1")
        .unwrap()
        .set("generationId", 2.into())
        .unwrap();
    host.load_json(&json).unwrap();
    let bytes = host.serialize_binary().unwrap();
    let peer = registry
        .deserialize_binary(&bytes, Default::default())
        .unwrap();
    assert_eq!(peer.component_layout(0), (2, 1));
    assert_eq!(peer.entity_masks()[2][0], 1);
    assert!(peer.has_component(0, 0));
    assert_eq!(peer.number(0, 0, 0), 3.);
}

#[test]
fn new_client_only_bits_do_not_collide_at_a_generation_boundary() {
    let registry = registry((0..32).map(|i| Schema::new(format!("T{i:02}"))));
    let mut host = registry
        .create_world(
            16,
            WorldOptions {
                components: Some(
                    (0..32)
                        .filter(|i| *i != 1)
                        .map(|i| format!("T{i:02}"))
                        .collect(),
                ),
                systems: None,
            },
        )
        .unwrap();
    spawn(&mut host, 0);
    add(&mut host, 31, 0);
    spawn(&mut host, 31);
    for mode in MODES {
        let mut peer = world(&registry, 16);
        spawn(&mut peer, 1);
        peer.query(&[1]).unwrap();
        peer.query(&[1, 31]).unwrap();
        peer.deserialize_world(&host.serialize_world(mode).unwrap())
            .unwrap();
        assert!(peer.query(&[1]).unwrap().is_empty());
        assert!(peer.query(&[1, 31]).unwrap().is_empty());
        assert!(peer.has_component(0, 0));
        assert!(peer.has_component(31, 1));
        for i in 0..32 {
            if i != 1 {
                assert_ne!(peer.component_layout(i), peer.component_layout(1));
            }
        }
        add(&mut peer, 1, 1);
        assert_eq!(peer.query(&[1, 31]).unwrap(), &[1]);
        peer.remove_component(1, 1).unwrap();
        assert!(peer.has_component(31, 1));
    }
}

#[test]
fn integer_wrapping_and_float_extremes_in_fixed_views_and_json_text() {
    let mut vectors = Schema::new("Vector");
    let kinds = [
        T::Int8,
        T::Uint8,
        T::Int16,
        T::Uint16,
        T::Int32,
        T::Uint32,
        T::Float64,
    ];
    for (i, kind) in kinds.into_iter().enumerate() {
        vectors.add_field(Field::new(format!("x{i}"), T::Fixed(Box::new(kind), 2)));
    }
    let registry = registry([vectors]);
    let mut host = world(&registry, 16);
    host.add_entity().unwrap();
    spawn(&mut host, 0);
    let extremes = [
        [-128., 127.],
        [0., 255.],
        [-32768., 32767.],
        [0., 65535.],
        [-2147483648., 2147483647.],
        [0., 4294967295.],
        [f64::from_bits(1), -f64::MAX],
    ];
    for (field, values) in extremes.iter().enumerate() {
        host.write(0, 1, field, &Value::array(values.map(Value::from)))
            .unwrap();
    }
    for mode in MODES {
        let mut payload = host.serialize_world(mode).unwrap();
        if let minecs::SerializedWorld::Json(data) = &mut payload {
            *data = Value::parse_json(&data.stringify().unwrap()).unwrap();
        }
        let peer = registry
            .deserialize_world(&payload, Default::default())
            .unwrap();
        for (field, values) in extremes.iter().enumerate() {
            assert_eq!([0, 1].map(|i| peer.element(0, 1, field, i)), *values);
        }
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    host.write(0, 1, 0, &Value::array([128.into(), (-129).into()]))
        .unwrap();
    host.read(0, 1, 3).unwrap().set("1", 65543.into()).unwrap();
    host.write(0, 1, 5, &Value::array([(-1).into(), 4294967296.0.into()]))
        .unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_eq!([0, 1].map(|i| peer.element(0, 1, 0, i)), [-128., 127.]);
    assert_eq!([0, 1].map(|i| peer.element(0, 1, 3, i)), [0., 7.]);
    assert_eq!([0, 1].map(|i| peer.element(0, 1, 5, i)), [4294967295., 0.]);
}

#[test]
fn nullable_flat_objects_and_boolean_lists_roundtrip_with_dirty_queries() {
    let settings = Schema::new("Settings")
        .plain()
        .field(Field::new("speed", T::Number))
        .field(Field::new("active", T::Boolean))
        .field(Field::new("label", T::String).nullable());
    let registry = registry([
        Schema::new("Data")
            .field(Field::new("settings", T::Nested(Box::new(settings))))
            .field(Field::new("flags", T::Array(Box::new(T::Boolean))))
            .field(
                Field::new("text", T::String)
                    .nullable()
                    .default_value(Value::Null),
            ),
        Schema::new("Tag"),
    ]);
    let mut host = world(&registry, 10);
    host.query(&[0, 1]).unwrap();
    let state = [
        serde_json::json!({"settings":{"speed":0,"active":false,"label":null},"flags":[],"text":null}),
        serde_json::json!({"settings":{"speed":5,"active":true,"label":"ok"},"flags":[true,false,true],"text":"hi"}),
    ];
    for value in &state {
        let id = host.add_entity().unwrap();
        host.add_component(0, id, &Value::from_json(value), true)
            .unwrap();
        add(&mut host, 1, id);
    }
    host.remove_component(1, 0).unwrap();
    for mode in MODES {
        let packet = host.serialize_world(mode).unwrap();
        let mut copy = registry
            .deserialize_world(&packet, Default::default())
            .unwrap();
        assert!(copy.queries()[0].dirty);
        assert!(copy.query_has(&[0, 1], 0));
        assert_eq!(copy.queries()[0].to_remove.dense, &[0]);
        assert_eq!(copy.query(&[0, 1]).unwrap(), &[1]);
        for (i, data) in state.iter().enumerate() {
            let mut actual = copy.snapshot_component(0, i as u32).unwrap().to_json();
            assert_eq!(
                actual.as_object_mut().unwrap().remove("type"),
                Some("Data".into())
            );
            assert_eq!(&actual, data);
        }
    }
}

#[test]
fn init_hooks_see_lazy_query_state_in_the_same_order_after_loading() {
    use std::{cell::RefCell, rc::Rc};
    type Log = Rc<RefCell<Vec<serde_json::Value>>>;
    struct Inspect(&'static str, Log);
    impl System for Inspect {
        fn init(&self, w: &mut World, id: u32) -> minecs::Result<()> {
            let zed = w.query(&[0, 2])?.to_vec();
            let aux = w.query(&[0])?;
            self.1
                .borrow_mut()
                .push(serde_json::json!([self.0, id, zed, aux]));
            Ok(())
        }
    }
    let mut registry = registry([Schema::new("Aux"), Schema::new("Pos"), Schema::new("Zed")]);
    let events = Log::default();
    for (name, components) in [
        ("first", vec!["Pos".into(), "Zed".into()]),
        ("second", vec!["Zed".into()]),
    ] {
        let log = events.clone();
        registry
            .system(SystemDescriptor::new(name, components, move || {
                Inspect(name, log.clone())
            }))
            .unwrap();
    }
    for mode in MODES {
        let mut host = world(&registry, 32);
        host.query(&[0, 2]).unwrap();
        host.query(&[0]).unwrap();
        spawn(&mut host, 1);
        add(&mut host, 0, 0);
        let packet = host.serialize_world(mode).unwrap();
        let mut peer = registry
            .deserialize_world(&packet, Default::default())
            .unwrap();
        for w in [&mut host, &mut peer] {
            add(w, 2, 0);
            assert_eq!(
                serde_json::Value::Array(events.take()),
                serde_json::json!([["second", 0, [], [0]], ["first", 0, [], [0]]])
            );
            assert_eq!(w.query(&[0, 2]).unwrap(), &[0]);
        }
        assert_eq!(
            peer.serialize_binary().unwrap(),
            host.serialize_binary().unwrap()
        );
    }
}
