//! The native metadata shared by generation, the game and the trace adapter.
use minecs::{Field, FieldType, Result, Schema};

/// Match the movement fixture's registered TypeScript classes.
pub fn component(name: &str) -> Result<Schema> {
    if !matches!(name, "Position" | "Velocity") {
        return Err(format!("unknown generated component {name}"));
    }
    Ok(Schema::new(name)
        .field(Field::new("x", FieldType::Number).default_value(0.0))
        .field(Field::new("y", FieldType::Number).default_value(0.0)))
}
