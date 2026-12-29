use crate::values::Encoder;
use minecs::{Result, Value, World};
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
        for field in schema.store_indices() {
            let key = &schema.fields[field];
            let mut entries = Vec::new();
            let column = &world.component(cid)?.store.columns[field];
            for eid in 0..world.entity_cursor() {
                // A dynamic field can alias this exact fixed-array view.
                // Observation must neither create a new view nor mark it dirty.
                let value = match column.cached_view(eid) {
                    Some(view) => Value::Object(view.clone()),
                    None => world.read_raw(cid, eid, field)?,
                };
                entries.push(encoder.encode(&value));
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
        "frame":encoder.encode(&Value::Number(world.frame())),"cursor":world.entity_cursor(),"size":world.size(),"bitflag":world.bitflag(),
        "entities":world.entities(),"removed":world.removed(),"components":components,
        "queries":queries,"timing":timing
    }))
}
