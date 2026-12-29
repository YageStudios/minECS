//! Representative compiler output for Position, Velocity and MovementSystem.
//! This complete game has two names in UTF-16 sort order and two f64 columns each.
use minecs::{
    Access, ComponentHandle, Field, FieldHandle, FieldType, Registry, Result, Schema, System,
    SystemDescriptor, World,
};

struct Position;
struct Velocity;

const POSITION: ComponentHandle<Position> = ComponentHandle::new(0);
const VELOCITY: ComponentHandle<Velocity> = ComponentHandle::new(1);
const X: FieldHandle<f64> = FieldHandle::new(POSITION.id(), 0);
const Y: FieldHandle<f64> = FieldHandle::new(POSITION.id(), 1);
const VX: FieldHandle<f64> = FieldHandle::new(VELOCITY.id(), 0);
const VY: FieldHandle<f64> = FieldHandle::new(VELOCITY.id(), 1);

struct Movement;
impl System for Movement {
    fn run(&self, world: &mut World, entity: u32) -> Result<()> {
        let x = world.get(X, entity) + world.get(VX, entity);
        world.set(X, entity, x);
        let y = world.get(Y, entity) + world.get(VY, entity);
        world.set(Y, entity, y);
        Ok(())
    }
}

// A JS compound assignment evaluates the left value before the right operand.
fn sum_x(world: &mut World, a: u32, b: u32) {
    let result = world.get(X, a) + world.get(X, b);
    world.set(X, a, result);
}

fn main() -> Result<()> {
    let mut registry = Registry::new();
    for name in ["Velocity", "Position"] {
        registry.register(
            Schema::new(name)
                .field(Field::new("x", FieldType::Number).default_value(0))
                .field(Field::new("y", FieldType::Number).default_value(0)),
        )?;
    }
    let mut move_system = SystemDescriptor::new(
        "MovementSystem",
        vec!["Position".into(), "Velocity".into()],
        || Movement,
    );
    move_system.access = Access {
        reads: vec!["Position".into(), "Velocity".into()],
        writes: vec!["Position".into()],
    };
    registry.system(move_system)?;
    let mut world = registry.world()?;
    assert_eq!(world.component_id("Position")?, POSITION.id());
    assert_eq!(world.component_id("Velocity")?, VELOCITY.id());
    let player = world.add_entity()?;
    world.add_numbers(POSITION.id(), player, &[0., 0.])?;
    world.add_numbers(VELOCITY.id(), player, &[30., 30.])?;
    world.step()?;
    sum_x(&mut world, player, player);
    let other = world.add_entity()?;
    world.add_numbers(POSITION.id(), other, &[-1.5, 0.])?;
    sum_x(&mut world, player, other);
    world.step()?;
    assert_eq!(world.get(X, player), 88.5);
    assert_eq!(world.get(Y, player), 60.);
    println!("{}", world.snapshot().stringify()?);
    Ok(())
}
