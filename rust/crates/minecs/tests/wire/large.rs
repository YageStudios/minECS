//! Wide ids, target size and buffer growth from test/LargeWorld.test.ts.
use super::*;
use minecs::SerialMode;

const DATA: usize = 0;
const POS: usize = 1;

fn data_registry() -> Registry {
    registry([
        Schema::new("LwPos").field(Field::new("x", T::Number)),
        Schema::new("LwData")
            .field(Field::new("s", T::String))
            .field(Field::new("v", T::Fixed(Box::new(T::Uint8), 3)))
            .field(Field::new("o", T::Object))
            .field(Field::new("list", T::Array(Box::new(T::Number)))),
    ])
}

fn fill(registry: &Registry, size: u32, count: u32) -> World {
    let mut host = world(registry, size);
    for i in 0..count {
        let eid = spawn(&mut host, POS);
        host.set_number(POS, eid, 0, i as f64);
    }
    host.query(&[POS]).unwrap();
    host.query(&[POS, DATA]).unwrap();
    host
}

fn same_world(a: &mut World, b: &mut World) {
    assert_eq!(a.size(), b.size());
    assert_eq!(a.entity_cursor(), b.entity_cursor());
    assert_eq!(a.entities(), b.entities());
    assert_eq!(a.removed(), b.removed());
    for query in [&[POS][..], &[POS, DATA]] {
        assert_eq!(a.query(query).unwrap(), b.query(query).unwrap());
    }
}

#[test]
fn free_list_includes_65535_and_values_span_the_old_boundary() {
    let registry = data_registry();
    let mut host = fill(&registry, 70000, 70000);
    for eid in [65534, 65535, 65536, 69999] {
        host.remove_entity(eid).unwrap();
    }
    let eid = 65537;
    let data =
        Value::from_json(&serde_json::json!({"s":"big","v":[1,2,3],"o":{"deep":[4]},"list":[5,6]}));
    host.add_component(DATA, eid, &data, true).unwrap();
    for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
        let payload = host.serialize_world(mode).unwrap();
        let mut copy = registry
            .deserialize_world(&payload, Default::default())
            .unwrap();
        same_world(&mut host, &mut copy);
        assert!(!copy.entity_exists(65535));
        assert!(copy.entity_exists(65533));
        assert_eq!(copy.number(POS, eid, 0), 65537.0);
        for (j, n) in [1., 2., 3.].into_iter().enumerate() {
            assert_eq!(copy.element(DATA, eid, 0, j), n);
        }
        for (field, name) in [(1, "s"), (2, "o"), (3, "list")] {
            assert!(
                copy.read_raw(DATA, eid, field)
                    .unwrap()
                    .deep_equal(&data.get(name).unwrap())
            );
        }
        assert_eq!(copy.add_entity().unwrap(), 69999);
        assert_eq!(copy.add_entity().unwrap(), 65536);
        assert_eq!(copy.add_entity().unwrap(), 65535);
    }
}

#[test]
fn last_allocatable_id_and_width_follow_world_size() {
    let registry = data_registry();
    for (size, width) in [(65535, 2), (65536, 4)] {
        let mut host = fill(&registry, size, size);
        let bytes = host.serialize_binary().unwrap();
        assert_eq!(bytes[3], width);
        let mut peer = registry
            .deserialize_binary(&bytes, Default::default())
            .unwrap();
        same_world(&mut host, &mut peer);
        assert_eq!(peer.number(POS, size - 1, 0), (size - 1) as f64);
        assert!(
            peer.add_entity()
                .unwrap_err()
                .contains("max entities reached")
        );
    }
}

#[test]
fn wide_deltas_carry_high_ids_masks_values_and_list_changes() {
    let registry = data_registry();
    let mut host = fill(&registry, 100000, 80000);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    host.remove_entity(70000).unwrap();
    host.remove_entity(65535).unwrap();
    for _ in 0..3 {
        let eid = spawn(&mut host, POS);
        host.set_number(POS, eid, 0, -(eid as f64));
    }
    host.set_number(POS, 79999, 0, 123.);
    add(&mut host, DATA, 79998);
    host.write(DATA, 79998, 1, &"late".into()).unwrap();
    let packet = stream.serialize_view(&mut host).unwrap();
    assert_eq!(packet[3], 4);
    peer.apply_delta(packet).unwrap();
    same_world(&mut host, &mut peer);
    for eid in 80000..80003 {
        assert_eq!(peer.number(POS, eid, 0), -(eid as f64));
    }
    assert_eq!(peer.number(POS, 79999, 0), 123.);
    assert_eq!(peer.read_raw(DATA, 79998, 1).unwrap(), "late".into());
    assert!(!peer.has_component(POS, 70000));
    host.remove_entity(80001).unwrap();
    host.set_number(POS, 79999, 0, -1.);
    let patch = stream.serialize_view(&mut host).unwrap();
    assert_eq!(&patch[2..4], &[2, 4]);
    peer.apply_delta(patch).unwrap();
    same_world(&mut host, &mut peer);
    assert!(!peer.entity_exists(80001));
    assert_eq!(peer.number(POS, 79999, 0), -1.);
}

#[test]
fn sender_with_spare_capacity_uses_wide_deltas_while_the_world_is_small() {
    let registry = data_registry();
    let mut host = world(&registry, 100000);
    let mut peer = world(&registry, 100000);
    let mut small = fill(&registry, 8, 2);
    host.load_binary(&small.serialize_binary().unwrap())
        .unwrap();
    let mut stream = DeltaSerializer::new();
    let baseline = stream.serialize_view(&mut host).unwrap();
    assert_eq!(baseline[3], 2);
    peer.load_binary(baseline).unwrap();
    let mut narrow = registry
        .deserialize_binary(baseline, Default::default())
        .unwrap();
    for eid in [1, 65537] {
        host.set_number(POS, eid, 0, eid as f64 + 2.);
        host.set_element(DATA, eid, 0, 0, (eid >> 16) as f64);
        host.write(DATA, eid, 1, &format!("slot{eid}").into())
            .unwrap();
    }
    let delta = stream.serialize_view(&mut host).unwrap();
    assert_eq!(delta[3], 4);
    peer.apply_delta(delta).unwrap();
    narrow.apply_delta(delta).unwrap();
    assert_eq!(peer.number(POS, 65537, 0), 65539.);
    assert_eq!(peer.element(DATA, 65537, 0, 0), 1.);
    assert_eq!(peer.read_raw(DATA, 65537, 1).unwrap(), "slot65537".into());
    assert_eq!(narrow.number(POS, 1, 0), 3.);
    assert_eq!(narrow.read_raw(DATA, 1, 1).unwrap(), "slot1".into());
    assert_eq!(
        narrow.serialize_binary().unwrap(),
        host.serialize_binary().unwrap()
    );
}

#[test]
fn payload_capacity_checks_preserve_an_existing_world_and_allow_regrowth() {
    let registry = data_registry();
    let mut big = fill(&registry, 3000, 2500);
    let mut small = fill(&registry, 2000, 10);
    small.set_number(POS, 4, 0, 44.);
    for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
        let payload = big.serialize_world(mode).unwrap();
        let copy = registry
            .deserialize_world(&payload, Default::default())
            .unwrap();
        assert_eq!(copy.capacity(), 3000);
        assert_eq!(copy.number(POS, 2499, 0), 2499.);
        let error = small.deserialize_world(&payload).unwrap_err();
        assert!(error.contains(
            "the payload is for a world of size 3000 but this world was created with size 2000"
        ));
        assert_eq!(small.size(), 2000);
        assert_eq!(small.entities().len(), 10);
        assert_eq!(small.number(POS, 4, 0), 44.);
        assert_eq!(small.query(&[POS]).unwrap().len(), 10);
    }
    let mut target = world(&registry, 3000);
    for (size, n) in [(1000, 900), (3000, 2999)] {
        let bytes = fill(&registry, size, n).serialize_binary().unwrap();
        target.load_binary(&bytes).unwrap();
        assert_eq!(target.size(), size);
        assert_eq!(target.number(POS, n - 1, 0), (n - 1) as f64);
    }
}

#[test]
fn tiny_reusable_buffers_and_offset_slices_hold_full_and_delta_payloads() {
    let registry = data_registry();
    let mut host = fill(&registry, 2000, 1500);
    for eid in (0..1500).step_by(3) {
        let data = Value::object([
            ("s", "x".repeat(200).into()),
            ("v", Value::array([(eid & 255).into(), 1.into(), 2.into()])),
            (
                "o",
                Value::object([("deep", Value::array([eid.into(), eid.into()]))]),
            ),
            ("list", Value::array((0..20).map(|i| (i * eid).into()))),
        ]);
        host.add_component(DATA, eid, &data, true).unwrap();
    }
    let bytes = host.serialize_binary().unwrap();
    let mut scratch = Vec::with_capacity(1);
    assert_eq!(host.serialize_world_view(&mut scratch).unwrap(), bytes);
    let mut stream = DeltaSerializer::new();
    assert_eq!(stream.serialize_view(&mut host).unwrap(), bytes);
    let mut offset = vec![255; 17];
    offset.extend_from_slice(&bytes);
    let mut peer = registry
        .deserialize_binary(&offset[17..], Default::default())
        .unwrap();
    for eid in (0..1500).step_by(3) {
        host.write(DATA, eid, 3, &Value::array([eid; 50].map(Value::from)))
            .unwrap();
    }
    offset.truncate(17);
    offset.extend_from_slice(stream.serialize_view(&mut host).unwrap());
    peer.apply_delta(&offset[17..]).unwrap();
    assert!(
        peer.read_raw(DATA, 1497, 3)
            .unwrap()
            .deep_equal(&Value::array([1497; 50].map(Value::from)))
    );
    assert_eq!(
        peer.read_raw(DATA, 1497, 1).unwrap(),
        "x".repeat(200).into()
    );
    host.load_binary(&fill(&registry, 20, 5).serialize_binary().unwrap())
        .unwrap();
    let end = host.serialize_world_view(&mut scratch).unwrap();
    assert!(end.len() < bytes.len());
    assert_eq!(end, host.serialize_binary().unwrap());
}
