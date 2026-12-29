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
