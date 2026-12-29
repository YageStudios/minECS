use minecs::{Node, NumericType, TypedArray, Value, to_int32, to_uint32};
use serde_json::json;

#[test]
fn input_may_contain_destination_when_coercing_before_assignment() {
    let numbers: Value = Node::Typed(TypedArray::I32(vec![3])).into();
    let nested = Value::array([numbers.clone()]);
    numbers.set("0", nested).unwrap();
    assert_eq!(numbers.get("0"), Some(3.into()));
    let array = Value::array([2.into()]);
    array.set("length", array.clone()).unwrap();
    assert_eq!(array.get("length"), Some(2.into()));
    assert!(array.get("1").is_none());
}

#[test]
fn fast_equal_treats_holes_as_undefined_but_keeps_holes_during_clone() {
    let array = Value::array([Value::Hole, Value::Undefined]);
    let copy = array.deep_clone();
    assert!(copy.deep_equal(&Value::array([Value::Undefined, Value::Undefined])));
    assert_eq!(copy.get("0"), None);
    assert_eq!(copy.get("1"), Some(Value::Undefined));
}

#[test]
fn object_index_key_order_and_own_proto_keys() {
    let object = Value::object([
        ("a", 1.into()),
        ("5", 2.into()),
        ("01", 3.into()),
        ("0", 4.into()),
        ("5", 5.into()),
        ("4294967295", 6.into()),
        ("1", 7.into()),
        ("a", 8.into()),
        ("5", 9.into()),
        ("4294967294", 10.into()),
        ("__proto__", Value::object([("polluted", true.into())])),
    ]);
    assert_eq!(
        object.stringify().unwrap(),
        r#"{"0":4,"1":7,"5":9,"4294967294":10,"a":8,"01":3,"4294967295":6,"__proto__":{"polluted":true}}"#
    );
    object.set("3", (-4).into()).unwrap();
    object.set("1", Value::Undefined).unwrap();
    assert!(object.delete("01"));
    assert_eq!(
        object.stringify().unwrap(),
        r#"{"0":4,"3":-4,"5":9,"4294967294":10,"a":8,"4294967295":6,"__proto__":{"polluted":true}}"#
    );
    let copy = object.deep_clone();
    assert!(copy.deep_equal(&object));
    assert_ne!(copy.get("__proto__"), object.get("__proto__"));
    assert_eq!(copy.get("polluted"), None);
    assert_eq!(copy.get("1"), Some(Value::Undefined));
}

#[test]
fn arrays_allow_holes_and_owned_undefined() {
    let array = Value::array([1.into(), Value::Undefined, 3.into()]);
    array.set("length", 5.into()).unwrap();
    assert!(array.delete("0"));
    assert!(!array.delete("length"));
    assert_eq!(array.get("0"), None);
    assert_eq!(array.get("1"), Some(Value::Undefined));
    assert_eq!(array.get("length"), Some(5.into()));
    assert_eq!(array.to_json(), json!([null, null, 3, null, null]));
    assert!(array.set("length", (-1).into()).is_err());
    assert!(array.set("bad", 4.into()).is_err());
    array.set("2", 6.into()).unwrap();
    array.set("length", 3.into()).unwrap();
    assert_eq!(array.to_json(), json!([null, null, 6]));
    assert_eq!(Value::Null.get("x"), None);
    assert!(!Value::Null.delete("x"));
    assert!(Value::Null.set("x", 0.into()).is_err());
}

#[test]
fn graph_copy_keeps_aliases_across_maps_sets_and_cycles() {
    let pair = Value::object([("x", 7.into())]);
    let map = Value::from(Node::Map(vec![(pair.clone(), pair.clone())]));
    let set = Value::from(Node::Set(vec![pair.clone(), map.clone()]));
    let projected = Value::from(Node::Projected {
        source: pair.clone(),
        to_json: |v| Ok(v.clone()),
    });
    let object = Value::object([
        ("map", map),
        ("set", set),
        ("pair", pair.clone()),
        ("class", projected),
    ]);
    pair.set("cycle", object.clone()).unwrap();
    let copy = object.deep_clone();
    assert!(copy.deep_equal(&object));
    assert!(copy.try_to_json().is_err());
    let other = copy.get("pair").unwrap();
    assert_ne!(other, pair);
    assert_eq!(other.get("cycle"), Some(copy.clone()));
    let Value::Object(map) = copy.get("map").unwrap() else {
        panic!()
    };
    let Value::Object(set) = copy.get("set").unwrap() else {
        panic!()
    };
    let Node::Map(entries) = &*map.read() else {
        panic!()
    };
    let Node::Set(items) = &*set.read() else {
        panic!()
    };
    assert_eq!(entries[0].0, other);
    assert_eq!(entries[0].1, other);
    assert_eq!(items[0], other);
    assert_eq!(items[1], Value::Object(map.clone()));
    assert!(other.delete("cycle"));
    assert!(!copy.deep_equal(&object));
    assert_eq!(
        copy.to_json(),
        json!({"map":{},"set":{},"pair":{"x":7},"class":{"x":7}})
    );
    assert!(pair.delete("cycle"));
    assert!(object.deep_equal(&copy));
    assert!(!Value::array([1.into()]).deep_equal(&Value::object([("0", 1.into())])));
}

#[test]
fn dates_typed_arrays_and_utf16_json_projection() {
    for (time, text) in [
        (0.0, "1970-01-01T00:00:00.000Z"),
        (-1.0, "1969-12-31T23:59:59.999Z"),
        (951_782_400_000.0, "2000-02-29T00:00:00.000Z"),
        (8_640_000_000_000_000.0, "+275760-09-13T00:00:00.000Z"),
        (-8_640_000_000_000_000.0, "-271821-04-20T00:00:00.000Z"),
    ] {
        let date = Value::from(Node::Date(time));
        assert_eq!(date.try_to_json().unwrap(), json!(text));
        assert_eq!(date.to_number().unwrap(), time);
        assert!(date.get("time").is_none());
        assert!(date.set("time", 0.into()).is_err());
    }
    assert_eq!(Value::from(Node::Date(f64::NAN)).to_json(), json!(null));
    let typed = Value::from(Node::Typed(TypedArray::U8(vec![1, 2])));
    assert_eq!(typed.get("length"), Some(2.into()));
    typed.set("2", 42.into()).unwrap();
    assert_eq!(typed.get("2"), None);
    assert_eq!(typed.to_json(), json!({"0":1,"1":2}));
    let lone = Value::from_utf16(vec![0xd800, 0x5c, 0xdfff]);
    assert!(lone.try_to_json().is_err());
    assert_eq!(Value::parse_json(&lone.stringify().unwrap()).unwrap(), lone);
    assert_eq!(Value::from_utf16(vec![0xd83d, 0xde00]), "😀".into());
    assert!(Value::BigInt("1".into()).try_to_json().is_err());
    assert!(Value::Number(-0.0).deep_equal(&0.into()));
    assert!(!Value::Number(-0.0).same(&0.into()));
    assert!(Value::Number(f64::NAN).same(&Value::Number(f64::from_bits(0xfff7ffffffffffff))));
}

#[test]
fn typed_arrays_cover_all_constructor_ids_and_exact_limits() {
    let all = NumericType::TYPES;
    for (id, kind) in all.into_iter().enumerate() {
        assert_eq!(NumericType::from_name(kind.name()), Some(kind));
        assert_eq!(kind as usize, id);
        let width = [1, 1, 1, 2, 2, 4, 4, 4, 8, 8, 8][id];
        assert_eq!(kind.bytes(), width);
        let input = if kind.is_bigint() {
            Value::BigInt("-1".into())
        } else {
            Value::Number(-1.0)
        };
        let mut values = TypedArray::from_values(kind, &[input]).unwrap();
        assert_eq!(values.len(), 1);
        let copy = values.clone();
        assert_eq!(values, copy);
        values.resize(2);
        values.set(1, &true.into()).unwrap();
        values.set(3, &true.into()).unwrap();
        assert_eq!(
            values.get(1),
            if kind.is_bigint() {
                Value::BigInt("1".into())
            } else {
                1.into()
            }
        );
        assert_eq!(values.get(3), Value::Undefined);
        assert_eq!(values.values().len(), 2);
        assert_ne!(values, copy);
        assert_eq!(copy.len(), 1);
    }
    assert_eq!(NumericType::from_name("other"), None);
    let clamped = TypedArray::from_values(
        NumericType::U8Clamped,
        &[-4.0, 0.5, 1.5, 2.5, 3.5, 128.6, 256.0].map(Value::Number),
    )
    .unwrap();
    assert_eq!(
        clamped,
        TypedArray::U8Clamped(vec![0, 0, 2, 2, 4, 129, 255])
    );
    let unsigned = TypedArray::from_values(
        NumericType::U64,
        &[
            Value::BigInt("-1".into()),
            Value::BigInt("18446744073709551617".into()),
        ],
    )
    .unwrap();
    assert_eq!(unsigned, TypedArray::U64(vec![u64::MAX, 1]));
    assert!(TypedArray::from_values(NumericType::I64, &[5.into()]).is_err());
    assert!(TypedArray::from_values(NumericType::U64, &["12x".into()]).is_err());
    assert!(TypedArray::from_values(NumericType::U32, &[Value::BigInt("1".into())]).is_err());
}

#[test]
fn numeric_conversion_matches_js_to_number_and_bitwise_semantics() {
    for (value, n) in [
        ("0o21".into(), 17.0),
        ("0X10".into(), 16.0),
        ("0B11".into(), 3.0),
        ("  \u{feff} -1.5e+2 \n".into(), -150.0),
        ("0".into(), 0.0),
        ("".into(), 0.0),
        ("+Infinity".into(), f64::INFINITY),
        ("-Infinity".into(), f64::NEG_INFINITY),
        (Value::array([]), 0.0),
        (Value::array([Value::Hole]), 0.0),
        (Value::array([Value::Number(-0.0)]), 0.0),
        (Value::array([Value::BigInt("2".into())]), 2.0),
        (Value::array([Value::array(["42".into()])]), 42.0),
        (Node::Typed(TypedArray::U8(vec![0])).into(), 0.0),
        (Node::Typed(TypedArray::U8(vec![])).into(), 0.0),
    ] {
        assert_eq!(value.to_number().unwrap().to_bits(), n.to_bits());
    }
    let cycle = Value::array([]);
    cycle.set("0", cycle.clone()).unwrap();
    assert_eq!(cycle.to_number().unwrap(), 0.0);
    for invalid in [
        Value::Wtf16(vec![0xd800]),
        "0x".into(),
        "0b2".into(),
        "INF".into(),
        "1_0".into(),
        Value::array([true.into()]),
        Value::array([1.into(), 2.into()]),
        Value::array([Node::Date(42.0).into()]),
    ] {
        assert!(invalid.to_number().unwrap().is_nan(), "{invalid:?}");
    }
    for n in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY, 0.0, -0.0, 1e100] {
        assert_eq!(to_int32(n), 0);
        assert_eq!(to_uint32(n), 0);
    }
    assert_eq!(to_int32(4_294_967_295.0), -1);
    assert_eq!(to_uint32(-4_294_967_297.75), u32::MAX);
    assert_eq!(to_uint32(4_294_967_297.75), 1);
}

#[test]
fn fast_equal_matches_each_map_and_set_entry_once() {
    // Serialize.fastEqual delegates JS Maps and Sets to lodash isEqual.
    let obj = |n: i32| Value::object([("x", n.into())]);
    let set = |items: Vec<Value>| Value::from(Node::Set(items));
    let map = |items: Vec<(Value, Value)>| Value::from(Node::Map(items));
    let first = set(vec![obj(1), obj(1)]);
    let second = set(vec![obj(1), obj(2)]);
    assert!(!first.deep_equal(&second));
    assert!(!second.deep_equal(&first));
    let first = map(vec![(obj(1), true.into()), (obj(1), true.into())]);
    let second = map(vec![(obj(1), true.into()), (obj(2), true.into())]);
    assert!(!first.deep_equal(&second));
    assert!(!second.deep_equal(&first));

    // Lodash carries its unordered flag into nested arrays, including the
    // two-element arrays it constructs from Map entries.
    let a = Value::array([1.into(), 2.into()]);
    let b = Value::array([2.into(), 1.into()]);
    assert!(!a.deep_equal(&b));
    assert!(set(vec![a.clone()]).deep_equal(&set(vec![b.clone()])));
    assert!(map(vec![(1.into(), a)]).deep_equal(&map(vec![(1.into(), b)])));
    assert!(map(vec![(1.into(), 2.into())]).deep_equal(&map(vec![(2.into(), 1.into())])));
    let a = Value::from(Node::Typed(TypedArray::U8(vec![1, 2])));
    let b = Value::from(Node::Typed(TypedArray::U8(vec![2, 1])));
    assert!(!a.deep_equal(&b));
    assert!(set(vec![a]).deep_equal(&set(vec![b])));
}

#[test]
fn string_properties_address_utf16_units_including_unpaired_surrogates() {
    let value: Value = "A🚀B".into();
    assert_eq!(value.get("length"), Some(4.into()));
    assert_eq!(value.get("01"), None);
    assert_eq!(value.get("1"), Some(Value::Wtf16(vec![0xd83d])));
    let trail = value.get("2").unwrap();
    assert_eq!(trail, Value::Wtf16(vec![0xde80]));
    assert_eq!(trail.get("0"), Some(trail.clone()));
    assert_eq!(value.get("3"), Some("B".into()));
    assert_eq!(value.get("4"), None);
    assert_eq!(
        value.set("2", "C".into()).unwrap_err(),
        "Cannot assign to read only property '2' of string 'A🚀B'"
    );
    assert_eq!(
        value.set("4", "C".into()).unwrap_err(),
        "Cannot create property '4' on string 'A🚀B'"
    );
}

#[test]
fn collecting_properties_matches_assigning_keys_in_source_order() -> minecs::Result<()> {
    let mut state = 0x77c4_db19u32;
    let keys = [
        "1",
        "0001",
        "2147483648",
        "4294967294",
        "4294967295",
        "",
        "02",
        "-1",
        "Z",
        "a",
        "1234567890123456789012",
        "12345678901234567890123",
        "position 🚀",
        "1🚀",
        "ééééééééééé",
        "éééééééééééé",
        "😀",
    ];
    for length in 0..100 {
        let expected = Value::object(Vec::<(String, Value)>::new());
        let mut properties = Vec::new();
        for index in 0..length {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let key = keys[state as usize % keys.len()];
            expected.set(key, index.into())?;
            properties.push((key, Value::from(index)));
        }
        let collected = Value::object(properties);
        assert_eq!(collected.stringify()?, expected.stringify()?);
        for key in keys {
            assert_eq!(collected.get(key), expected.get(key));
        }
    }
    Ok(())
}
