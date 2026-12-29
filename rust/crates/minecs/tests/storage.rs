use minecs::{Column, FieldType, Node, NumericType, TypedArray, Value};

#[test]
fn typed_value_accessor_copies_in_place_while_loading_replaces() {
    let mut column = Column::new(&FieldType::Object, 4).unwrap();
    let old: Value = Node::Typed(TypedArray::U8(vec![1, 2, 3])).into();
    column.write(0, &old).unwrap();
    column
        .write(0, &Value::array([10.into(), (-1).into()]))
        .unwrap();
    assert_eq!(column.read(0), old);
    assert_eq!(old.get("0"), Some(10.into()));
    assert_eq!(old.get("1"), Some(255.into()));
    assert_eq!(old.get("2"), Some(3.into()));
    column.write(0, &old).unwrap();
    assert!(
        column
            .write(0, &Value::array([0.into(), 0.into(), 0.into(), 0.into()]))
            .is_err()
    );
    let other: Value = Node::Typed(TypedArray::new(NumericType::F64, 1)).into();
    column.replace(0, other.clone()).unwrap();
    assert_eq!(column.read(0), other);
    assert_ne!(old, other);
}

#[test]
fn live_fixed_slices_remain_aliases_across_resets_and_loads() {
    let mut column = Column::typed(NumericType::F32, Some(3), 4).unwrap();
    column.set(2, 0, 1.0 / 3.0);
    let a = column.read_live(2);
    let b = column.read_live(2);
    let adjacent = column.read_live(1);
    let copy = a.deep_clone();
    assert_eq!(a, b);
    assert_ne!(a, adjacent);
    assert_ne!(a, copy);
    assert_eq!(a.get("0"), Some(Value::Number((1_f32 / 3.0) as f64)));
    b.set("1", 3.into()).unwrap();
    assert_eq!(column.get(2, 1), 3.0);
    assert_eq!(copy.get("1"), Some(0.into()));
    assert_eq!(adjacent.get("1"), Some(0.into()));
    column.set(2, 2, 2.0);
    assert_eq!(a.get("2"), Some(2.into()));
    let raw = column.read(2);
    column.reset_for(2);
    assert_eq!(a.get("1"), Some(0.into()));
    assert_eq!(raw.get("1"), Some(3.into()));
    column
        .replace(2, Value::array([4.into(), 5.into()]))
        .unwrap();
    assert_eq!(a.get("0"), Some(4.into()));
    assert_eq!(a.get("1"), Some(5.into()));
    assert_eq!(a.get("2"), Some(0.into()));
    column.reset();
    assert_eq!(b.get("0"), Some(0.into()));
    assert_eq!(column.read_live(2), b);
}

use minecs::{Field, Schema, Store};
use serde_json::json;

#[test]
fn raw_storage_tags_nested_paths_and_eid_flags() {
    for empty in [Value::Null, Value::Undefined, Value::from_json(&json!({}))] {
        let mut store = Store::from_layout(&empty, 10).unwrap();
        assert!(store.is_tag());
        assert!(store.columns.is_empty());
        store.reset();
        store.reset_for(99);
        store.resize(20).unwrap();
        assert_eq!(store.capacity(), 10);
    }
    let source = Value::from_json(&json!({
        "root":"eid","refs":["eid",3],"outer":{"inner":{"values":["f32",2],"a":"f64","b":"i32"}},
        "other":{"deeper":{}},"weird":123
    }));
    let store = Store::from_layout(&source, 10).unwrap();
    let info = store.raw_layout().unwrap();
    assert!(!store.is_tag());
    assert_eq!(store.columns.len(), 5);
    assert_eq!(info.index(&["root"]), Some(0));
    assert!(info.fields[0].is_eid() && info.fields[1].is_eid());
    assert_eq!(store.columns[0].kind(), Some(NumericType::U32));
    assert_eq!(store.columns[1].length(), 3);
    assert_eq!(info.index(&["outer", "inner", "values"]), Some(2));
    assert_eq!(store.columns[2].kind(), Some(NumericType::F32));
    assert_eq!(store.columns[2].length(), 2);
    assert_eq!(store.columns[3].kind(), Some(NumericType::F64));
    assert_eq!(store.columns[4].kind(), Some(NumericType::I32));
    assert_eq!(info.schema.get("weird"), Some(123.into()));
    assert_eq!(
        info.schema
            .get("other")
            .unwrap()
            .get("deeper")
            .unwrap()
            .to_json(),
        json!({})
    );
    assert_eq!(info.index(&["other", "missing"]), None);
}

#[test]
fn raw_layout_validation_and_recursion() {
    for (input, contains) in [
        (json!({"v":["f32",0]}), "Must define component array length"),
        (
            json!({"v":["wat",2]}),
            "Invalid component array property type wat",
        ),
        (json!({"v":"other"}), "BYTES_PER_ELEMENT"),
        (json!({"v":["i8",0.5]}), "invalid array length"),
        (json!("not an object"), "expected a store layout object"),
    ] {
        assert!(
            Store::from_layout(&Value::from_json(&input), 2)
                .unwrap_err()
                .contains(contains)
        );
    }
    let cycle = Value::from_json(&json!({}));
    cycle.set("same", cycle.clone()).unwrap();
    assert!(
        Store::from_layout(&cycle, 2)
            .unwrap_err()
            .contains("cyclic")
    );
    assert!(Column::typed(NumericType::U8, Some(usize::MAX), 2).is_err());
    assert!(Column::new(&FieldType::Object, usize::MAX).is_err());
}

#[test]
fn resize_reproduces_backing_buffer_shift_and_nested_error() {
    let reference: serde_json::Value =
        serde_json::from_str(include_str!("schema-reference.json")).unwrap();
    let mut raw =
        Store::from_layout(&Value::from_json(&json!({"x":["f32",2],"y":["f32",3]})), 3).unwrap();
    let mut i = 0;
    for col in &mut raw.columns {
        for eid in 0..3 {
            for j in 0..col.length() {
                i += 1;
                col.set(eid, j, i as f64);
            }
        }
    }
    let old = raw.columns[1].read_live(0);
    raw.resize(5).unwrap();
    assert_eq!(old.get("0"), Some(7.into()));
    assert_ne!(old, raw.columns[1].read_live(0));
    let result = raw
        .columns
        .iter()
        .map(|col| {
            let mut values = Vec::new();
            for eid in 0..5 {
                for j in 0..col.length() {
                    values.push(col.get(eid, j) as i32);
                }
            }
            values
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(result), reference["rawResize"]);
    let mut nested =
        Store::from_layout(&Value::from_json(&json!({"nested":{"x":"f32"}})), 1).unwrap();
    let error = nested.resize(3).unwrap_err();
    assert_eq!(
        json!({"error":error,"size":nested.capacity()}),
        reference["rawNestedResize"]
    );
}

#[test]
fn all_raw_storage_types_survive_growth_shadows_and_reset() {
    for key in [
        "i8", "ui8", "ui8c", "i16", "ui16", "i32", "ui32", "f32", "f64", "eid",
    ] {
        let schema = Value::from_json(&json!({"n":key,"v":[key,2]}));
        let mut store = Store::from_layout(&schema, 4).unwrap();
        store.columns[0].set_number(1, 42.0);
        store.columns[1].set(1, 1, 7.0);
        store.columns[0].set_number(3, 1.0);
        store.columns[1].set(3, 0, 8.0);
        let shadow = store.clone();
        let live = store.columns[1].read_live(1);
        store.resize(8).unwrap();
        assert_eq!(live.get("1"), Some(7.into()));
        assert_eq!(store.capacity(), 8);
        assert_eq!(store.columns[0].number(1), 42.0);
        assert_eq!(store.columns[1].get(1, 1), 7.0);
        assert_eq!(store.columns[0].number(4), 0.0);
        assert_eq!(store.columns[1].get(7, 1), 0.0);
        store.reset_for(1);
        assert_eq!(store.columns[0].number(1), 0.0);
        assert_eq!(store.columns[1].get(1, 1), 0.0);
        assert_eq!(store.columns[0].number(3), 1.0);
        assert_eq!(store.columns[1].get(3, 0), 8.0);
        assert_eq!(shadow.columns[0].number(1), 42.0);
        assert_eq!(shadow.columns[1].get(1, 1), 7.0);
        store.reset();
        assert_eq!(store.columns[0].number(3), 0.0);
        assert_eq!(store.columns[1].get(3, 0), 0.0);
        assert_eq!(store.columns[0].kind(), NumericType::from_key(key));
        assert_eq!(store.columns[0].kind(), store.columns[1].kind());
        assert!(store.resize(7).is_err());
    }
}

#[test]
fn index_width_boundaries_and_short_array_assignment() {
    for (width, index_bytes) in [
        (1, 1),
        (256, 1),
        (257, 2),
        (65_536, 2),
        (65_537, 4),
        (70_000, 4),
    ] {
        let mut col = Column::typed(NumericType::I32, Some(width), 2).unwrap();
        assert!(col.is_fixed());
        assert_eq!(col.length(), width);
        assert_eq!(col.index_bytes(), index_bytes);
        col.set(0, width - 1, 9.0);
        col.set(0, width, 3.0);
        assert!(col.get(0, width).is_nan());
        assert_eq!(col.get(1, 0), 0.0);
        col.write(0, &Value::array([7.into()])).unwrap();
        assert_eq!(col.get(0, 0), 7.0);
        if width > 1 {
            assert_eq!(col.get(0, width - 1), 9.0);
        }
        assert!(col.write(0, &Value::Null).is_err());
        assert!(col.write(2, &Value::array([0.into()])).is_err());
    }
}

#[test]
fn dynamic_slots_and_adding_over_existing_values() {
    let schema = Schema::new("Mixed")
        .field(Field::new("old", FieldType::String))
        .field(Field::new("n", FieldType::Number))
        .field(Field::new(
            "v",
            FieldType::Fixed(Box::new(FieldType::Int8), 2),
        ))
        .field(Field::new("withDefault", FieldType::String).default_value("restored"));
    let mut store = Store::new(&schema, 5).unwrap();
    let input = Value::from_json(&json!({"old":"previous","n":9,"v":[2,3],"withDefault":"other"}));
    store.add(&schema, 1, &input, true).unwrap();
    let v = &mut store.columns[1];
    v.write(1, &Value::from_json(&json!({"length":1,"0":261})))
        .unwrap();
    assert_eq!(v.get(1, 0), 5.0);
    assert_eq!(v.get(1, 1), 3.0);
    store.add(&schema, 1, &Value::Undefined, false).unwrap();
    assert_eq!(store.columns[0].read(1), 9.into());
    assert_eq!(store.columns[1].get(1, 1), 3.0);
    assert_eq!(store.columns[2].read(1), "previous".into());
    assert_eq!(store.columns[3].read(1), "restored".into());
    store
        .add(
            &schema,
            1,
            &Value::object([("old", Value::Undefined), ("v", Value::Undefined)]),
            false,
        )
        .unwrap();
    assert_eq!(store.columns[2].read(1), Value::Undefined);
    assert_eq!(store.columns[1].get(1, 1), 3.0);
    store.add(&schema, 1, &Value::Null, true).unwrap();
    assert_eq!(store.columns[0].read(1), 0.into());
    assert_eq!(store.columns[1].get(1, 1), 0.0);
    assert_eq!(store.columns[3].read(1), "restored".into());
    store.columns[2].write(3, &"a".into()).unwrap();
    store.columns[2].write(3, &"b".into()).unwrap();
    store.resize(10).unwrap();
    assert_eq!(store.columns[2].raw(3), Some(&"b".into()));
    assert_eq!(store.columns[2].raw(4), Some(&Value::Undefined));
    store.reset_for(1);
    assert_eq!(store.columns[2].raw(3), Some(&"b".into()));
    store.reset();
    assert_eq!(store.columns[2].raw(3), Some(&Value::Undefined));
    assert!(store.add(&schema, 11, &Value::Undefined, true).is_err());
}

#[test]
fn shadow_and_array_overrides_preserve_aliases_and_boundaries() {
    let mut array = Column::typed(NumericType::I8, Some(2), 2).unwrap();
    array.write(1, &"43".into()).unwrap();
    let live = array.read_live(1);
    let mut cell = Column::new(&FieldType::Object, 2).unwrap();
    cell.replace(0, live.clone()).unwrap();
    cell.write(0, &Value::array([9.into()])).unwrap();
    assert_eq!(array.get(1, 0), 9.0);
    assert_eq!(live.get("1"), Some(3.into()));
    assert_eq!(cell.read(0), live);
    let original = array.clone();
    array.write(1, &Value::Wtf16(vec![0x37, 0xd800])).unwrap();
    assert_eq!(original.get(1, 0), 9.0);
    assert_eq!(array.get(1, 0), 7.0);
    assert_eq!(array.get(1, 1), 0.0);
    assert_eq!(array.read(2), Value::Undefined);
    assert_eq!(array.zero_like().get(1, 0), 0.0);
    assert_eq!(cell.zero_like().read(0), Value::Undefined);
    assert!(
        array
            .write(1, &Value::object([("length", 3.into())]))
            .is_err()
    );
    array.write(1, &Value::Bool(true)).unwrap();
    array.write(1, &Node::Map(Vec::new()).into()).unwrap();
    assert_eq!(array.get(1, 0), 7.0);
    let mut flag = Column::new(&FieldType::Boolean, 1).unwrap();
    assert!(flag.is_boolean());
    assert_eq!(flag.read(1), Value::Bool(false));
    flag.write(1, &true.into()).unwrap();
    assert_eq!(flag.read(0), Value::Bool(false));
    flag.write(0, &2.into()).unwrap();
    assert_eq!(flag.number(0), 2.0);
    assert_eq!(flag.read_live(0), true.into());
}

#[test]
fn out_of_range_accessors_keep_dynamic_values_without_expanding_typed_storage() -> minecs::Result<()>
{
    let mut dynamic = Column::new(&FieldType::Object, 1)?;
    let mut scalar = Column::new(&FieldType::Number, 1)?;
    let mut fixed = Column::new(&FieldType::Fixed(Box::new(FieldType::Int16), 3), 1)?;
    for eid in [1, u32::MAX - 1] {
        let array: Value = Node::Typed(TypedArray::U8(vec![3, 4])).into();
        dynamic.write(eid, &array)?;
        dynamic.write(eid, &Value::array([9.into()]))?;
        assert_eq!(array.get("0"), Some(9.into()));
        assert_eq!(dynamic.read(eid), array);
        scalar.write(eid, &4.into())?;
        assert_eq!(scalar.read(eid), Value::Undefined);
        assert_eq!(
            fixed.write(eid, &array).unwrap_err(),
            "Cannot read properties of undefined (reading 'set')"
        );
    }
    assert_eq!(dynamic.capacity(), 1);
    dynamic.reset_for(1);
    assert_eq!(dynamic.read(1), Value::Undefined);
    assert_eq!(dynamic.read(u32::MAX - 1).get("1"), Some(4.into()));
    dynamic.reset();
    assert_eq!(dynamic.read(u32::MAX - 1), Value::Undefined);
    Ok(())
}
