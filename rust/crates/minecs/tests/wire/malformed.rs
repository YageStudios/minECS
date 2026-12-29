//! Invalid or incomplete network inputs must yield errors without indexing past a slice.
use super::*;
use minecs::payload_size;

#[test]
fn every_truncated_prefix_is_rejected_except_three_byte_empty_header() {
    let registry = golden::data_registry();
    let bytes = golden("baseline");
    let mut replica = world(&registry, 128);
    for end in 0..bytes.len() {
        if end == 3 {
            continue;
        }
        assert!(
            replica.load_binary(&bytes[..end]).is_err(),
            "accepted prefix length {end}"
        );
    }
    replica.load_binary(&bytes).unwrap();
    assert_eq!(replica.serialize_binary().unwrap(), bytes);
}

#[test]
fn version_width_and_overflowing_lengths_return_errors() {
    for version in [0, 3, 7, u16::MAX] {
        let [hi, lo] = version.to_be_bytes();
        let err = payload_size(&[hi, lo, 0, 2]).unwrap_err();
        assert_eq!(
            err,
            format!("Mismatched serializer version: {version}, expected: 6")
        );
    }
    for width in [0, 1, 3, 5, 255] {
        assert_eq!(
            payload_size(&[0, 6, 0, width]).unwrap_err(),
            format!("minECS - invalid index width {width}")
        );
    }
    let too_large = [0, 6, 2, 2, 128, 128, 128, 128, 128, 128, 128, 16];
    assert_eq!(
        payload_size(&too_large).unwrap_err(),
        "minECS - delta sequence overflow"
    );
    let mut packet = vec![0, 6, 2, 2];
    packet.extend([255; 11]);
    assert!(payload_size(&packet).unwrap_err().contains("varint"));
    assert!(payload_size(&[0, 6, 0, 4, 255, 255, 255, 255]).is_err());
    assert!(payload_size(&[0, 5, 0, 2, 255, 255]).is_err());
}

#[test]
fn mode_and_size_checks_precede_mutation() {
    let registry = golden::data_registry();
    let mut replica = world(&registry, 128);
    replica.load_binary(&golden("baseline")).unwrap();
    let before = replica.serialize_binary().unwrap();
    let delta = golden("whole_lists");
    assert!(
        replica
            .load_binary(&delta)
            .unwrap_err()
            .contains("this payload is a delta")
    );
    assert!(
        registry
            .deserialize_binary(&delta, WorldOptions::default())
            .is_err()
    );
    assert!(
        replica
            .apply_delta(&golden("empty"))
            .unwrap_err()
            .contains("expects delta mode")
    );
    assert!(
        replica
            .load_binary(&golden("wide"))
            .unwrap_err()
            .contains("created with size 128")
    );
    assert_eq!(replica.serialize_binary().unwrap(), before);
    let mut too_small = world(&registry, 8);
    too_small.set_frame(42.0);
    assert!(
        too_small
            .apply_delta(&delta)
            .unwrap_err()
            .contains("createWorld(128)")
    );
    assert_eq!(too_small.frame(), 42.0);
}

#[test]
fn malformed_dynamic_values_and_reference_numbers() {
    let registry = graph_registry();
    let mut host = world(&registry, 2);
    spawn(&mut host, 0);
    graph(&mut host, 0, Value::Null);
    let mut bytes = host.serialize_binary().unwrap();
    assert_eq!(bytes.pop(), Some(1));
    for (suffix, error) in [
        (&[255][..], "unknown value tag 255"),
        (&[14, 5], "broken object reference"),
        (&[14, 0], "broken object reference"),
        (&[16, 0], "broken shape reference"),
        (&[15, 0, 1, 0], "does not have"),
        (&[10, 255, 0], "unknown typed array"),
        (&[10, 8, 2, 1], "truncated"),
        (&[5, 4, 1], "truncated"),
        (&[5, 7, 0, 1], "truncated"),
        (&[6, 127], "truncated"),
        (&[7, 1, 3, 0xd8, 0, 1], "unpaired surrogate in name"),
        (&[12, 2, b'x'], "invalid BigInt"),
    ] {
        let mut forged = bytes.clone();
        forged.extend_from_slice(suffix);
        let mut peer = world(&registry, 2);
        let actual = peer.load_binary(&forged).unwrap_err();
        assert!(actual.contains(error), "expected {error:?}, got {actual:?}");
    }
}

#[test]
fn mutating_each_packet_byte_never_panics_and_a_valid_snapshot_can_recover() {
    let registry = golden::data_registry();
    let mut baseline = golden("baseline");
    let mut peer = world(&registry, 128);
    for at in 0..baseline.len() {
        let original = baseline[at];
        for byte in [0, 255, original ^ 0x80] {
            baseline[at] = byte;
            // A mutation to a number, a string, etc. may still be a legal payload.
            if peer.load_binary(&baseline).is_ok() {
                peer.serialize_binary().unwrap();
            }
        }
        baseline[at] = original;
    }
    peer.load_binary(&baseline).unwrap();
    assert_eq!(peer.serialize_binary().unwrap(), baseline);
}

#[test]
fn invalid_and_truncated_delta_lists_report_errors() {
    let registry = golden::data_registry();
    for name in ["whole_lists", "idle", "held_and_removed"] {
        let bytes = golden(name);
        for end in 0..bytes.len() {
            if end == 3 {
                continue;
            }
            let mut peer = registry
                .deserialize_binary(&golden("baseline"), WorldOptions::default())
                .unwrap();
            if name != "whole_lists" {
                peer.apply_delta(&golden("whole_lists")).unwrap();
            }
            if name == "held_and_removed" {
                peer.apply_delta(&golden("idle")).unwrap();
            }
            assert!(
                peer.apply_delta(&bytes[..end]).is_err(),
                "accepted {name} prefix length {end}"
            );
        }
    }
}

#[test]
fn wrong_schema_and_wrong_world_are_errors() {
    let registry = golden::data_registry();
    let mut subset = registry
        .create_world(
            128,
            WorldOptions {
                components: Some(vec!["Data".into()]),
                systems: None,
            },
        )
        .unwrap();
    let error = subset.load_binary(&golden("baseline")).unwrap_err();
    assert!(error.contains("地球🚀 is not registered"));
    let mut other = world(&registry, 128);
    let mut stream = DeltaSerializer::new();
    stream.serialize(&mut subset).unwrap();
    assert!(
        stream
            .serialize(&mut other)
            .unwrap_err()
            .contains("different world")
    );
    stream.reset();
    assert_eq!(stream.serialize(&mut other).unwrap()[2], 0);
}

#[test]
fn using_a_foreign_serializer_does_not_split_a_pending_batch() {
    let registry = registry([Schema::new("A").field(Field::new("x", T::Number))]);
    let mut unrelated = world(&registry, 8);
    let mut foreign = DeltaSerializer::new();
    foreign.serialize(&mut unrelated).unwrap();
    let packet = |call_foreign: bool, foreign: &mut DeltaSerializer| {
        let mut host = world(&registry, 8);
        spawn(&mut host, 0);
        let mut stream = DeltaSerializer::new();
        stream.serialize(&mut host).unwrap();
        host.set_number(0, 0, 0, 2.);
        if call_foreign {
            assert!(foreign.serialize(&mut host).is_err());
        }
        host.set_number(0, 0, 0, 3.);
        host.serialize_binary().unwrap();
        stream.serialize(&mut host).unwrap()
    };
    assert_eq!(packet(true, &mut foreign), packet(false, &mut foreign));
}
