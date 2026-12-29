//! A generated-style system body shared with the trace runner.
/// Machine-generated component bindings.
#[path = "movement.rs"]
pub mod bindings;
#[path = "schema.rs"]
pub mod schema;

use bindings::{Position, Velocity};
use minecs::{Result, World};

/// Per-registry coordinates for the movement system.
#[derive(Clone, Copy)]
pub struct Movement {
    /// Destination position component.
    pub position: Position,
    /// Source velocity component.
    pub velocity: Velocity,
}

impl Movement {
    /// Resolve both names after registration, outside the per-entity loop.
    pub fn bind(world: &World) -> Result<Self> {
        Ok(Self {
            position: Position::bind(world)?,
            velocity: Velocity::bind(world)?,
        })
    }

    /// Execute the two source assignments in order.
    pub fn run(self, world: &mut World, entity: u32) {
        let p = self.position;
        let v = self.velocity;
        let x = p.get_x(world, entity) + v.get_x(world, entity);
        p.set_x(world, entity, x);
        let y = p.get_y(world, entity) + v.get_y(world, entity);
        p.set_y(world, entity, y);
    }
}
