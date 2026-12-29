use crate::{
    string,
    values::{Encoder, decode},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use minecs::{DeltaSerializer, Result, SerialMode, SerializedWorld, Value, World};
use serde_json::{Value as Json, json};
use std::collections::HashMap;

enum Payload {
    Snapshot(SerializedWorld),
    JsonText(String),
}

#[derive(Default)]
pub struct Transport {
    payloads: HashMap<String, Payload>,
    serializers: HashMap<String, (String, DeltaSerializer)>,
    scratch: Vec<u8>,
}

impl Transport {
    pub fn create(&mut self, name: &str, world: &str) {
        self.serializers
            .insert(name.into(), (world.into(), DeltaSerializer::new()));
    }

    pub fn reset(&mut self, name: &str) -> Result<()> {
        self.serializers
            .get_mut(name)
            .ok_or("unknown serializer")?
            .1
            .reset();
        Ok(())
    }

    pub fn owner(&self, name: &str) -> Result<&str> {
        Ok(&self.serializers.get(name).ok_or("unknown serializer")?.0)
    }

    pub fn send(&mut self, op: &Json, world: &mut World) -> Result<Json> {
        let name = string(op, "as")?;
        if op["mode"] == "jsonText" {
            let text = world.serialize_json()?.stringify()?;
            let result = json!({"mode":"jsonText", "data":text});
            self.payloads
                .insert(name.to_owned(), Payload::JsonText(text));
            return Ok(result);
        }
        let payload = if op["op"] == "generateDelta" {
            let serializer = &mut self
                .serializers
                .get_mut(string(op, "serializer")?)
                .ok_or("unknown serializer")?
                .1;
            let bytes = if op["view"] == true {
                serializer.serialize_view(world)?.to_vec()
            } else {
                serializer.serialize(world)?
            };
            SerializedWorld::Binary(bytes)
        } else {
            match op["mode"].as_str().unwrap_or("binary") {
                "json" => world.serialize_world(SerialMode::Json)?,
                "base64" => world.serialize_world(SerialMode::Base64)?,
                "view" => {
                    SerializedWorld::Binary(world.serialize_world_view(&mut self.scratch)?.to_vec())
                }
                "binary" => world.serialize_world(SerialMode::Binary)?,
                other => return Err(format!("unknown mode {other}")),
            }
        };
        let result = match &payload {
            SerializedWorld::Json(value) => {
                json!({"mode":"json","data":Encoder::default().encode(value)})
            }
            SerializedWorld::Base64(text) => json!({"mode":"base64","data":text}),
            SerializedWorld::Binary(bytes) => {
                json!({"mode":"binary","data":STANDARD.encode(bytes)})
            }
        };
        self.payloads
            .insert(name.to_owned(), Payload::Snapshot(payload));
        Ok(result)
    }

    pub fn receive(&self, op: &Json) -> Result<SerializedWorld> {
        let Some(packet) = op.get("payload") else {
            return match self
                .payloads
                .get(string(op, "from")?)
                .ok_or("unknown payload")?
            {
                Payload::Snapshot(snapshot) => Ok(snapshot.clone()),
                Payload::JsonText(text) => Ok(SerializedWorld::Json(Value::parse_json(text)?)),
            };
        };
        Ok(match string(packet, "mode")? {
            "json" => SerializedWorld::Json(decode(&packet["data"])?),
            "jsonText" => SerializedWorld::Json(Value::parse_json(string(packet, "data")?)?),
            "base64" => SerializedWorld::Base64(string(packet, "data")?.to_owned()),
            "binary" => SerializedWorld::Binary(
                STANDARD
                    .decode(string(packet, "data")?)
                    .map_err(|err| err.to_string())?,
            ),
            other => return Err(format!("unknown mode {other}")),
        })
    }
}
