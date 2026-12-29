use super::*;
use crate::{Node, NumericType, Object, TypedArray, Value, wire::Reader};
use serde_json::{Value as Json, json};
use std::fmt::Write;

fn hex(data: &[u8]) -> String {
    let mut result = String::new();
    for byte in data {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}

fn reference() -> Json {
    serde_json::from_str(include_str!("../../tests/schema-reference.json")).unwrap()
}

fn graph() -> (Vec<Value>, Object) {
    let pair = Value::object([
        ("second", Value::Number(-0.0)),
        ("1", "first".into()),
        ("__proto__", true.into()),
    ]);
    let set = Value::from(Node::Set(vec![pair.clone(), 1.into()]));
    let data = Value::array([
        pair.clone(),
        Node::Map(vec![(pair.clone(), set)]).into(),
        Node::Date(123.0).into(),
        Value::array([Value::Hole, Value::Hole]),
        Value::Undefined,
        Value::Null,
        false.into(),
        1.25.into(),
        Value::Number(f64::NEG_INFINITY),
        Value::Number(f64::NAN),
        Value::BigInt("18446744073709551615".into()),
        "ä漢😀".into(),
        Value::Wtf16(vec![0xd800]),
        "hi".into(),
    ]);
    data.set("14", data.clone()).unwrap();
    let mut arrays = Vec::new();
    for kind in &NumericType::TYPES[..9] {
        let items = TypedArray::from_values(
            *kind,
            &[-1.0, 1.5, 256.0, f64::NAN, -0.0].map(Value::Number),
        )
        .unwrap();
        arrays.push(Value::from(Node::Typed(items)));
    }
    arrays.push(Value::from(Node::Typed(TypedArray::I64(vec![-2, 9]))));
    arrays.push(Value::from(Node::Typed(TypedArray::U64(vec![u64::MAX]))));
    let projection = Value::from(Node::Projected {
        source: pair.clone(),
        to_json: |source| Ok(Value::object([("outer", Value::array([source.clone()]))])),
    });
    let held = Object::new(Node::Object(Vec::new()));
    (
        vec![
            data,
            arrays.into(),
            pair,
            projection.clone(),
            projection,
            Value::Object(held.clone()),
            Value::Object(held.clone()),
            Node::Object(vec![]).into(),
            Value::object([("n", 9.into())]),
            Value::object([("n", (-2).into())]),
        ],
        held,
    )
}

#[test]
fn tags_object_numbers_shapes_held_references_and_cycles_match_typescript() {
    let expected = reference();
    let (values, held) = graph();
    let mut table = ObjectTable::default();
    let mut shapes = ShapeTable::default();
    let mut encoded = vec![];
    for v in &values {
        table
            .write_value(&mut encoded, &mut shapes, v, |obj| {
                (*obj == held).then_some((257, 70_000, 3))
            })
            .unwrap();
    }
    let mut keys = vec![];
    table.write_shapes(&mut keys, &shapes);
    assert_eq!(hex(&encoded), expected["values"]);
    assert_eq!(hex(&keys), expected["shapes"]);
    assert_eq!(json!(table.numbers), expected["objectNumbers"]);
    let mut decoded = DecodeTable::default();
    decoded.read_shapes(&mut Reader::new(&keys)).unwrap();
    let mut reader = Reader::new(&encoded);
    let received = (0..values.len())
        .map(|_| {
            decoded
                .read_value(&mut reader, |c, e, id| {
                    assert_eq!((c, e, id), (257, 70_000, 3));
                    Some(held.clone())
                })
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(reader.pos, encoded.len());
    assert!(received[0].deep_equal(&values[0]));
    assert!(received[1].deep_equal(&values[1]));
    assert_eq!(received[0].get("14").as_ref(), Some(&received[0]));
    assert_eq!(received[0].get("0").as_ref(), Some(&received[2]));
    assert_eq!(received[3], received[4]);
    assert_eq!(
        received[3].get("outer").unwrap().get("0").as_ref(),
        Some(&received[2])
    );
    assert_eq!(received[5], received[6]);
    assert_eq!(received[6], Value::Object(held));
    assert_eq!(objects_in(&received[0]).len(), 6);
    assert_eq!(objects_in(&received[1]).len(), 12);
    assert!(objects_in(&Value::Undefined).is_empty());
}

#[test]
fn rejection_of_truncated_and_invalid_values() {
    let mut shapes = ShapeTable::default();
    let mut encoded = Vec::new();
    let mut table = ObjectTable::default();
    let values = graph().0;
    table
        .write_value(&mut encoded, &mut shapes, &Value::array(values), |_| None)
        .unwrap();
    let mut keys = Vec::new();
    table.write_shapes(&mut keys, &shapes);
    for end in 0..keys.len() {
        assert!(
            DecodeTable::default()
                .read_shapes(&mut Reader::new(&keys[..end]))
                .is_err(),
            "shapes {end}"
        );
    }
    for end in 0..encoded.len() {
        let mut decoder = DecodeTable::default();
        decoder.read_shapes(&mut Reader::new(&keys)).unwrap();
        assert!(
            decoder
                .read_value(&mut Reader::new(&encoded[..end]), |_, _, _| None)
                .is_err(),
            "data {end}"
        );
    }
    for data in &[
        vec![255],
        vec![REF, 0],
        vec![REF, 1],
        vec![HELD, 0, 0, 0],
        vec![SHAPED, 1],
        vec![BIGINT, 2, b'a'],
        vec![TYPED, 99],
        vec![TYPED, 0, 50],
        vec![HOLE],
    ] {
        assert!(
            DecodeTable::default()
                .read_value(&mut Reader::new(data), |_, _, _| None)
                .is_err()
        );
    }
}

#[test]
fn shapes_have_bounded_size_and_key_count() {
    for n in [0, 1, 31, 32, 33, 100] {
        let fields = Value::object((0..n).map(|i| (format!("a{i}"), Value::Number(i as f64))));
        let mut table = ObjectTable::default();
        let mut encoded = Vec::new();
        let mut shapes = ShapeTable::default();
        table
            .write_value(&mut encoded, &mut shapes, &fields, |_| None)
            .unwrap();
        assert_eq!(
            encoded[0],
            if (1..=32).contains(&n) {
                SHAPED
            } else {
                OBJECT
            }
        );
        let mut keys = Vec::new();
        table.write_shapes(&mut keys, &shapes);
        let mut decoder = DecodeTable::default();
        decoder.read_shapes(&mut Reader::new(&keys)).unwrap();
        assert!(
            decoder
                .read_value(&mut Reader::new(&encoded), |_, _, _| None)
                .unwrap()
                .deep_equal(&fields)
        );
    }
    let mut shapes = ShapeTable::default();
    let mut table = ObjectTable::default();
    for i in (0..300).chain(0..300) {
        let fields = Value::object([(format!("field{i}"), Value::Bool(true))]);
        let mut encoded = Vec::new();
        table
            .write_value(&mut encoded, &mut shapes, &fields, |_| None)
            .unwrap();
        assert_eq!(encoded[0], if i < 256 { SHAPED } else { OBJECT });
    }
    assert_eq!(table.used.len(), 256);
    table.clear();
    assert_eq!(table.next, 0);
    assert!(table.used.is_empty() && table.objects.is_empty());
}

#[test]
fn invalid_shapes_and_deep_untrusted_values_return_errors() {
    for malformed in [vec![0x81, 2], vec![1, 0, 33], vec![1, 0x80, 2, 1]] {
        let mut reader = Reader::new(&malformed);
        assert!(DecodeTable::default().read_shapes(&mut reader).is_err());
    }
    let mut source = Value::Null;
    let mut bytes = Vec::new();
    for _ in 0..=MAX_DEPTH {
        bytes.extend_from_slice(&[ARRAY, 1]);
        source = Value::array([source]);
    }
    bytes.push(NULL);
    let message = DecodeTable::default()
        .read_value(&mut Reader::new(&bytes), |_, _, _| None)
        .unwrap_err();
    assert!(message.contains("nesting too deep"));
    let message = ObjectTable::default()
        .write_value(&mut Vec::new(), &mut ShapeTable::default(), &source, |_| {
            None
        })
        .unwrap_err();
    assert!(message.contains("nesting too deep"));
}

#[test]
#[ignore = "wall-clock benchmark"]
fn large_array_decode_benchmark() {
    use std::hint::black_box;
    use std::time::Instant;
    let mut encoded = Vec::new();
    let source = Value::array((0..250_000).map(Value::from));
    ObjectTable::default()
        .write_value(&mut encoded, &mut ShapeTable::default(), &source, |_| None)
        .unwrap();
    let sample = || {
        let start = Instant::now();
        let mut result = Value::Undefined;
        for _ in 0..5 {
            result = DecodeTable::default()
                .read_value(&mut Reader::new(black_box(&encoded)), |_, _, _| None)
                .unwrap();
            black_box(&result);
        }
        let elapsed = start.elapsed().as_secs_f64() * 200.0;
        assert_eq!(result.get("249999"), Some(249_999.into()));
        elapsed
    };
    sample();
    let mut timings: Vec<_> = (0..7).map(|_| sample()).collect();
    timings.sort_by(f64::total_cmp);
    println!("median {:.3} ms per decode, times {timings:?}", timings[3]);
}

#[test]
fn container_reservations_are_bounded_but_large_values_round_trip() {
    let (items, budget) = decode::container::<Value>(512, 65_536);
    let (pairs, budget) = decode::container::<(Value, Value)>(256, budget);
    let (fields, budget) = decode::container::<(String, Value)>(usize::MAX, budget);
    let used = items.capacity() * size_of::<Value>()
        + pairs.capacity() * size_of::<(Value, Value)>()
        + fields.capacity() * size_of::<(String, Value)>();
    assert_eq!(used + budget, 65_536);
    assert!(budget < size_of::<(String, Value)>());
    assert_eq!(decode::container::<Value>(usize::MAX, 0).0.capacity(), 0);

    let mut malformed = Vec::new();
    for _ in 0..MAX_DEPTH {
        malformed.push(MAP);
        crate::wire::write_varint(&mut malformed, 200_000);
    }
    malformed.push(255);
    malformed.resize(malformed.len() + 200_000, NULL);
    let err = DecodeTable::default()
        .read_value(&mut Reader::new(&malformed), |_, _, _| None)
        .unwrap_err();
    assert!(err.contains("unknown value tag 255"));

    let n = 10_000;
    let values = Value::array([
        Value::array((0..n).map(Value::from)),
        Node::Set((0..n).map(Value::from).collect()).into(),
        Node::Map((0..n).map(|i| (i.into(), (-i).into())).collect()).into(),
        Value::object((0..n).map(|i| (i.to_string(), i.into()))),
    ]);
    let encode = |value: &Value| {
        let mut out = Vec::new();
        ObjectTable::default()
            .write_value(&mut out, &mut ShapeTable::default(), value, |_| None)
            .unwrap();
        out
    };
    let bytes = encode(&values);
    let decoded = DecodeTable::default()
        .read_value(&mut Reader::new(&bytes), |_, _, _| None)
        .unwrap();
    assert_eq!(encode(&decoded), bytes);
    let sparse = encode(&Value::array(vec![Value::Hole; 10_000]));
    let decoded = DecodeTable::default()
        .read_value(&mut Reader::new(&sparse), |_, _, _| None)
        .unwrap();
    assert_eq!(encode(&decoded), sparse);
}
