//! A handwritten game loop that sends a baseline and an incremental update.
use minecs::{DeltaSerializer, Field, FieldType, Registry, Result, Schema, Value};

fn main() -> Result<()> {
    let mut registry = Registry::new();
    registry.register(
        Schema::new("Health")
            .field(Field::new("hp", FieldType::Uint16).default_value(100))
            .field(Field::new("label", FieldType::String).required()),
    )?;
    let alive = registry.define_query(&["Health"])?;
    let mut world = registry.world()?;
    let health = world.component_id("Health")?;
    let hp = world.schema(health).handle::<u16>(health, "hp")?;
    let entity = world.add_entity()?;
    let data = Value::object([("label", "Pilot".into())]);
    world.add_component(health, entity, &data, true)?;

    let mut sender = DeltaSerializer::new();
    let mut peer =
        registry.deserialize_binary(sender.serialize_view(&mut world)?, Default::default())?;
    alive.for_each(&mut world, |world, eid| {
        let remaining = world.get(hp, eid).saturating_sub(20);
        world.set(hp, eid, remaining);
        if remaining == 0 {
            world.remove_entity(eid)?;
        }
        Ok(())
    })?;
    world.step()?;
    peer.apply_delta(sender.serialize_view(&mut world)?)?;
    assert_eq!(peer.get(hp, entity), 80);
    assert_eq!(world.serialize_binary()?, peer.serialize_binary()?);
    println!("{}", peer.snapshot().stringify()?);
    Ok(())
}
