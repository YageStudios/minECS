//! In-memory SerialMode.JSON preserves identities and JavaScript values.
//! JSON text is the lossy transport used by JSON.stringify.
mod load;
mod save;
mod shared;
mod text;

use crate::{Registry, Result, Value, World, WorldOptions};

/// Public TypeScript serial mode discriminants. The binary packet mode byte is independent.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum SerialMode {
    /// An in-memory JavaScript value graph, before conversion to JSON text.
    Json = 0,
    /// A full minECS version 6 byte buffer.
    Binary = 1,
    /// A standard padded Base64 representation of the binary buffer.
    Base64 = 2,
}

/// Owned snapshot returned by World::serialize_world.
#[derive(Clone, Debug)]
pub enum SerializedWorld {
    /// Reusable graph retaining special values and object sharing.
    Json(Value),
    /// Versioned byte sequence suitable for a file or network transport.
    Binary(Vec<u8>),
    /// Text encoding of a binary packet, excluding any data URI prefix.
    Base64(String),
}

impl World {
    /// Capture a full snapshot. Use a DeltaSerializer for incremental changes.
    pub fn serialize_world(&mut self, mode: SerialMode) -> Result<SerializedWorld> {
        match mode {
            SerialMode::Json => self.serialize_json().map(SerializedWorld::Json),
            SerialMode::Binary => self.serialize_binary().map(SerializedWorld::Binary),
            SerialMode::Base64 => self.serialize_base64().map(SerializedWorld::Base64),
        }
    }

    /// Load into this world, preserving system instances and creation-time capacity.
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
