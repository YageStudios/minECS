//! Exercise actual generated constructors and accessors from operation traces.
#[path = "../../minecs/examples/generated/game.rs"]
pub mod game;
/// Packed, precise and reserved-key constructor fixtures.
#[path = "numeric.rs"]
pub mod numeric;

use game::bindings::{Position, Velocity};
pub use game::{Movement, schema::component};
use minecs::{FieldHandle, Result, Value, World};
use numeric::{Packed, Precise, Validated};

/// One constructor cache per frozen operation-trace registry.
#[derive(Default)]
pub struct Constructors(Vec<Option<Binding>>);

#[derive(Clone, Copy)]
enum Binding {
    Position(Position),
    Velocity(Velocity),
    Packed(Packed),
    Precise(Precise),
    Validated(Validated),
    Dynamic,
}

impl Binding {
    fn resolve(world: &World, id: usize) -> Self {
        // A trace can register a different layout under a familiar name.
        // In that case only the runtime schema can validate the property bag.
        let matched = match world.schema(id).name.as_str() {
            "Position" => Position::bind(world).map(Self::Position),
            "Velocity" => Velocity::bind(world).map(Self::Velocity),
            "Packed" => Packed::bind(world).map(Self::Packed),
            "Precise" => Precise::bind(world).map(Self::Precise),
            "Validated" => Validated::bind(world).map(Self::Validated),
            _ => return Self::Dynamic,
        };
        matched.unwrap_or(Self::Dynamic)
    }
}

impl Constructors {
    /// Resolve each generated component once. Unknown layouts use the dynamic API.
    pub fn add(
        &mut self,
        world: &mut World,
        id: usize,
        entity: u32,
        data: &Value,
        reset: bool,
    ) -> Result<()> {
        if self.0.len() <= id {
            self.0.resize(id + 1, None);
        }
        let binding = *self.0[id].get_or_insert_with(|| Binding::resolve(world, id));
        match binding {
            Binding::Position(p) => p.add_value(world, entity, data, reset),
            Binding::Velocity(v) => v.add_value(world, entity, data, reset),
            Binding::Packed(p) => p.add_value(world, entity, data, reset),
            Binding::Precise(p) => p.add_value(world, entity, data, reset),
            Binding::Validated(v) => v.add_value(world, entity, data, reset),
            Binding::Dynamic => world.add_component(id, entity, data, reset),
        }
    }
}

/// Lowering a.x += b.x reads both operands before writing, including for equal entity ids.
pub fn sum(world: &mut World, a: u32, b: u32, field: FieldHandle<f64>) {
    let next = world.get(field, a) + world.get(field, b);
    world.set(field, a, next);
}

#[cfg(test)]
mod tests {
    use super::*;
    use minecs::{Field, FieldType, Registry, Schema};

    #[test]
    fn fallback_uses_the_actual_layout_even_for_a_familiar_name() -> Result<()> {
        let mut registry = Registry::new();
        for name in ["Packed", "Unrelated"] {
            registry.register(
                Schema::new(name).field(Field::new("payload", FieldType::String).required()),
            )?;
        }
        let mut world = registry.create_world(4, Default::default())?;
        let mut constructors = Constructors::default();
        let eid = world.add_entity()?;
        for id in 0..2 {
            assert!(
                constructors
                    .add(&mut world, id, eid, &Value::Undefined, true)
                    .is_err()
            );
            let data = Value::object([("payload", "valid".into())]);
            constructors.add(&mut world, id, eid, &data, true)?;
            assert_eq!(world.read(id, eid, 0)?, "valid".into());
        }
        Ok(())
    }
}
