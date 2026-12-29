//! The downstream synchronization check in YageStudios/yage at e0be865.
use minecs::{Result, Value, World};

pub fn hash_world_state(world: &mut World) -> Result<String> {
    let state = world.serialize_json()?;
    // Keep key positions and any emitted queryOrder, just like the object spread in StateHash.ts.
    state.set("queryMap", Value::object([] as [(&str, Value); 0]))?;
    state.set("dirtyQueries", Value::array([]))?;
    let mut a = 0x811c9dc5_u32;
    let mut b = 0x9747b28c_u32;
    for byte in state.stringify()?.bytes() {
        a = (a ^ u32::from(byte)).wrapping_mul(0x01000193);
        b = (b ^ u32::from(byte)).wrapping_mul(0x85ebca6b);
    }
    Ok(format!("{a:08x}{b:08x}"))
}
