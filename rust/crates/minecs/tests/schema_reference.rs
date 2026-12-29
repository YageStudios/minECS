//! Same descriptors, add operations and coercions as schema-reference.mjs.
//! Numbers use raw DataView float64 bits so this also catches signed zero,
//! width changes, double rounding and NaN payload differences.
use minecs::{Field, FieldType, Node, Schema, Store, Value, string_to_enum};
use serde_json::{Value as Json, json};
use std::fmt::Write;

const NUMERIC: [&str; 9] = [
    "number", "int8", "uint8", "int16", "uint16", "int32", "uint32", "float32", "float64",
];

fn descriptor() -> Schema {
    use FieldType::*;
    let mut desc = Schema::new("Desc")
        .field(Field::new("text", String))
        .field(Field::new("entity", Entity).nullable())
        .field(Field::new("flag", Boolean).nullable());
    for name in NUMERIC {
        let mut field = Field::new(name, FieldType::from_name(name).unwrap());
        if name == "number" {
            field = field.nullable();
        }
        desc.add_field(field);
    }
    desc.field(Field::new("refs", Array(Box::new(Entity))))
        .field(Field::new("int64", Int64))
        .field(Field::new("uint64", Uint64))
        .field(Field::new("narrow", Fixed(Box::new(Float32), 3)))
        .field(Field::new("bits", Fixed(Box::new(Boolean), 2)))
        .field(Field::new("strings", Fixed(Box::new(String), 2)))
        .field(Field::new("numbers", Fixed(Box::new(Int64), 2)))
        .field(Field::new(
            "tag",
            Enum(vec![("First".into(), 0.0), ("Other".into(), 4.0)]),
        ))
        .field(Field::new("map", Map(Box::new(Number))))
}

fn reference() -> Json {
    serde_json::from_str(include_str!("schema-reference.json")).unwrap()
}

#[test]
fn enum_forward_and_reverse_keys() {
    let variants = [("First".into(), 0.0), ("Other".into(), 4.0)];
    let lookup = ["FIRST".into(), "4".into(), 0.into(), "missing".into()]
        .map(|input| string_to_enum(&input, &variants).to_json());
    assert_eq!(json!(lookup), reference()["enumLookup"]);
}

#[test]
fn physical_columns_and_reference_metadata() {
    let schema = descriptor();
    let store = Store::new(&schema, 16).unwrap();
    let columns = schema
        .fields
        .iter()
        .zip(&store.columns)
        .map(|(field, col)| {
            let (name, item) = match col.kind() {
                Some(kind) if col.is_fixed() => ("Array", Some(kind.name())),
                Some(kind) => (kind.name(), Some("Number")),
                None => ("Array", None),
            };
            json!([field.name, name, item])
        })
        .collect::<Vec<_>>();
    let expected = reference();
    assert_eq!(json!(columns), expected["columns"]);
    assert_eq!(
        json!(schema.entity_types().collect::<Vec<_>>()),
        expected["entityTypes"]
    );
}

fn show(value: &Value) -> Json {
    match value {
        Value::Undefined => json!("<undefined>"),
        Value::Number(n) if n.is_nan() => json!("NaN"),
        Value::Number(n) if n.is_infinite() => {
            json!(if *n < 0.0 { "-Infinity" } else { "Infinity" })
        }
        Value::Number(n) => json!(n.to_string()),
        Value::Object(object) => match &*object.read() {
            Node::Array(items) => json!(items.iter().map(show).collect::<Vec<_>>()),
            Node::Typed(items) => json!(items.values().iter().map(show).collect::<Vec<_>>()),
            _ => value.to_json(),
        },
        _ => value.to_json(),
    }
}

#[test]
fn validation_errors_and_values_left_behind() {
    use Value::{Null, Number, Undefined};
    let cases = [
        vec![("flag", Null), ("number", Null), ("entity", Null)],
        vec![
            ("flag", true.into()),
            ("number", Undefined),
            ("entity", Undefined),
        ],
        vec![
            ("entity", 1.25.into()),
            ("int64", Number(-0.0)),
            ("uint64", (-23.5).into()),
            ("refs", Value::array([3.5.into()])),
        ],
        vec![
            ("narrow", Value::array([Number(1.0 / 3.0), Number(-0.0)])),
            ("bits", Value::array([true.into(), false.into()])),
            (
                "strings",
                Value::array(["a".into(), "b".into(), "c".into()]),
            ),
            ("numbers", Value::array([2.into(), 3.into(), 4.into()])),
        ],
        vec![("tag", 4.into()), ("map", Value::object([("x", 1.into())]))],
        vec![("map", Value::object([("a", "1".into())]))],
        vec![("tag", 1.into())],
        vec![("missing", 1.into())],
        vec![
            ("number", Number(f64::NAN)),
            ("float32", Number(f64::INFINITY)),
            ("float64", Number(f64::NEG_INFINITY)),
        ],
        vec![
            ("uint16", 55.into()),
            (
                "narrow",
                Value::array([1.into(), 2.into(), 3.into(), 4.into()]),
            ),
        ],
    ];
    let schema = descriptor();
    let mut store = Store::new(&schema, 16).unwrap();
    let expected = reference();
    for (i, case) in cases.into_iter().enumerate() {
        let input = Value::object(case.iter().cloned());
        let error = store.add(&schema, i as u32, &input, true).err();
        let values: Vec<_> = case
            .iter()
            .map(|(name, _)| {
                let value = schema
                    .field_index(name)
                    .map_or(Undefined, |index| store.columns[index].read(i as u32));
                show(&value)
            })
            .collect();
        assert_eq!(
            json!({"error":error,"values":values}),
            expected["validation"][i],
            "case {i}"
        );
    }
}

#[test]
fn conversions_match_dataview_bits() {
    let mut inputs = [
        0.0,
        -0.0,
        1.0 / 3.0,
        -2.5,
        127.5,
        255.9,
        -256.9,
        65535.0,
        -65537.0,
        4_294_967_297.0,
        -8_589_934_595.0,
        1e100,
        f64::from_bits(1),
        9_007_199_254_740_991.0,
        f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
    ]
    .map(Value::Number)
    .to_vec();
    inputs.extend([
        Value::Undefined,
        Value::Null,
        true.into(),
        "0xff".into(),
        "0o123".into(),
        "-Infinity".into(),
        "abc".into(),
    ]);
    let expected = reference();
    let schema = descriptor();
    let mut store = Store::new(&schema, 1).unwrap();
    for name in NUMERIC {
        let col = &mut store.columns[schema.field_index(name).unwrap()];
        let mut observed = String::new();
        for input in &inputs {
            col.write(0, input).unwrap();
            write!(observed, "{:016x}", col.number(0).to_bits()).unwrap();
        }
        assert_eq!(
            observed,
            expected["conversions"][name].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn public_type_tables_match_the_reference_in_export_order() {
    use minecs::{
        ALT_NUMBER_TYPES, NumericType, TYPES, UNSIGNED_MAX, simple_to_bitecs, simple_to_type_key,
    };
    let expected = reference();
    assert_eq!(json!(UNSIGNED_MAX), expected["unsigned"]);
    assert_eq!(json!(ALT_NUMBER_TYPES), expected["alternates"]);
    let types = TYPES.map(|(key, kind)| {
        assert_eq!(NumericType::from_key(key), Some(kind));
        json!([key, kind.name(), kind.type_name()])
    });
    assert_eq!(json!(types), expected["types"]);
    let simple = ["number", "boolean"]
        .into_iter()
        .chain(ALT_NUMBER_TYPES)
        .filter_map(|name| {
            let key = simple_to_type_key(name)?;
            Some(json!([
                name,
                key,
                simple_to_bitecs(name).map(NumericType::name)
            ]))
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(simple), expected["simple"]);
    for name in ["unknown", "int64", "uint64", "Entity"] {
        assert_eq!(simple_to_type_key(name), None);
        assert_eq!(simple_to_bitecs(name), None);
    }
}

#[test]
fn decorator_order_controls_nullable_type_and_validation() {
    use FieldType::*;
    let child = Schema::new("Child").plain().field(Field::new("q", Number));
    let expected = reference();
    let fields = [
        ("number", Number, 1.into()),
        ("text", String, Value::Null),
        ("mixed", String, 7.into()),
        ("object", Object, Value::from_json(&json!({}))),
        ("target", Entity, 1.into()),
        ("targets", EntityArray, Value::array([])),
        ("entities", Array(Box::new(Entity)), Value::array([])),
        ("array", Array(Box::new(Number)), Value::array([])),
        (
            "fixed",
            Fixed(Box::new(Int8), 2),
            Value::array([1.into(), 2.into()]),
        ),
        (
            "nested",
            Nested(Box::new(child.clone())),
            Value::from_json(&json!({})),
        ),
        ("invalidNested", Nested(Box::new(child.clone())), 7.into()),
        (
            "children",
            Array(Box::new(Nested(Box::new(child)))),
            Value::array([]),
        ),
        ("map", Map(Box::new(Number)), Value::from_json(&json!({}))),
        ("invalidMap", Map(Box::new(Number)), "bad".into()),
        ("enum", Enum(vec![("Q".into(), 1.0)]), 1.into()),
        ("invalidEnum", Enum(vec![("Q".into(), 1.0)]), "bad".into()),
    ];
    for (name, kind, default) in fields {
        let mut observed = Vec::new();
        for above_type in [false, true] {
            for has_default in [false, true] {
                let mut field = Field::new("v", kind.clone());
                if has_default {
                    field = field.default_value(default.clone());
                }
                field = if above_type {
                    field.nullable()
                } else {
                    field.nullable_before_type()
                };
                let schema = Schema::new("Probe").field(field);
                let types = schema.json_schema()["properties"]["v"]["type"].clone();
                let accepts_null = schema
                    .validate(&Value::object([("v", Value::Null)]))
                    .is_ok();
                observed.push(json!([types, accepts_null, schema.defaults().is_some()]));
            }
        }
        assert_eq!(json!(observed), expected["nullable"][name], "{name}");
    }
}

#[test]
fn underscore_decorators_keep_literal_keys_and_required_order() {
    let mut cases = Vec::new();
    for order in ["absent", "before", "after"] {
        for required in [false, true] {
            for has_default in [false, true] {
                let mut field = Field::new("_z", FieldType::String);
                if has_default {
                    field = field.default_value("d");
                }
                if required {
                    field = field.required();
                }
                field = match order {
                    "before" => field.nullable_before_type(),
                    "after" => field.nullable(),
                    _ => field,
                };
                cases.push(Schema::new("Probe").field(field));
            }
        }
    }
    for literal_first in [true, false] {
        for kind in [
            FieldType::Number,
            FieldType::Array(Box::new(FieldType::Number)),
        ] {
            let literal = Field::new("_z", FieldType::String)
                .required()
                .nullable_before_type();
            let typed = Field::new("__z", kind).default_value(1);
            let schema = Schema::new("Probe");
            cases.push(if literal_first {
                schema.field(literal).field(typed)
            } else {
                schema.field(typed).field(literal)
            });
        }
    }
    let expected = reference();
    assert_eq!(cases.len(), expected["hidden"].as_array().unwrap().len());
    for (i, schema) in cases.into_iter().enumerate() {
        let columns = schema.fields.iter().map(|f| &f.name).collect::<Vec<_>>();
        let metadata = schema.json_schema();
        let properties = &metadata["properties"];
        let names = properties.as_object().unwrap().keys().collect::<Vec<_>>();
        let valid = [
            json!({}),
            json!({"z": "v"}),
            json!({"_z": null}),
            json!({"z": null}),
            json!({"z":"v", "_z":null}),
            json!({"_z":1}),
            json!({"_z":[1]}),
        ]
        .map(|input| schema.validate(&Value::from_json(&input)).is_ok());
        let observed = json!([
            columns,
            names,
            properties["_z"]["type"],
            metadata["required"],
            valid
        ]);
        assert_eq!(observed, expected["hidden"][i], "probe {i}");
    }
}

#[test]
fn component_type_validation_raw_columns_and_resets() -> minecs::Result<()> {
    use FieldType::*;
    let expected = reference();
    let mut registry = minecs::Registry::new();
    for (name, kind) in [
        ("Text", String),
        ("Object", Object),
        ("Enum", Enum(vec![("First".to_owned(), 1.0)])),
        ("Number", Number),
        ("DefaultNumber", Number),
        ("Bool", Boolean),
        ("Fixed", Fixed(Box::new(Int8), 2)),
    ] {
        let mut field = Field::new("type", kind);
        if name == "DefaultNumber" {
            field = field.default_value(44);
        }
        let schema = Schema::new(name).field(field);
        let valid = [
            json!({}),
            json!({"type":"text"}),
            json!({"type":1}),
            json!({"type":null}),
            json!({"type":false}),
            json!({"type":[1]}),
            json!({"type":{}}),
        ]
        .map(|input| schema.validate(&Value::from_json(&input)).is_ok());
        let types = &schema.json_schema()["properties"]["type"]["type"];
        assert_eq!(types, &expected["reserved"][name][0], "{name}");
        assert_eq!(json!(valid), expected["reserved"][name][1], "{name}");
        registry.register(schema)?;
    }

    let mut world = registry.create_world(4, Default::default())?;
    let eid = world.add_entity()?;
    for name in ["Number", "DefaultNumber", "Bool", "Fixed"] {
        let id = world.component_id(name)?;
        world.add_component(id, eid, &Value::Undefined, true)?;
        let raw = |w: &minecs::World| show(&w.read_raw(id, eid, 0).unwrap());
        let values = &expected["reserved"][name];
        assert_eq!(raw(&world), values[2], "{name}");
        if name == "Fixed" {
            world.set_element(id, eid, 0, 0, 77.0);
            world.set_element(id, eid, 0, 1, 78.0);
        } else {
            world.set_number(id, eid, 0, 77.0);
        }
        assert_eq!(world.read(id, eid, 0)?, name.into());
        assert!(world.write(id, eid, 0, &100.into()).is_err());
        assert_eq!(
            world.snapshot_component(id, eid)?.to_json(),
            json!({"type":name})
        );
        let mut copy = registry.create_world(4, Default::default())?;
        copy.load_json(&world.serialize_json()?)?;
        assert_eq!(raw(&copy), values[3], "{name} JSON");
        copy.load_binary(&world.serialize_binary()?)?;
        assert_eq!(raw(&copy), values[4], "{name} binary");
        world.remove_component(id, eid)?;
        world.add_component(id, eid, &Value::Undefined, true)?;
        assert_eq!(raw(&world), values[5], "{name} re-add");
    }
    Ok(())
}
