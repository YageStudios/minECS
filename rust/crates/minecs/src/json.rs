//! In-memory SerialMode.JSON preserves identities and JavaScript values.
//! JSON text is the lossy transport used by JSON.stringify.
mod load;
mod save;
mod shared;
mod text;

use crate::{Registry, Result, Value, World, WorldOptions};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum SerialMode {
    Json = 0,
    Binary = 1,
    Base64 = 2,
}

#[derive(Clone, Debug)]
pub enum SerializedWorld {
    Json(Value),
    Binary(Vec<u8>),
    Base64(String),
}

impl World {
    pub fn serialize_world(&mut self, mode: SerialMode) -> Result<SerializedWorld> {
        match mode {
            SerialMode::Json => self.serialize_json().map(SerializedWorld::Json),
            SerialMode::Binary => self.serialize_binary().map(SerializedWorld::Binary),
            SerialMode::Base64 => self.serialize_base64().map(SerializedWorld::Base64),
        }
    }

    pub fn deserialize_world(&mut self, payload: &SerializedWorld) -> Result<()> {
        match payload {
            SerializedWorld::Json(value) => self.load_json(value),
            SerializedWorld::Binary(bytes) => self.load_binary(bytes),
            SerializedWorld::Base64(base64) => self.load_base64(base64),
        }
    }
}

impl Registry {
    /// Allocate a world sized for the payload. For input from untrusted peers
    /// load into a world with an application-defined capacity instead.
    pub fn deserialize_world(
        &self,
        payload: &SerializedWorld,
        options: WorldOptions,
    ) -> Result<World> {
        match payload {
            SerializedWorld::Json(value) => {
                let mut world = self.create_world(load::uint(value, "size")?, options)?;
                world.load_json(value)?;
                Ok(world)
            }
            SerializedWorld::Binary(bytes) => self.deserialize_binary(bytes, options),
            SerializedWorld::Base64(text) => self.deserialize_base64(text, options),
        }
    }
}
