//! Representative output for the README's Position, Velocity and MovementSystem.
//! No name or property lookup is required in the inner loop.
use minecs::{Field, FieldHandle, FieldType, Result, Schema, World};

pub fn component(name: &str) -> Schema {
    Schema::new(name)
        .field(Field::new("x", FieldType::Number).default_value(0.0))
        .field(Field::new("y", FieldType::Number).default_value(0.0))
}

#[derive(Clone, Copy)]
pub struct Movement {
    x: FieldHandle<f64>,
    y: FieldHandle<f64>,
    vx: FieldHandle<f64>,
    vy: FieldHandle<f64>,
}

impl Movement {
    pub fn bind(world: &World) -> Result<Self> {
        let p = world.component_id("Position")?;
        let v = world.component_id("Velocity")?;
        Ok(Self {
            x: world.schema(p).handle(p, "x")?,
            y: world.schema(p).handle(p, "y")?,
            vx: world.schema(v).handle(v, "x")?,
            vy: world.schema(v).handle(v, "y")?,
        })
    }

    pub fn run(self, world: &mut World, entity: u32) {
        let x = world.get(self.x, entity) + world.get(self.vx, entity);
        world.set(self.x, entity, x);
        let y = world.get(self.y, entity) + world.get(self.vy, entity);
        world.set(self.y, entity, y);
    }
}

/// Lowering `a.x += b.x` reads both operands before writing. No distinct-id promise.
pub fn sum(world: &mut World, a: u32, b: u32, field: FieldHandle<f64>) {
    let next = world.get(field, a) + world.get(field, b);
    world.set(field, a, next);
}
