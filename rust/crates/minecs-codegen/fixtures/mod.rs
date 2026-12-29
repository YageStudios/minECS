#[path = "../../minecs/examples/generated/schema.rs"]
mod movement;

use minecs::{Field, FieldType, Schema};
use std::path::{Path, PathBuf};

pub fn numeric() -> [Schema; 3] {
    use FieldType::*;
    [
        Schema::new("Packed")
            .field(Field::new("x", Float32).required())
            .field(Field::new("y", Int8).default_value(-7)),
        Schema::new("Precise")
            .field(Field::new("x", Number))
            .field(Field::new("y", Uint32)),
        Schema::new("Validated")
            .field(Field::new("x", Uint16))
            .field(Field::new("y", Int16))
            .field(Field::new("type", String).required()),
    ]
}

pub fn edge_cases() -> [Schema; 4] {
    use FieldType::*;
    [
        // Redefining a formerly dynamic property leaves its declaration in
        // place but puts its new typed column after the existing scalars.
        Schema::new("9\"🦀")
            .field(Field::new("match", String))
            .field(Field::new("hot-key", Float32).nullable())
            .field(Field::new("hot\"\\\nkey", Uint16).default_value(7))
            .field(Field::new("match", Int8).required()),
        Schema::new("Mixed")
            .field(Field::new("displayName", String).default_value("anon"))
            .field(Field::new("active", Boolean).required())
            .field(Field::new("amount", Uint32).nullable().default_value(42))
            .field(Field::new("gridData", Fixed(Box::new(Int16), 2)))
            .field(Field::new("payload", Object).nullable()),
        Schema::new("Tag"),
        Schema::new("Hidden").field(Field::new("_x", Number).required()),
    ]
}

pub fn bindings() -> minecs::Result<Vec<(PathBuf, String)>> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let movement = [
        movement::component("Velocity")?,
        movement::component("Position")?,
    ];
    let bench = [
        ("BenchPosition", ["x", "y"], 0),
        ("BenchVelocity", ["vx", "vy"], 0),
        ("BenchHealth", ["hp", "maxHp"], 100),
    ]
    .map(|(name, [x, y], value)| {
        Schema::new(name)
            .field(Field::new(x, FieldType::Number).default_value(value))
            .field(Field::new(y, FieldType::Number).default_value(value))
    });
    Ok(vec![
        (
            base.join("tests/generated/edge_cases.rs"),
            minecs_codegen::emit(&edge_cases())?,
        ),
        (
            base.join("../minecs/examples/generated/bench.rs"),
            minecs_codegen::emit(&bench)?,
        ),
        (
            base.join("../minecs/examples/generated/movement.rs"),
            minecs_codegen::emit(&movement)?,
        ),
        (
            base.join("../minecs-interop/src/numeric.rs"),
            minecs_codegen::emit(&numeric())?,
        ),
    ])
}
