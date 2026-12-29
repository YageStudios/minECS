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
    fn binding(&mut self, world: &World, id: usize) -> Binding {
        if self.0.len() <= id {
            self.0.resize(id + 1, None);
        }
        *self.0[id].get_or_insert_with(|| Binding::resolve(world, id))
    }

    /// Lockstep cases with known layouts must fail if their bindings stop matching.
    /// Partial or invalid rows still use the generated constructor's validation path.
    pub fn add(
        &mut self,
        world: &mut World,
        id: usize,
        entity: u32,
        data: &Value,
        reset: bool,
        require_binding: bool,
    ) -> Result<()> {
        match self.binding(world, id) {
            Binding::Position(p) => p.add_value(world, entity, data, reset),
            Binding::Velocity(v) => v.add_value(world, entity, data, reset),
            Binding::Packed(p) => p.add_value(world, entity, data, reset),
            Binding::Precise(p) => p.add_value(world, entity, data, reset),
            Binding::Validated(v) => v.add_value(world, entity, data, reset),
            Binding::Dynamic if require_binding => Err(format!(
                "No generated binding for {}",
                world.schema(id).name
            )),
            Binding::Dynamic => world.add_component(id, entity, data, reset),
        }
    }

    /// The typed trace uses the emitted getters and setters. Read both operands as
    /// JS numbers before the destination setter narrows their sum, including a == b.
    pub fn sum(&mut self, world: &mut World, id: usize, field: &str, a: u32, b: u32) -> Result<()> {
        match (self.binding(world, id), field) {
            (Binding::Packed(p), "x") => {
                let next = p.get_x(world, a) + p.get_x(world, b);
                p.set_x(world, a, next);
            }
            (Binding::Packed(p), "y") => {
                let next = p.get_y(world, a) + p.get_y(world, b);
                p.set_y(world, a, next);
            }
            (Binding::Precise(p), "x") => {
                let next = p.get_x(world, a) + p.get_x(world, b);
                p.set_x(world, a, next);
            }
            (Binding::Precise(p), "y") => {
                let next = p.get_y(world, a) + p.get_y(world, b);
                p.set_y(world, a, next);
            }
            _ => {
                return Err(format!(
                    "No generated sum for {}.{field}",
                    world.schema(id).name
                ));
            }
        }
        Ok(())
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
    use serde_json::json;

    #[test]
    fn lockstep_operations_require_the_generated_layout_and_narrow_at_the_setter() -> Result<()> {
        let mut runner = crate::Runner::default();
        for op in [
            json!({"op":"registerComponent","name":"Packed","fields":{"x":"float32","y":"int8"}}),
            json!({"op":"registerComponent","name":"Precise","fields":{"x":"number","y":"uint32"}}),
            json!({"op":"registerComponent","name":"Unbound","fields":{"x":"number"}}),
            json!({"op":"createWorld","size":2}),
            json!({"op":"addEntity"}),
            json!({"op":"addEntity"}),
        ] {
            assert_eq!(runner.next(&op)?.get("error"), None, "{op}");
        }
        for (component, x, y) in [("Packed", 16_777_216., 64), ("Precise", 0.125, -1)] {
            for (entity, value) in [(0, x), (1, 1.)] {
                let op = json!({
                    "op":"addComponent", "generated":true, "requireBinding":true,
                    "component":component, "entity":entity, "data":{"x":value,"y":y}
                });
                assert_eq!(runner.next(&op)?.get("error"), None, "{op}");
            }
            for (field, other) in [("x", 1), ("y", 0)] {
                let op = json!({
                    "op":"sum", "generated":true, "component":component,
                    "entity":0, "other":other, "field":field
                });
                assert_eq!(runner.next(&op)?.get("error"), None, "{op}");
            }
        }
        let world = &runner.worlds[0].1;
        let packed = Packed::bind(world)?;
        let precise = Precise::bind(world)?;
        assert_eq!(packed.get_x(world, 0), 16_777_216.);
        assert_eq!(packed.get_y(world, 0), -128.);
        assert_eq!(precise.get_x(world, 0), 1.125);
        assert_eq!(precise.get_y(world, 0), 4_294_967_294.);

        // A transparent dynamic fallback would make the replay pass these invalid operations.
        let add = json!({
            "op":"addComponent", "generated":true, "requireBinding":true,
            "component":"Unbound", "entity":0, "data":{"x":1}
        });
        let sum = json!({
            "op":"sum", "generated":true, "component":"Unbound",
            "entity":0, "other":1, "field":"x"
        });
        assert_eq!(
            runner.next(&add)?["error"],
            "No generated binding for Unbound"
        );
        assert_eq!(
            runner.next(&sum)?["error"],
            "No generated sum for Unbound.x"
        );
        Ok(())
    }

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
                    .add(&mut world, id, eid, &Value::Undefined, true, false)
                    .is_err()
            );
            let data = Value::object([("payload", "valid".into())]);
            let name = world.schema(id).name.clone();
            assert_eq!(
                constructors
                    .add(&mut world, id, eid, &data, true, true)
                    .unwrap_err(),
                format!("No generated binding for {name}")
            );
            assert!(!world.has_component(id, eid));
            assert_eq!(
                constructors.sum(&mut world, id, "x", eid, eid).unwrap_err(),
                format!("No generated sum for {name}.x")
            );
            constructors.add(&mut world, id, eid, &data, true, false)?;
            assert_eq!(world.read(id, eid, 0)?, "valid".into());
        }
        Ok(())
    }
}
