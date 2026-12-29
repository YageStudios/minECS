//! Native replay of the world, query, timing, and lockstep contracts in test/.
use minecs::*;

mod accessors;
mod deadids;
mod fuzz;
mod order;
mod queries;
mod sharing;
mod systems;

const MODES: [SerialMode; 3] = [SerialMode::Binary, SerialMode::Base64, SerialMode::Json];

fn spawn(world: &mut World, component: usize) -> Result<u32> {
    let eid = world.add_entity()?;
    world.add_component(component, eid, &Value::Undefined, true)?;
    Ok(eid)
}

fn assert_alive(world: &World) {
    for query in world.queries() {
        for &id in &query.members.dense {
            assert!(
                query.to_remove.has(id) || world.entity_exists(id),
                "dead id {id} in {} on frame {}",
                query.name,
                world.frame()
            );
        }
    }
}
