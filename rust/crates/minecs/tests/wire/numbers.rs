//! Numeric and fixed array boundaries from test/parity/sending.test.ts.
use super::*;
use minecs::{SerialMode, payload_size};

const CASES: [(T, [f64; 3]); 8] = [
    (T::Int8, [-128.0, 127.0, -1.0]),
    (T::Uint8, [255.0, 128.0, 1.0]),
    (T::Int16, [-32768.0, 32767.0, -256.0]),
    (T::Uint16, [65535.0, 32768.0, 256.0]),
    (T::Int32, [-2147483648.0, 2147483647.0, -65536.0]),
    (T::Uint32, [4294967295.0, 2147483648.0, 65536.0]),
    (T::Float32, [-0.0, 1.5, f64::NAN]),
    (T::Float64, [-0.0, 1e300, f64::NEG_INFINITY]),
];

fn typed_registry() -> Registry {
    let mut one = Schema::new("One");
    let mut three = Schema::new("Three");
    for (index, (kind, _)) in CASES.into_iter().enumerate() {
        let key = format!("f{index}");
        one.add_field(Field::new(&key, kind.clone()));
        three.add_field(Field::new(key, T::Fixed(Box::new(kind), 3)));
    }
    registry([one, three])
}

fn write_types(host: &mut World, eid: u32, index: usize) {
    for (field, (_, values)) in CASES.into_iter().enumerate() {
        host.set_number(0, eid, field, values[index]);
        host.set_element(1, eid, field, index, values[index]);
    }
}

fn assert_types(copy: &World, eid: u32, index: usize) {
    for (field, (_, values)) in CASES.into_iter().enumerate() {
        let expected = Value::Number(values[index]);
        assert!(expected.same(&copy.number(0, eid, field).into()));
        assert!(expected.same(&copy.element(1, eid, field, index).into()));
    }
}

#[test]
fn one_value_at_any_position_in_odd_and_even_sized_stores() {
    let registry = typed_registry();
    for size in [1, 2, 3, 5, 8, 13] {
        for eid in 0..size {
            for index in 0..3 {
                let mut host = world(&registry, size);
                for i in 0..size {
                    spawn(&mut host, 0);
                    add(&mut host, 1, i);
                }
                write_types(&mut host, eid, index);
                for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
                    let data = host.serialize_world(mode).unwrap();
                    let copy = registry
                        .deserialize_world(&data, WorldOptions::default())
                        .unwrap();
                    assert_types(&copy, eid, index);
                }
                let (mut stream, mut peer) = baseline(&registry, &mut host);
                send(&mut stream, &mut host, &mut peer);
                assert_types(&peer, eid, index);
            }
        }
    }
}

#[test]
fn every_type_changes_repeats_and_resets_through_deltas() {
    let registry = typed_registry();
    let mut host = world(&registry, 5);
    for eid in 0..5 {
        spawn(&mut host, 0);
        add(&mut host, 1, eid);
    }
    write_types(&mut host, 4, 1);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    let idle = send(&mut stream, &mut host, &mut peer);
    write_types(&mut host, 4, 1);
    assert_eq!(send(&mut stream, &mut host, &mut peer), idle);
    for index in 0..3 {
        write_types(&mut host, 3, index);
        assert!(send(&mut stream, &mut host, &mut peer) > idle);
        assert_types(&peer, 3, index);
        write_types(&mut host, 3, index);
        assert_eq!(send(&mut stream, &mut host, &mut peer), idle);
    }
    for field in 0..8 {
        host.set_number(0, 3, field, 0.0);
        for i in 0..3 {
            host.set_element(1, 3, field, i, 0.0);
        }
    }
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(
        host.serialize_binary().unwrap(),
        peer.serialize_binary().unwrap()
    );
    for field in 0..8 {
        assert_eq!(peer.number(0, 3, field).to_bits(), 0);
        for i in 0..3 {
            assert_eq!(peer.element(1, 3, field, i).to_bits(), 0);
        }
    }
}

#[test]
fn adjacent_odd_sized_fixed_arrays_and_partial_writes() {
    let mut schema = Schema::new("Odd");
    for (i, (ty, _)) in CASES.into_iter().take(4).enumerate() {
        for j in 0..3 {
            schema.add_field(Field::new(
                format!("v{i}_{j}"),
                T::Fixed(Box::new(ty.clone()), 3),
            ));
        }
    }
    let registry = registry([schema]);
    for size in [1, 3, 5] {
        let mut host = world(&registry, size);
        for _ in 0..size {
            spawn(&mut host, 0);
        }
        for (i, (_, values)) in CASES.into_iter().take(4).enumerate() {
            for (j, n) in values.into_iter().enumerate() {
                host.set_element(0, size - 1, 3 * i + j, j, n);
            }
        }
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        for (i, (_, values)) in CASES.into_iter().take(4).enumerate() {
            for (j, n) in values.into_iter().enumerate() {
                assert_eq!(peer.element(0, size - 1, 3 * i + j, j), n);
            }
        }
        send(&mut stream, &mut host, &mut peer);
        host.set_element(0, size - 1, 0, 0, 255.0);
        host.set_element(0, size - 1, 10, 2, -1.0);
        send(&mut stream, &mut host, &mut peer);
        assert_eq!(peer.element(0, size - 1, 0, 0), -1.0);
        assert_eq!(peer.element(0, size - 1, 10, 2), 65535.0);
    }
}

#[test]
fn array_index_width_uses_length_not_world_capacity() {
    for n in [1, 3, 256, 257, 65536, 65537] {
        let registry = registry([
            Schema::new("Bytes").field(Field::new("bytes", T::Fixed(Box::new(T::Uint8), n)))
        ]);
        let mut host = world(&registry, 1);
        spawn(&mut host, 0);
        host.set_element(0, 0, 0, n - 1, 254.0);
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        assert_eq!(peer.element(0, 0, 0, n - 1), 254.0);
        send(&mut stream, &mut host, &mut peer);
        let idle = send(&mut stream, &mut host, &mut peer);
        host.set_element(0, 0, 0, n - 1, 255.0);
        let bytes = send(&mut stream, &mut host, &mut peer);
        // Column id/count, entity, varint count, optional array index and u8 value.
        let index_width = match n {
            1 => 0,
            2..=256 => 1,
            257..=65536 => 2,
            _ => 4,
        };
        assert_eq!(bytes - idle, 10 + index_width);
        assert_eq!(peer.element(0, 0, 0, n - 1), 255.0);
        for i in 0..n {
            host.set_element(0, 0, 0, i, 1.0);
        }
        send(&mut stream, &mut host, &mut peer);
        assert!((0..n).all(|i| peer.element(0, 0, 0, i) == 1.0));
    }
}

#[test]
fn signed_zero_is_a_byte_difference_and_nan_is_unchanged() {
    let registry = typed_registry();
    let mut host = world(&registry, 1);
    spawn(&mut host, 0);
    add(&mut host, 1, 0);
    let zero = host.serialize_binary().unwrap();
    host.set_number(0, 0, 7, -0.0);
    host.set_element(1, 0, 6, 2, -0.0);
    assert_ne!(host.serialize_binary().unwrap(), zero);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    assert_eq!(peer.number(0, 0, 7).to_bits(), (-0.0_f64).to_bits());
    assert_eq!(peer.element(1, 0, 6, 2).to_bits(), (-0.0_f64).to_bits());
    host.set_number(0, 0, 7, f64::NAN);
    send(&mut stream, &mut host, &mut peer);
    let idle = send(&mut stream, &mut host, &mut peer);
    host.set_number(0, 0, 7, f64::from_bits(0x7ff8_0000_0000_1000));
    assert_eq!(send(&mut stream, &mut host, &mut peer), idle);
    assert!(peer.number(0, 0, 7).is_nan());
}

#[test]
fn zero_capacity_and_maximum_narrow_cursor() {
    let registry = typed_registry();
    let mut empty = world(&registry, 0);
    let (mut stream, mut peer) = baseline(&registry, &mut empty);
    send(&mut stream, &mut empty, &mut peer);
    assert_eq!(peer.size(), 0);
    assert!(peer.entities().is_empty());
    let registry = Registry::new();
    let mut narrow = world(&registry, 65535);
    for _ in 0..65535 {
        narrow.add_entity().unwrap();
    }
    let bytes = narrow.serialize_binary().unwrap();
    assert_eq!(bytes[3], 2);
    assert_eq!(payload_size(&bytes).unwrap(), Some(65535));
    let copy = registry
        .deserialize_binary(&bytes, WorldOptions::default())
        .unwrap();
    assert_eq!(copy.entities(), narrow.entities());
    assert_eq!(copy.entity_cursor(), 65535);
}

#[test]
fn sparse_f64_baselines_and_updates_preserve_bits_in_both_id_widths() {
    let registry = registry([Schema::new("Row").field(Field::new("x", T::Number))]);
    for size in [65535, 65537] {
        let mut host = world(&registry, size);
        for _ in 0..size {
            host.add_entity().unwrap();
        }
        // Saving the live sender after clear would force its next send to
        // resend lists. Capture the identical zero state before subscribing.
        let zeros = host.serialize_binary().unwrap();
        let edits = [
            (size - 1, -0.0),
            (0, f64::from_bits(1)),
            (size / 2, f64::NEG_INFINITY),
            (17, f64::from_bits(0x7ff8_0000_0000_0042)),
        ];
        for (eid, value) in edits {
            host.set_number(0, eid, 0, value);
        }
        let bytes = host.serialize_binary().unwrap();
        let mut stream = DeltaSerializer::new();
        assert_eq!(stream.serialize_view(&mut host).unwrap(), &bytes);
        let mut peer = registry
            .deserialize_binary(&bytes, Default::default())
            .unwrap();
        // The first delta establishes the list baseline even without a
        // component edit. The reference sends a compact list patch next.
        let lists = send(&mut stream, &mut host, &mut peer);
        assert_eq!(lists, if size == 65535 { 131121 } else { 262207 });
        let mut checkpoint = |name: &str, host: &mut World, peer: &mut World| {
            let packet = stream.serialize_view(host).unwrap();
            assert_golden(&format!("f64_{size}_{name}"), packet);
            peer.apply_delta(packet).unwrap();
            packet.len()
        };
        let idle = checkpoint("idle", &mut host, &mut peer);
        for (eid, value) in edits {
            assert_eq!(peer.number(0, eid, 0).to_bits(), value.to_bits());
            host.set_number(0, eid, 0, value);
        }
        assert_eq!(checkpoint("repeat", &mut host, &mut peer), idle);
        for (eid, _) in edits {
            host.set_number(0, eid, 0, 0.0);
        }
        let width = if size <= u16::MAX as u32 { 2 } else { 4 };
        assert_eq!(
            checkpoint("clear", &mut host, &mut peer),
            idle + 6 + edits.len() * (width + 8)
        );
        for (eid, _) in edits {
            assert_eq!(peer.number(0, eid, 0).to_bits(), 0);
        }
        assert_eq!(peer.serialize_binary().unwrap(), zeros);
        for (eid, value) in edits {
            host.set_number(0, eid, 0, value);
        }
        checkpoint("restore", &mut host, &mut peer);
        assert_eq!(peer.serialize_binary().unwrap(), bytes);
        assert_eq!(host.serialize_binary().unwrap(), bytes);
    }
}
