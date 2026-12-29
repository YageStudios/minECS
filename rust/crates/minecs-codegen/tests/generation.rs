//! Compile every emitted fixture and compare its bytes with fresh generation.
#[path = "../fixtures/mod.rs"]
mod fixtures;

/// Checked benchmark bindings in a separate compilation unit.
#[path = "../../minecs/examples/generated/bench.rs"]
pub mod bench;
/// Checked movement bindings in a separate compilation unit.
#[path = "../../minecs/examples/generated/movement.rs"]
pub mod movement;
/// Checked parity bindings in a separate compilation unit.
#[path = "../../minecs-interop/src/numeric.rs"]
pub mod numeric;
/// Exercise the inclusion style used in a Cargo build script.
pub mod edge {
    include!("generated/edge_cases.rs");
}

use edge::{Component9, Component9Row, Hidden, HiddenRow, Mixed, MixedRow, Tag, TagRow};
use minecs::{DeltaSerializer, Field, FieldType, Registry, Result, Schema, Value, WorldOptions};
use minecs_codegen::emit;

fn registry() -> Result<Registry> {
    let mut registry = Registry::new();
    // Neither the emitter's input order nor its own set of schemas is an ID contract.
    for schema in fixtures::numeric()
        .into_iter()
        .chain(fixtures::edge_cases())
    {
        registry.register(schema)?;
    }
    registry.register(Schema::new("0_before_everything"))?;
    Ok(registry)
}

#[test]
fn generated_sources_are_current() -> Result<()> {
    for (path, fresh) in fixtures::bindings()? {
        let saved = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        assert_eq!(saved, fresh, "regenerate bindings for {}", path.display());
    }
    Ok(())
}

#[test]
fn registry_order_names_and_literals_are_deterministic() -> Result<()> {
    let mut names = [
        "Self",
        "Ok",
        "Option",
        "Gear",
        "GearRow",
        "gear",
        "😀",
        "\u{e000}",
        "x\";\nunsafe { arbitrary_code() }\n//\u{202e}",
    ]
    .map(|name| {
        Schema::new(name)
            .field(Field::new("self", FieldType::Number))
            .field(Field::new("3", FieldType::Int32))
            .field(Field::new("?", FieldType::Uint8))
            .field(Field::new("!", FieldType::Float64))
    });
    let generated = emit(&names)?;
    names.reverse();
    assert_eq!(emit(&names)?, generated);
    assert!(generated.contains("struct ComponentSelf("));
    assert!(generated.contains("struct ComponentOk("));
    assert!(generated.contains("struct ComponentOption("));
    assert!(generated.contains("struct GearRow2("));
    assert!(generated.contains("struct Gear2("));
    assert!(generated.contains("pub field_self: f64"));
    assert!(generated.contains("pub field_3: f64"));
    assert!(generated.contains("pub field: f64"));
    assert!(generated.find(r"\u{1f600}").unwrap() < generated.find(r"\u{e000}").unwrap());
    assert!(!generated.contains('\u{202e}'));
    assert!(!generated.contains("\nunsafe"));
    let registry = registry()?;
    let mut explicit = registry.component_list().to_vec();
    explicit.reverse();
    assert_eq!(emit(registry.component_list())?, emit(&explicit)?);
    Ok(())
}

#[test]
fn invalid_codegen_input_is_rejected_before_emission() -> Result<()> {
    assert!(emit(&[])?.lines().all(|line| line.starts_with("//")));
    assert!(
        emit(&[Schema::new("Child").plain()])
            .unwrap_err()
            .contains("plain schema")
    );
    assert!(
        emit(&[Schema::new("Same"), Schema::new("Same")])
            .unwrap_err()
            .contains("duplicate")
    );
    Ok(())
}

#[test]
fn binding_checks_membership_layout_and_scalar_type() -> Result<()> {
    for schema in [
        Schema::new("WrongName"),
        Schema::new("Packed").field(Field::new("x", FieldType::Float32)),
        Schema::new("Packed")
            .field(Field::new("y", FieldType::Int8))
            .field(Field::new("x", FieldType::Float32)),
        Schema::new("Packed")
            .field(Field::new("x", FieldType::Float32))
            .field(Field::new("y", FieldType::Boolean)),
        Schema::new("Packed")
            .field(Field::new("x", FieldType::Float64))
            .field(Field::new("y", FieldType::Int8)),
    ] {
        let mut registry = Registry::new();
        registry.register(schema)?;
        let world = registry.create_world(4, WorldOptions::default())?;
        assert!(numeric::Packed::bind(&world).is_err());
    }
    Ok(())
}

#[test]
fn names_physical_order_aliasing_and_numeric_conversions() -> Result<()> {
    let mut w = registry()?.create_world(2, WorldOptions::default())?;
    let keys = Component9::bind(&w)?;
    assert_eq!(keys.id(), 1);
    assert_eq!(keys.handle_field_match().field, 2);
    assert_eq!(keys.handle_hot_key().field, 0);
    assert_eq!(keys.handle_hot_key_2().field, 1);
    let eid = w.add_entity()?;
    keys.add(
        &mut w,
        eid,
        Component9Row {
            field_match: 383.5,
            hot_key: 1. / 3.,
            hot_key_2: -1.5,
        },
    )?;
    assert_eq!(keys.get_field_match(&w, eid), 127.);
    assert_eq!(keys.get_hot_key(&w, eid), f64::from(1f32 / 3.));
    assert_eq!(keys.get_hot_key_2(&w, eid), 65_535.);
    let double = keys.get_field_match(&w, eid) + keys.get_field_match(&w, eid);
    keys.set_field_match(&mut w, eid, double);
    assert_eq!(w.get(keys.handle_field_match(), eid), -2i8);
    keys.set_hot_key(&mut w, eid, -0.);
    assert_eq!(keys.get_hot_key(&w, eid).to_bits(), (-0f64).to_bits());
    keys.set_hot_key_2(&mut w, eid, 65_537.8);
    assert_eq!(w.get(keys.handle_hot_key_2(), eid), 1u16);
    Ok(())
}

#[test]
fn generated_and_dynamic_rows_match_errors_mutations_recycling_and_wire() -> Result<()> {
    let r = registry()?;
    let mut generated = r.create_world(1, WorldOptions::default())?;
    let mut dynamic = r.create_world(1, WorldOptions::default())?;
    let keys = Component9::bind(&generated)?;
    let mut a = DeltaSerializer::new();
    let mut b = DeltaSerializer::new();
    assert_eq!(a.serialize(&mut generated)?, b.serialize(&mut dynamic)?);
    for (row, reset) in [
        (vec![("hot-key", 4.into())], true),
        (vec![("match", Value::Undefined)], true),
        (
            vec![
                ("match", 2.into()),
                ("hot-key", 9.into()),
                ("extra", 1.into()),
            ],
            true,
        ),
        (
            vec![
                ("hot\"\\\nkey", 17.into()),
                ("hot-key", Value::Null),
                ("match", 5.into()),
            ],
            true,
        ),
        (vec![("match", (-8).into())], false),
        (
            vec![
                ("match", 255.into()),
                ("hot-key", Value::Number(f64::NAN)),
                ("hot\"\\\nkey", 42.into()),
            ],
            true,
        ),
        (
            vec![
                ("match", (-257).into()),
                ("hot-key", (-0.).into()),
                ("hot\"\\\nkey", Value::Number(f64::INFINITY)),
            ],
            true,
        ),
    ] {
        assert_eq!(generated.add_entity()?, 0);
        assert_eq!(dynamic.add_entity()?, 0);
        let input = Value::object(row);
        let control = input.deep_clone();
        let expected = dynamic.add_component(keys.id(), 0, &control, reset);
        assert_eq!(keys.add_value(&mut generated, 0, &input, reset), expected);
        assert_eq!(input.stringify()?, control.stringify()?);
        assert_eq!(a.serialize(&mut generated)?, b.serialize(&mut dynamic)?);
        assert_eq!(generated.serialize_binary()?, dynamic.serialize_binary()?);
        generated.remove_entity(0)?;
        dynamic.remove_entity(0)?;
        assert_eq!(a.serialize(&mut generated)?, b.serialize(&mut dynamic)?);
    }
    Ok(())
}

#[test]
fn mixed_rows_preserve_defaults_validation_objects_and_views() -> Result<()> {
    let mut world = registry()?.create_world(2, Default::default())?;
    let m = Mixed::bind(&world)?;
    let first = world.add_entity()?;
    let payload = Value::object([("counter", 0.into())]);
    m.add(
        &mut world,
        first,
        MixedRow {
            display_name: "pilot".into(),
            amount: -1.5,
            active: true,
            grid_data: Value::array([65_537.into(), (-2).into()]),
            payload: payload.clone(),
        },
    )?;
    assert_eq!(m.get_amount(&world, first), 4_294_967_295.);
    assert!(m.get_active(&world, first));
    m.set_active(&mut world, first, false);
    assert!(!m.get_active(&world, first));
    assert!(payload.same(&m.get_payload(&mut world, first)?));
    m.set_payload(&mut world, first, &Value::Null)?;
    assert_eq!(m.get_payload(&mut world, first)?, Value::Null);
    let view = m.get_grid_data(&mut world, first)?;
    assert_eq!(view.get("0"), Some(1.into()));
    m.set_grid_data(&mut world, first, &Value::array([17.into()]))?;
    assert_eq!(view.get("0"), Some(17.into()));
    assert_eq!(view.get("1"), Some((-2).into()));

    let second = world.add_entity()?;
    let missing = Value::object([("amount", Value::Null)]);
    assert!(m.add_value(&mut world, second, &missing, true).is_err());
    assert_eq!(missing.get("displayName"), Some("anon".into()));
    assert!(!world.has_component(m.id(), second));
    let data = Value::object([("active", true.into()), ("amount", Value::Null)]);
    m.add_value(&mut world, second, &data, true)?;
    assert_eq!(m.get_display_name(&mut world, second)?, "anon".into());
    assert_eq!(m.get_amount(&world, second), 0.);
    Ok(())
}

#[test]
fn tag_unbound_key_and_reserved_declaration_use_dynamic_validation() -> Result<()> {
    let mut world = registry()?.create_world(2, Default::default())?;
    let eid = world.add_entity()?;
    let tag = Tag::bind(&world)?;
    tag.add(&mut world, eid, TagRow)?;
    assert!(world.has_component(tag.id(), eid));
    let hidden = Hidden::bind(&world)?;
    assert!(hidden.add(&mut world, eid, HiddenRow { x: 10. }).is_err());
    let validated = numeric::Validated::bind(&world)?;
    let missing = Value::object([("x", 1.into()), ("y", 2.into())]);
    assert!(
        validated
            .add_value(&mut world, eid, &missing, true)
            .is_err()
    );
    validated.add(
        &mut world,
        eid,
        numeric::ValidatedRow {
            x: -1.,
            y: 65_537.,
            field_type: "ok".into(),
        },
    )?;
    assert_eq!(validated.get_x(&world, eid), 65_535.);
    assert_eq!(validated.get_y(&world, eid), 1.);
    assert_eq!(
        validated.get_field_type(&mut world, eid)?,
        "Validated".into()
    );
    assert!(
        validated
            .set_field_type(&mut world, eid, &"new".into())
            .is_err()
    );
    Ok(())
}

#[test]
fn layout_checks_include_boolean_accessors_fixed_width_and_storage() -> Result<()> {
    for (name, replacement) in [
        // A numeric byte has the same physical width as the boolean it replaces.
        ("active", FieldType::Uint8),
        ("gridData", FieldType::Fixed(Box::new(FieldType::Int16), 3)),
        ("gridData", FieldType::Fixed(Box::new(FieldType::Int8), 2)),
        ("gridData", FieldType::Array(Box::new(FieldType::Int16))),
    ] {
        let mut registry = Registry::new();
        let [_, mut mixed, _, _] = fixtures::edge_cases();
        mixed.add_field(Field::new(name, replacement));
        registry.register(mixed)?;
        let world = registry.create_world(1, Default::default())?;
        assert!(Mixed::bind(&world).is_err());
    }
    Ok(())
}

#[test]
fn constructor_releases_input_before_entering_live_callbacks() -> Result<()> {
    use minecs::{System, SystemDescriptor, World};
    struct ObserveInput(Value);
    impl System for ObserveInput {
        fn init(&self, world: &mut World, eid: u32) -> Result<()> {
            let packed = numeric::Packed::bind(world)?;
            self.0.set("x", 77.into())?;
            packed.set_y(world, eid, 128.5);
            Ok(())
        }
    }
    let input = Value::object([("y", 2.into()), ("x", 0.1.into())]);
    let observed = input.clone();
    let mut registry = registry()?;
    registry.system(SystemDescriptor::new(
        "Observe",
        vec!["Packed".into()],
        move || ObserveInput(observed.clone()),
    ))?;
    let mut world = registry.create_world(1, Default::default())?;
    let eid = world.add_entity()?;
    let packed = numeric::Packed::bind(&world)?;
    packed.add_value(&mut world, eid, &input, true)?;
    assert_eq!(input.get("x"), Some(77.into()));
    assert_eq!(packed.get_x(&world, eid), f64::from(0.1f32));
    assert_eq!(packed.get_y(&world, eid), -128.);
    assert_eq!(world.get(packed.handle_y(), eid), -128i8);
    packed.set_x(&mut world, eid, 16_777_217.);
    assert_eq!(world.get(packed.handle_x(), eid), 16_777_216f32);
    Ok(())
}

#[test]
fn duplicate_and_invalid_insertions_do_not_inspect_the_input() -> Result<()> {
    let mut world = registry()?.create_world(2, WorldOptions::default())?;
    let packed = numeric::Packed::bind(&world)?;
    let eid = world.add_entity()?;
    packed.add(&mut world, eid, numeric::PackedRow { x: 4., y: 5. })?;
    let input = Value::object([("x", 1.into()), ("y", 2.into())]);
    let Value::Object(object) = &input else {
        unreachable!();
    };
    // Like a throwing JS getter, a live exclusive borrow catches accidental
    // reads before the world checks liveness and existing membership.
    let _guard = object.write();
    for (target, expected) in [
        (eid, Ok(())),
        (
            123,
            Err("minECS - entity does not exist in the world.".into()),
        ),
    ] {
        assert_eq!(
            world.add_component(packed.id(), target, &input, true),
            expected
        );
        assert_eq!(packed.add_value(&mut world, target, &input, true), expected);
    }
    assert_eq!(packed.get_x(&world, eid), 4.);
    assert_eq!(packed.get_y(&world, eid), 5.);
    Ok(())
}

#[test]
fn projected_numeric_inputs_write_through_once_even_on_failure() -> Result<()> {
    let mut world = registry()?.create_world(3, WorldOptions::default())?;
    let packed = numeric::Packed::bind(&world)?;
    for value in [0.25.into(), "bad".into(), Value::Null] {
        let source = Value::object([("calls", 0.into()), ("value", value.clone())]);
        let projection = minecs::Node::Projected {
            source: source.clone(),
            to_json: |source| {
                let calls = source.get("calls").unwrap().to_number()?;
                source.set("calls", (calls + 1.).into())?;
                Ok(source.get("value").unwrap())
            },
        };
        let data = Value::object([("x", projection.into()), ("y", 257.into())]);
        let eid = world.add_entity()?;
        let result = packed.add_value(&mut world, eid, &data, true);
        assert_eq!(source.get("calls"), Some(1.into()));
        assert_eq!(data.get("x"), Some(value));
        if eid == 0 {
            result?;
            assert!(world.has_component(packed.id(), eid));
            assert_eq!(packed.get_x(&world, eid), 0.25);
            assert_eq!(packed.get_y(&world, eid), 1.);
        } else {
            assert_eq!(
                result.unwrap_err(),
                format!("Invalid schema for component Packed on entity {eid}")
            );
            assert!(!world.has_component(packed.id(), eid));
            assert_eq!(packed.get_x(&world, eid), 0.);
            assert_eq!(packed.get_y(&world, eid), 0.);
        }
    }
    Ok(())
}

#[test]
fn precise_rows_bind_before_late_registration_and_track_writes() -> Result<()> {
    let r = registry()?;
    let options = WorldOptions {
        components: Some(vec![]),
        ..Default::default()
    };
    let mut live = r.create_world(2, options.clone())?;
    let mut peer = r.create_world(2, options)?;
    let precise = numeric::Precise::bind(&live)?;
    let eid = live.add_entity()?;
    assert!(!live.is_component_registered(precise.id()));
    precise.add(
        &mut live,
        eid,
        numeric::PreciseRow {
            x: 1.0000000000000002,
            y: -1.25,
        },
    )?;
    assert!(live.is_component_registered(precise.id()));
    assert_eq!(precise.get_x(&live, eid), 1.0000000000000002);
    assert_eq!(precise.get_y(&live, eid), 4_294_967_295.);
    let mut delta = DeltaSerializer::new();
    let initial = delta.serialize_view(&mut live)?;
    assert_eq!(
        peer.load_binary(initial).unwrap_err(),
        "minECS - component Precise is not registered in this world"
    );
    peer.register_component(precise.id())?;
    peer.load_binary(initial)?;
    precise.set_x(&mut live, eid, -0.0);
    precise.set_y(&mut live, eid, 4_294_967_297.75);
    peer.apply_delta(delta.serialize_view(&mut live)?)?;
    assert_eq!(
        peer.get(precise.handle_x(), eid).to_bits(),
        (-0f64).to_bits()
    );
    assert_eq!(peer.get(precise.handle_y(), eid), 1u32);
    Ok(())
}
