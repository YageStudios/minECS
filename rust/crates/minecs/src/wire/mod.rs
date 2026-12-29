//! Cross-runtime binary and base64 snapshots. See [DeltaSerializer] for ordered
//! incremental replication and [World::serialize_world_view] for buffer reuse.

mod decode;
mod encode;
mod header;
mod io;
mod legacy;
mod lists;
mod tracking;
mod values;

pub(crate) use decode::Received;
pub use header::payload_size;
pub(crate) use io::{Reader, write_number, write_text, write_varint, write_wtf16};
pub(crate) use tracking::Tracking;

use crate::{Registry, Result, World, WorldOptions};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use encode::{Shadows, encode};
use std::rc::Rc;

/// Local component and field indices survive loads that reorder the wire columns.
type Key = (usize, usize);

fn column_plan(world: &World) -> Vec<Key> {
    let mut keys = Vec::new();
    for &cid in &world.order {
        let columns = &world.components[cid]
            .as_ref()
            .expect("registered component")
            .store
            .columns;
        keys.extend((0..columns.len().max(1)).map(|field| (cid, field)));
    }
    keys
}

fn decode_base64(text: &str) -> Result<Vec<u8>> {
    if let Ok(bytes) = STANDARD.decode(text) {
        return Ok(bytes);
    }
    // js-base64 also accepts the URL-safe alphabet, missing padding,
    // whitespace and stray punctuation.
    let normalized: Vec<u8> = text
        .bytes()
        .filter_map(|c| match c {
            b'-' => Some(b'+'),
            b'_' => Some(b'/'),
            b'+' | b'/' => Some(c),
            c if c.is_ascii_alphanumeric() => Some(c),
            _ => None,
        })
        .collect();
    STANDARD_NO_PAD
        .decode(normalized)
        .map_err(|e| format!("minECS - invalid base64: {e}"))
}

impl Registry {
    /// Allocate a world sized for a trusted snapshot. For untrusted input,
    /// prefer [World::load_binary] with a caller-chosen capacity limit.
    pub fn deserialize_binary(&self, bytes: &[u8], options: WorldOptions) -> Result<World> {
        let size = header::full_size(bytes)?.unwrap_or(1000);
        let mut world = self.create_world(size, options)?;
        world.load_binary(bytes)?;
        Ok(world)
    }

    /// As [Registry::deserialize_binary] for a base64 snapshot.
    pub fn deserialize_base64(&self, text: &str, options: WorldOptions) -> Result<World> {
        self.deserialize_binary(&decode_base64(text)?, options)
    }
}

impl World {
    /// Serialize a full version 6 payload in a newly owned buffer.
    pub fn serialize_binary(&mut self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.serialize_world_view(&mut bytes)?;
        Ok(bytes)
    }

    /// Write a full payload into caller-owned scratch space. The borrow prevents
    /// accidentally retaining a view while reusing its backing storage.
    pub fn serialize_world_view<'a>(&mut self, scratch: &'a mut Vec<u8>) -> Result<&'a [u8]> {
        self.tracking.resend();
        encode(self, scratch, None, None, false, 0)?;
        Ok(scratch)
    }

    /// Serialize the exact binary bytes with standard, padded base64.
    pub fn serialize_base64(&mut self) -> Result<String> {
        Ok(STANDARD.encode(self.serialize_binary()?))
    }

    /// Load a full v4, v5 or v6 payload. System state and registered component
    /// handles survive. Loading does not invoke initialization or cleanup hooks.
    pub fn load_binary(&mut self, bytes: &[u8]) -> Result<()> {
        decode::load(self, bytes, false)
    }

    /// Load either standard or URL-safe base64, with optional padding.
    pub fn load_base64(&mut self, text: &str) -> Result<()> {
        self.load_binary(&decode_base64(text)?)
    }

    /// Apply a delta after its baseline. Replay missing packets in order, or
    /// load a full snapshot if they are unavailable. An immediate replay is valid.
    pub fn apply_delta(&mut self, bytes: &[u8]) -> Result<()> {
        decode::load(self, bytes, true)
    }
}

/// Per-peer replication state. The first call returns a full snapshot for
/// [World::load_binary], subsequent calls return ordered [World::apply_delta]
/// payloads. All calls until [reset](Self::reset) must use the same source world.
///
/// Changes are recorded by world accessors. For in-place edits to an object,
/// read it through [World::read] within the same send interval as the edit.
///
/// ```
/// use minecs::{DeltaSerializer, Field, FieldType, Registry, Schema, Value};
///
/// # fn main() -> minecs::Result<()> {
/// let mut registry = Registry::new();
/// registry.register(Schema::new("Position").field(Field::new("x", FieldType::Number)))?;
/// let mut host = registry.create_world(16, Default::default())?;
/// let entity = host.add_entity()?;
/// host.add_component(0, entity, &Value::Undefined, true)?;
///
/// let mut stream = DeltaSerializer::new();
/// let baseline = stream.serialize_view(&mut host)?;
/// let mut peer = registry.deserialize_binary(baseline, Default::default())?;
/// host.set_number(0, entity, 0, 42.);
/// peer.apply_delta(stream.serialize_view(&mut host)?)?;
/// assert_eq!(peer.number(0, entity, 0), 42.);
/// # Ok(())
/// # }
/// ```
#[derive(Default)]
pub struct DeltaSerializer {
    owner: Option<Rc<()>>,
    shadows: Shadows,
    scratch: Vec<u8>,
    failed: bool,
    sequence: u64,
}

impl DeltaSerializer {
    /// Start a sender without a baseline. Use one sender per independent peer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Equivalent to [Self::serialize_view], with an independently owned buffer.
    pub fn serialize(&mut self, world: &mut World) -> Result<Vec<u8>> {
        self.serialize_view(world).map(<[u8]>::to_vec)
    }

    /// Borrow the serializer's scratch buffer until the next mutable use.
    pub fn serialize_view(&mut self, world: &mut World) -> Result<&[u8]> {
        // Publishing splits the current batch for every peer. Reject a foreign
        // world before that can change its next payload's order or duplicates.
        if let Some(owner) = &self.owner {
            world.tracking.pending_mut(owner)?;
        }
        world.tracking.publish();
        let Some(owner) = self.owner.as_ref() else {
            world.tracking.resend();
            if let Err(err) = encode(
                world,
                &mut self.scratch,
                Some(&mut self.shadows),
                None,
                false,
                0,
            ) {
                self.reset();
                return Err(err);
            }
            self.owner = Some(world.tracking.subscribe(world.capacity));
            return Ok(&self.scratch);
        };

        let next = self
            .sequence
            .checked_add(1)
            .filter(|&n| n <= header::MAX_SEQUENCE)
            .ok_or("minECS - delta sequence overflow")?;
        let pending = std::mem::take(world.tracking.pending_mut(owner)?);
        match encode(
            world,
            &mut self.scratch,
            Some(&mut self.shadows),
            Some(&pending),
            self.failed,
            next,
        ) {
            Ok(()) => {
                self.failed = false;
                self.sequence = next;
                Ok(&self.scratch)
            }
            Err(err) => {
                // Some shadows may already reflect this failed send. Retain the
                // batch and bypass their equality checks when retrying.
                self.failed = true;
                *world.tracking.pending_mut(owner)? = pending;
                Err(err)
            }
        }
    }

    /// Force a full baseline next time. Sequence numbers never restart, even
    /// across reset, so stale patches cannot look like the next packet.
    pub fn reset(&mut self) {
        self.owner = None;
        self.shadows = Shadows::default();
        self.failed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_growth_and_the_javascript_safe_integer_limit() {
        let registry = Registry::new();
        let mut host = registry.create_world(4, Default::default()).unwrap();
        let mut stream = DeltaSerializer::new();
        let mut copy = registry
            .deserialize_binary(
                stream.serialize_view(&mut host).unwrap(),
                Default::default(),
            )
            .unwrap();
        stream.sequence = u32::MAX as u64 - 1;
        for expected in [[255, 255, 255, 255, 15], [128, 128, 128, 128, 16]] {
            let packet = stream.serialize_view(&mut host).unwrap();
            assert_eq!(packet[4..9], expected);
            copy.apply_delta(packet).unwrap();
        }
        stream.sequence = (1u64 << 53) - 2;
        let packet = stream.serialize_view(&mut host).unwrap();
        assert_eq!(&packet[4..12], &[255, 255, 255, 255, 255, 255, 255, 15]);
        assert!(
            stream
                .serialize(&mut host)
                .unwrap_err()
                .contains("delta sequence overflow")
        );
    }
}
