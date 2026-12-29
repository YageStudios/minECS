//! Component descriptors, field metadata, generated handles and validation.
use minecs::{
    ComponentHandle, Field, FieldType, Node, NumericType, Registry, Schema, Store, TypedArray,
    Value, enum_to_string, is_query, string_to_enum,
};
use serde_json::json;

fn data(value: serde_json::Value) -> Value {
    Value::from_json(&value)
}

#[test]
fn names_categories_duplicate_registration_and_freezing() {
    let mut registry = Registry::new();
    let original = Schema::new("RenamedWidget")
        .category(7)
        .field(Field::new("_hidden", FieldType::Number).default_value(0));
    registry.register(original.clone()).unwrap();
    registry
        .register(Schema::new("RenamedWidget").field(Field::new("other", FieldType::String)))
        .unwrap();
    let found = registry.get_component_by_type("RenamedWidget").unwrap();
    assert_eq!(found, &original);
    assert_eq!(found.category, 7.0);
    assert!(registry.get_component_by_type("absent").is_none());
    assert_eq!(found.field_index("hidden"), Some(0));
    let mut world = registry.world().unwrap();
    let eid = world.add_entity().unwrap();
    let cid = world.component_id("RenamedWidget").unwrap();
    world
        .add_component(cid, eid, &data(json!({"hidden":42})), true)
        .unwrap();
    assert_eq!(world.number(cid, eid, 0), 42.0);
    assert!(
        registry
            .register(Schema::new("Later"))
            .unwrap_err()
            .contains("Cannot define a component")
    );
    registry.register(original).unwrap();
}

#[test]
fn enum_helpers_and_query_shape() {
    let variants = vec![
        ("Red".to_owned(), 0.0),
        ("Green".into(), 1.0),
        ("Blue".into(), 2.0),
    ];
    assert_eq!(string_to_enum(&"red".into(), &variants), 0.into());
    assert_eq!(string_to_enum(&"GREEN".into(), &variants), 1.into());
    assert_eq!(string_to_enum(&2.into(), &variants), 2.into());
    assert_eq!(
        string_to_enum(&Value::Undefined, &variants),
        Value::Undefined
    );
    assert_eq!(string_to_enum(&"?".into(), &variants), "?".into());
    assert_eq!(enum_to_string(2.0, &variants), Some("Blue"));
    assert_eq!(enum_to_string(999.0, &variants), None);
    assert!(is_query(&data(json!({"toRemove":[]}))));
    assert!(!is_query(&data(json!({}))));
    assert!(!is_query(&Value::object([("toRemove", Value::Undefined)])));
    let schema = Schema::new("Color").field(Field::new("color", FieldType::Enum(variants)));
    let meta = schema.json_schema();
    let color = &meta["properties"]["color"];
    assert_eq!(
        color["options"]["enum_titles"],
        json!(["Red", "Green", "Blue"])
    );
    assert_eq!(color["enum"], json!([0.0, 1.0, 2.0]));
    schema.validate(&data(json!({"color":2}))).unwrap();
    assert!(schema.validate(&data(json!({"color":"Blue"}))).is_err());
}

#[test]
fn generated_metadata_preserves_required_order_and_merges_scalar_types() {
    let schema = Schema::new("Fields")
        .field(
            Field::new("name", FieldType::String)
                .nullable()
                .nullable()
                .default_value(Value::Null),
        )
        .field(Field::new("count", FieldType::Int16).required().required())
        .field(
            Field::new("mixed", FieldType::String)
                .default_value(42)
                .or_type(FieldType::Boolean)
                .or_type(FieldType::Float32),
        )
        .field(Field::new("where", FieldType::Entity))
        .field(Field::new("more", FieldType::EntityArray))
        .field(Field::new(
            "list",
            FieldType::Array(Box::new(FieldType::Float32)),
        ))
        .field(Field::new("optional", FieldType::Any).default_value(Value::Null));
    let meta = schema.json_schema();
    assert_eq!(meta["type"], "object");
    assert_eq!(meta["additionalProperties"], false);
    assert_eq!(meta["$comment"], "Fields");
    assert_eq!(
        meta["required"],
        json!(["name", "count", "mixed", "optional"])
    );
    let fields = &meta["properties"];
    assert_eq!(fields["name"]["type"], json!(["string", "null"]));
    assert_eq!(fields["count"]["type"], "number");
    assert_eq!(
        fields["mixed"]["type"],
        json!(["string", "number", "boolean"])
    );
    assert_eq!(fields["optional"], json!({"default":null}));
    assert_eq!(
        fields["list"],
        json!({"type":"array","items":{"type":"number"}})
    );
    assert_eq!(fields["more"], fields["list"]);
    assert_eq!(
        schema.entity_types().collect::<Vec<_>>(),
        vec!["where", "more"]
    );
    assert_eq!(schema.fields[0].name, "count");
    assert!(schema.defaults().is_none());
    let input = data(json!({"count":2}));
    schema.validate(&input).unwrap();
    assert_eq!(
        input.to_json(),
        json!({"count":2,"name":null,"mixed":42,"optional":null})
    );
    assert!(schema.validate(&data(json!({"count":true}))).is_err());
    assert!(
        schema
            .validate(&data(json!({"count":2,"unknown":0})))
            .is_err()
    );
    assert!(schema.validate(&data(json!({"count":2,"type":1}))).is_err());
    assert!(
        schema
            .validate(&data(json!({"count":2,"type":"override"})))
            .is_ok()
    );
    assert_eq!(Schema::new("Tag").json_schema(), false);
    assert_eq!(Schema::new("Empty").plain().json_schema()["type"], "object");
}

#[test]
fn declaration_order_is_independent_of_column_order() {
    let parent = Schema::new("Parent")
        .field(Field::new("a", FieldType::String))
        .field(Field::new("x", FieldType::Number))
        .field(Field::new("y", FieldType::Boolean));
    let mut child = parent.clone();
    child.name = "Child".into();
    child.add_field(Field::new("y", FieldType::String));
    child.add_field(Field::new("5", FieldType::Number));
    child.add_field(Field::new("2", FieldType::String));
    child.add_field(Field::new("1", FieldType::Uint8));
    child.add_field(Field::new("01", FieldType::Uint8));
    assert_eq!(
        child
            .declared_fields()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["1", "2", "5", "a", "x", "y", "01"]
    );
    assert_eq!(
        child
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["1", "5", "x", "01", "2", "a", "y"]
    );
    assert_eq!(
        parent
            .declared_fields()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "x", "y"]
    );
    assert_eq!(parent.json_schema()["properties"]["y"]["type"], "boolean");
    assert_eq!(child.json_schema()["properties"]["y"]["type"], "string");
}

#[test]
fn required_keys_bind_across_declarations_in_decorator_order() {
    let mut schema = Schema::new("Probe");
    for key in ["x", "5", "1", "_v", "_w"] {
        schema.add_field(Field::new(key, FieldType::String).required());
    }
    let complete = data(json!({"x":"a","5":"b","1":"c","_v":1,"_w":2}));
    schema.add_field(Field::new("__w", FieldType::Number));
    assert!(schema.validate(&complete).is_err());
    schema.add_field(Field::new("__v", FieldType::Number));
    schema.validate(&complete).unwrap();
    assert!(
        schema
            .validate(&data(json!({"x":"a","5":"b","1":"c","_v":1})))
            .is_err()
    );
    let metadata = schema.json_schema();
    assert_eq!(metadata["required"], json!(["x", "5", "1", "_v", "_w"]));
    assert_eq!(
        schema
            .declared_fields()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["1", "5", "x", "v", "w", "_w", "_v"]
    );
}

#[test]
fn plain_nested_type_is_a_regular_property_in_declaration_order() {
    let child = Schema::new("Child")
        .field(Field::new("a", FieldType::String))
        .field(Field::new("type", FieldType::String).required())
        .field(Field::new("b", FieldType::String))
        .field(Field::new("3", FieldType::String))
        .field(Field::new("n", FieldType::Number));
    let names = |schema: &Schema| {
        schema
            .declared_fields()
            .map(|f| f.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&child), ["3", "a", "type", "b", "n"]);
    assert_eq!(child.field_index("type"), None);
    let child = child.plain();
    assert_eq!(names(&child), ["3", "a", "type", "b", "n"]);
    assert_eq!(child.field_index("type"), Some(3));
    let parent =
        Schema::new("Parent").field(Field::new("child", FieldType::Nested(Box::new(child))));
    assert!(parent.validate(&data(json!({"child":{}}))).is_err());
    assert!(parent.validate(&data(json!({"child":{"type":1}}))).is_err());
    parent
        .validate(&data(json!({"child":{"type":"ok"}})))
        .unwrap();
}

#[test]
fn generated_rows_respect_unbound_requirements_and_read_only_component_type() -> minecs::Result<()>
{
    let mut registry = Registry::new();
    registry.register(
        Schema::new("Typed")
            .field(Field::new("type", FieldType::Number))
            .field(Field::new("x", FieldType::Number)),
    )?;
    registry
        .register(Schema::new("Hidden").field(Field::new("_n", FieldType::Number).required()))?;
    registry.register(
        Schema::new("Required")
            .field(Field::new("type", FieldType::String).required())
            .field(Field::new("x", FieldType::Number)),
    )?;
    let mut world = registry.create_world(4, Default::default())?;
    let e = world.add_entity()?;
    for name in ["Hidden", "Required"] {
        let id = world.component_id(name)?;
        assert_eq!(
            world.add_numbers(id, e, &[8.0]).unwrap_err(),
            format!("Invalid schema for component {name} on entity 0")
        );
        assert!(!world.has_component(id, e));
    }
    let id = world.component_id("Typed")?;
    world.add_numbers(id, e, &[12.0, 8.0])?;
    let a = world.accessor(id, e)?;
    assert_eq!(world.read_raw(id, e, 0)?, 0.into());
    assert_eq!(a.read_named(&mut world, "type")?, "Typed".into());
    assert_eq!(a.read_named(&mut world, "missing")?, Value::Undefined);
    assert_eq!(
        a.snapshot(&mut world)?.stringify()?,
        r#"{"x":8,"type":"Typed"}"#
    );
    assert_eq!(
        a.write_named(&mut world, "type", &12.into()).unwrap_err(),
        "Cannot assign to read only property 'type' of object '#<Object>'"
    );
    a.write_named(&mut world, "x", &10.into())?;
    assert_eq!(a.read_named(&mut world, "x")?, 10.into());
    Ok(())
}

#[test]
fn nested_arrays_and_maps_have_schema_defaults_and_strict_properties() {
    let inner = Schema::new("Inner")
        .plain()
        .field(Field::new("id", FieldType::Number).required())
        .field(Field::new("s", FieldType::String).default_value("ok"))
        .field(Field::new("x", FieldType::Float32).default_value(3));
    let nested = FieldType::Nested(Box::new(inner));
    let complex = Schema::new("Complex")
        .field(Field::new("item", nested.clone()).nullable())
        .field(Field::new(
            "items",
            FieldType::Array(Box::new(nested.clone())),
        ))
        .field(Field::new("map", FieldType::Map(Box::new(nested))))
        .field(Field::new(
            "values",
            FieldType::Map(Box::new(FieldType::Float32)),
        ));
    let metadata = complex.json_schema();
    let properties = &metadata["properties"];
    let children = &properties["items"]["items"];
    assert_eq!(children["additionalProperties"], false);
    assert_eq!(children["required"], json!(["id", "s", "x"]));
    assert_eq!(children, &properties["map"]["patternProperties"][".*"]);
    assert_eq!(
        properties["values"]["patternProperties"][".*"]["type"],
        "number"
    );
    let input = data(
        json!({"item":{"id":5},"items":[{"id":7}],"map":{"a":{"id":9}},"values":{"pi":3.125}}),
    );
    complex.validate(&input).unwrap();
    let expected = json!({"item":{"id":5,"s":"ok","x":3},"items":[{"id":7,"s":"ok","x":3}],
        "map":{"a":{"id":9,"s":"ok","x":3}},"values":{"pi":3.125}});
    assert_eq!(input.to_json(), expected);
    assert_eq!(input.to_json().to_string(), expected.to_string());
    for invalid in [
        json!({"item":{"id":4,"type":"unexpected"}}),
        json!({"item":{}}),
        json!({"items":[null]}),
        json!({"map":{"x":{"id":"no"}}}),
        json!({"values":{"x":"text"}}),
        json!({"values":[]}),
        json!({"items":{}}),
        json!({"map":42}),
    ] {
        assert!(complex.validate(&data(invalid)).is_err());
    }
    assert!(complex.validate(&data(json!({"item":null}))).is_ok());
    assert!(complex.validate(&data(json!({}))).is_ok());
}

#[test]
fn overrides_defaults_conversion_and_reset() {
    let schema = Schema::new("Options")
        .field(Field::new("n", FieldType::Number).default_value(1))
        .field(Field::new("data", FieldType::Object).default_value(data(json!({"nested":{"x":3}}))))
        .field(
            Field::new("v", FieldType::Fixed(Box::new(FieldType::Float32), 3))
                .default_value(data(json!([2, 3]))),
        )
        .field(Field::new(
            "numbers",
            FieldType::Array(Box::new(FieldType::Number)),
        ));
    let mut store = Store::new(&schema, 8).unwrap();
    let a = data(json!({}));
    let b = Value::object([("n", Value::Undefined)]);
    for (eid, input) in [&a, &b, &Value::Undefined, &Value::Null]
        .into_iter()
        .enumerate()
    {
        store.add(&schema, eid as u32, input, true).unwrap();
        assert_eq!(store.columns[0].number(eid as u32), 1.0);
        assert_eq!(store.columns[1].get(eid as u32, 1), 3.0);
        assert_eq!(store.columns[1].get(eid as u32, 2), 0.0);
    }
    assert_eq!(a.to_json(), json!({}));
    assert_eq!(b.get("n"), Some(1.into()));
    store.columns[2]
        .read(0)
        .get("nested")
        .unwrap()
        .set("x", 8.into())
        .unwrap();
    assert_eq!(
        store.columns[2].read(1).to_json(),
        json!({"nested":{"x":3}})
    );
    let typed: Value = Node::Typed(TypedArray::F32(vec![4.0, 5.0, 6.0])).into();
    let input = Value::object([
        ("v", typed.clone()),
        ("numbers", typed.clone()),
        ("data", typed.clone()),
    ]);
    store.add(&schema, 4, &input, true).unwrap();
    typed.set("0", 99.into()).unwrap();
    assert_eq!(store.columns[1].get(4, 0), 4.0);
    assert_eq!(store.columns[2].read(4), typed);
    assert_eq!(store.columns[3].read(4).to_json(), json!([4, 5, 6]));
    assert_eq!(input.get("v"), Some(typed));
    assert!(input.get("n").is_none());
    let projection = Value::from(Node::Projected {
        source: 5.into(),
        to_json: |v| Ok(Value::object([("id", v.clone())])),
    });
    let overrides = Value::object([("data", projection)]);
    store.add(&schema, 5, &overrides, true).unwrap();
    assert_eq!(overrides.get("data").unwrap().to_json(), json!({"id":5}));
    assert_eq!(store.columns[2].read(5).to_json(), json!({"id":5}));
}

#[test]
fn typed_handles_cover_correct_columns_only() {
    struct Position;
    let component = ComponentHandle::<Position>::new(7);
    let duplicate = component;
    assert_eq!(duplicate.id(), 7);
    let schema = Schema::new("Position")
        .field(Field::new("x", FieldType::Number))
        .field(Field::new("flag", FieldType::Boolean))
        .field(Field::new(
            "v",
            FieldType::Fixed(Box::new(FieldType::Float64), 2),
        ))
        .field(Field::new("t", FieldType::String));
    assert_eq!(schema.handle::<f64>(component.id(), "x").unwrap().field, 0);
    assert_eq!(schema.handle::<bool>(7, "flag").unwrap().field, 1);
    assert!(schema.handle::<u8>(7, "flag").is_err());
    assert!(schema.handle::<f32>(7, "x").is_err());
    assert!(schema.handle::<f64>(7, "v").is_err());
    assert!(schema.handle::<f64>(7, "t").is_err());
    assert!(schema.handle::<f64>(7, "missing").is_err());
    assert_eq!(FieldType::from_name("Entity"), Some(FieldType::Entity));
    assert_eq!(
        FieldType::from_name("EntityArray"),
        Some(FieldType::EntityArray)
    );
    assert_eq!(FieldType::from_name("int64"), Some(FieldType::Int64));
    assert_eq!(FieldType::from_name("uint64"), Some(FieldType::Uint64));
    assert_eq!(FieldType::from_name("unknown"), None);
    assert_eq!(
        FieldType::from_name("number").unwrap().numeric(),
        Some(NumericType::F64)
    );
    for name in ["string", "object", "boolean"] {
        assert_eq!(FieldType::from_name(name).unwrap().schema_type(), name);
    }
}

#[test]
fn generated_scalar_handles_support_same_entity_read_then_write() {
    fn round_trip<T: minecs::Scalar + std::fmt::Debug + PartialEq>(kind: FieldType, value: T) {
        let schema = Schema::new("A").field(Field::new("x", kind));
        let mut registry = Registry::new();
        registry.register(schema).unwrap();
        let mut world = registry.world().unwrap();
        let a = world.add_entity().unwrap();
        let b = world.add_entity().unwrap();
        world.add_component(0, a, &Value::Undefined, true).unwrap();
        world.add_component(0, b, &Value::Undefined, true).unwrap();
        let handle = world.schema(0).handle::<T>(0, "x").unwrap();
        let alias = handle;
        world.set(handle, a, value);
        assert_eq!(world.get(alias, a), value);
        world.set(alias, a, world.get(handle, a));
        world.set(alias, b, world.get(handle, a));
        assert_eq!(world.get(handle, b), value);
        assert_eq!(world.get(handle, a), value);
    }
    round_trip(FieldType::Int8, i8::MIN);
    round_trip(FieldType::Uint8, u8::MAX);
    round_trip(FieldType::Int16, i16::MIN);
    round_trip(FieldType::Uint16, u16::MAX);
    round_trip(FieldType::Int32, i32::MIN);
    round_trip(FieldType::Uint32, u32::MAX);
    round_trip(FieldType::Float32, -1.0_f32 / 3.0);
    round_trip(FieldType::Number, 1.0_f64 / 3.0);
    round_trip(FieldType::Boolean, true);
}

#[test]
fn special_defaults_tag_rules_and_validation_failures() {
    let schema = Schema::new("Defaults")
        .field(Field::new("flag", FieldType::Boolean).default_value(true))
        .field(Field::new("zero", FieldType::Number).default_value(-0.0))
        .field(
            Field::new("typed", FieldType::Object)
                .default_value(Node::Typed(TypedArray::F64(vec![1.0, 2.0]))),
        )
        .field(Field::new("date", FieldType::String))
        .field(Field::new("children", FieldType::EntityArray))
        .field(Field::new(
            "data",
            FieldType::Map(Box::new(FieldType::Number)),
        ));
    let mut store = Store::new(&schema, 6).unwrap();
    let row = Value::object([
        ("date", Node::Date(0.0).into()),
        ("children", Value::array([2.into(), 3.into()])),
        ("data", Node::Typed(TypedArray::F32(vec![2.0])).into()),
    ]);
    store.add(&schema, 0, &row, true).unwrap();
    assert_eq!(row.get("date"), Some("1970-01-01T00:00:00.000Z".into()));
    assert_eq!(row.get("typed").unwrap().to_json(), json!({"0":1,"1":2}));
    assert_eq!(row.get("flag"), Some(true.into()));
    assert!(row.get("zero").unwrap().same(&0.into()));
    assert!(
        schema
            .validate(&Value::object([("data", Node::Map(vec![]).into())]))
            .is_ok()
    );
    assert!(
        schema
            .validate(&Value::object([("children", 42.into())]))
            .is_err()
    );
    assert!(schema.validate(&Value::array([1.into()])).is_err());
    for invalid in [
        "bad".into(),
        Value::array([1.into()]),
        Node::Typed(TypedArray::U8(vec![1])).into(),
        Value::object([("children", Value::array(["invalid".into()]))]),
    ] {
        assert_eq!(
            store.add(&schema, 1, &invalid, true).unwrap_err(),
            "Invalid schema for component Defaults on entity 1"
        );
    }
    let failed = Value::object([(
        "date",
        Node::Projected {
            source: Value::Null,
            to_json: |_| Err("projection failed".into()),
        }
        .into(),
    )]);
    assert_eq!(
        store.add(&schema, 1, &failed, true).unwrap_err(),
        "projection failed"
    );
    assert!(Schema::new("Tag").validate(&"anything".into()).is_ok());
    let bad =
        Schema::new("Bad").field(Field::new("n", FieldType::Number).default_value(f64::INFINITY));
    assert!(bad.defaults().is_none());
    assert!(
        Store::new(&bad, 1)
            .unwrap()
            .add(&bad, 0, &Value::Undefined, true)
            .is_err()
    );
}
