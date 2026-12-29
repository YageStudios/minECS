use crate::values::Encoder;
use minecs::{Result, World};
use serde_json::{Map, Value as Json, json};

pub fn observe(world: &World) -> Result<Json> {
    let mut encoder = Encoder::default();
    let mut components = Vec::new();
    for &cid in world.component_list() {
        let (generation, bitflag) = world.component_layout(cid);
        let members = (0..world.entity_cursor())
            .filter(|&eid| world.has_component(cid, eid))
            .collect::<Vec<_>>();
        let mut values = Map::new();
        let schema = world.schema(cid);
        for (field, key) in schema.fields.iter().enumerate() {
            let mut entries = Vec::new();
            for eid in 0..world.entity_cursor() {
                // Avoid dirty marks from accessor reads, including dead slots.
                entries.push(encoder.encode(&world.read_raw(cid, eid, field)?));
            }
            values.insert(key.name.clone(), Json::Array(entries));
        }
        components.push(json!({
            "name":schema.name,"generation":generation,"bitflag":bitflag,
            "members":members,"values":values
        }));
    }
    let queries = world
        .queries()
        .iter()
        .map(|query| {
            json!({
                "name":query.query_key,
                "generations":query.generations,
                "masks":query.masks,
                "entities":query.members.dense,
                "pending":query.to_remove.dense,
                "dirty":query.dirty
            })
        })
        .collect::<Vec<_>>();
    let timing = world.timing().map(|t| {
        t.systems
            .iter()
            .map(|s| json!([s.name, s.total_calls]))
            .collect::<Vec<_>>()
    });
    Ok(json!({
        "frame":world.frame(),"cursor":world.entity_cursor(),"size":world.size(),"bitflag":world.bitflag(),
        "entities":world.entities(),"removed":world.removed(),"components":components,
        "queries":queries,"timing":timing
    }))
}
