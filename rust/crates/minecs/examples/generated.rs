//! Movement through bindings emitted by the minecs-codegen crate.
#[path = "generated/game.rs"]
pub mod game;

use game::{
    Movement,
    bindings::{Position, PositionRow, Velocity, VelocityRow},
    schema::component,
};
use minecs::{Access, Registry, Result, System, SystemDescriptor, World};
use std::cell::Cell;

#[derive(Default)]
struct MovementSystem(Cell<Option<Movement>>);

impl System for MovementSystem {
    fn run_all(&self, world: &mut World, query: usize) -> Result<()> {
        let movement = match self.0.get() {
            Some(movement) => movement,
            None => {
                let movement = Movement::bind(world)?;
                self.0.set(Some(movement));
                movement
            }
        };
        world.for_each(query, |world, entity| {
            movement.run(world, entity);
            Ok(())
        })
    }
}

// A JS compound assignment evaluates the left value before the right operand.
fn sum_x(position: Position, world: &mut World, a: u32, b: u32) {
    let result = position.get_x(world, a) + position.get_x(world, b);
    position.set_x(world, a, result);
}

fn main() -> Result<()> {
    let mut registry = Registry::new();
    for name in ["Velocity", "Position"] {
        registry.register(component(name)?)?;
    }
    let mut move_system = SystemDescriptor::new(
        "MovementSystem",
        vec!["Position".into(), "Velocity".into()],
        MovementSystem::default,
    );
    move_system.access = Access {
        reads: vec!["Position".into(), "Velocity".into()],
        writes: vec!["Position".into()],
    };
    registry.system(move_system)?;
    let mut world = registry.world()?;
    let p = Position::bind(&world)?;
    let v = Velocity::bind(&world)?;
    let player = world.add_entity()?;
    p.add(&mut world, player, PositionRow { x: 0., y: 0. })?;
    v.add(&mut world, player, VelocityRow { x: 30., y: 30. })?;
    world.step()?;
    sum_x(p, &mut world, player, player);
    let other = world.add_entity()?;
    p.add(&mut world, other, PositionRow { x: -1.5, y: 0. })?;
    sum_x(p, &mut world, player, other);
    world.step()?;
    assert_eq!(p.get_x(&world, player), 88.5);
    assert_eq!(p.get_y(&world, player), 60.);
    println!("{}", world.snapshot().stringify()?);
    Ok(())
}
