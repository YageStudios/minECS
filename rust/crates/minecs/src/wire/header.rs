//! World metadata and id lists. Component order fixes wire column numbers, and
//! query order also determines the order of cleanup hooks after a load.
use super::io::{Reader, write_index, write_text};
use crate::{Header, LayoutEntry, QueryData, Result, World};

pub(super) const VERSION: u16 = 6;
pub(super) const FULL: u8 = 0;
pub(super) const DELTA: u8 = 1;
pub(super) const PATCH: u8 = 2;
// Sequence numbers must increment exactly in JavaScript and on wasm32.
pub(super) const MAX_SEQUENCE: u64 = (1 << 53) - 1;
const INVALID_LENGTH: &str = "minECS - invalid payload length";

#[derive(Clone, Copy)]
pub(super) struct Prefix {
    pub version: u16,
    pub mode: u8,
    pub wide: bool,
    pub sequence: u64,
}

impl Prefix {
    pub fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let version = reader.u16()?;
        if !(4..=VERSION).contains(&version) {
            return Err(format!(
                "Mismatched serializer version: {version}, expected: {VERSION}"
            ));
        }
        let mode = reader.u8()?;
        let mut prefix = Self {
            version,
            mode,
            wide: false,
            sequence: 0,
        };
        // Older serializers emitted just version + mode for an empty world.
        if reader.bytes.len() == 3 {
            return Ok(prefix);
        }
        if version >= 5 {
            prefix.wide = match reader.u8()? {
                2 => false,
                4 => true,
                width => return Err(format!("minECS - invalid index width {width}")),
            };
        }
        if version >= 6 && mode != FULL {
            prefix.sequence = reader.varint64()?;
            if prefix.sequence > MAX_SEQUENCE {
                return Err("minECS - delta sequence overflow".into());
            }
        }
        Ok(prefix)
    }
}

/// The required world size from a snapshot or delta. Three-byte legacy empty
/// snapshots have no size, so a loader can use the default world size.
pub fn payload_size(bytes: &[u8]) -> Result<Option<u32>> {
    let mut reader = Reader::new(bytes);
    let prefix = Prefix::read(&mut reader)?;
    if bytes.len() == 3 {
        return Ok(None);
    }
    if prefix.mode == PATCH && prefix.version >= 6 {
        reader.varint()?;
        return Ok(Some(
            u32::try_from(reader.varint()?).map_err(|_| INVALID_LENGTH)?,
        ));
    }
    for _ in 0..2 {
        let n = reader.index(prefix.wide)? as usize;
        reader.take(
            n.checked_mul(if prefix.wide { 4 } else { 2 })
                .ok_or(INVALID_LENGTH)?,
        )?;
    }
    reader.index(prefix.wide)?;
    reader.index(prefix.wide).map(Some)
}

pub(super) fn full_size(bytes: &[u8]) -> Result<Option<u32>> {
    let size = payload_size(bytes)?;
    if bytes[2] != FULL {
        return Err("minECS - this payload is a delta; apply it with applyDelta to a world that has the payloads before it".to_owned());
    }
    Ok(size)
}

fn write_count(out: &mut Vec<u8>, len: usize) -> Result<()> {
    let count = u16::try_from(len).map_err(|_| "minECS - too many entries in binary header")?;
    out.extend_from_slice(&count.to_be_bytes());
    Ok(())
}

fn write_list(out: &mut Vec<u8>, ids: &[u32], wide: bool) {
    write_index(out, ids.len() as u32, wide);
    for &eid in ids {
        write_index(out, eid, wide);
    }
}

pub(super) fn write_header(world: &World, out: &mut Vec<u8>, wide: bool) -> Result<()> {
    write_list(out, &world.entities.dense, wide);
    write_list(out, &world.removed, wide);
    write_index(out, world.entity_cursor, wide);
    write_index(out, world.size, wide);
    out.extend_from_slice(&world.bitflag.to_be_bytes());
    out.extend_from_slice(&crate::to_uint32(world.frame).to_be_bytes());

    write_count(out, world.order.len())?;
    for &cid in &world.order {
        let component = world.components[cid]
            .as_ref()
            .expect("registered component");
        write_text(out, &world.schemas[cid].name);
        out.extend_from_slice(&(component.generation as u32).to_be_bytes());
        out.extend_from_slice(&component.bitflag.to_be_bytes());
    }

    write_count(out, world.queries.len())?;
    for query in &world.queries {
        write_text(out, &query.name);
        write_list(out, &query.members.dense, wide);
        write_list(out, &query.to_remove.dense, wide);
        write_text(out, &query.query_key);
        write_count(out, query.masks.len())?;
        for (&generation, &mask) in &query.masks {
            out.extend_from_slice(&(generation as u32).to_be_bytes());
            out.extend_from_slice(&(mask as f64).to_be_bytes());
        }
        write_count(out, query.generations.len())?;
        for &generation in &query.generations {
            out.extend_from_slice(&(generation as f64).to_be_bytes());
        }
    }

    write_count(out, world.queries.iter().filter(|q| q.dirty).count())?;
    for query in world.queries.iter().filter(|q| q.dirty) {
        write_text(out, &query.name);
    }
    Ok(())
}

fn read_list(reader: &mut Reader<'_>, wide: bool, dense: bool) -> Result<Vec<u32>> {
    let n = reader.index(wide)? as usize;
    let width = if wide { 4 } else { 2 };
    let bytes = reader.take(n.checked_mul(width).ok_or(INVALID_LENGTH)?)?;
    let ids = bytes.chunks_exact(width).map(|chunk| {
        if wide {
            u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        } else {
            let eid = u16::from_be_bytes([chunk[0], chunk[1]]);
            if dense && eid == u16::MAX {
                u32::MAX
            } else {
                eid as u32
            }
        }
    });
    Ok(ids.collect())
}

fn read_name(reader: &mut Reader<'_>, version: u16) -> Result<String> {
    if version >= 6 {
        reader.text()
    } else {
        let len = reader.u16()?;
        reader.latin1(len as usize)
    }
}

pub(super) fn read_header(reader: &mut Reader<'_>, prefix: Prefix) -> Result<Header> {
    let Prefix { wide, version, .. } = prefix;
    let mut header = Header {
        dense: read_list(reader, wide, true)?,
        removed: read_list(reader, wide, false)?,
        entity_cursor: reader.index(wide)?,
        size: reader.index(wide)?,
        bitflag: reader.u32()?,
        frame: reader.u32()? as f64,
        ..Header::default()
    };
    for _ in 0..reader.u16()? {
        header.layout.push(LayoutEntry {
            name: read_name(reader, version)?,
            generation: reader.u32()? as usize,
            bitflag: reader.u32()?,
        });
    }
    for _ in 0..reader.u16()? {
        let mut query = QueryData {
            name: read_name(reader, version)?,
            dense: read_list(reader, wide, true)?,
            to_remove_dense: read_list(reader, wide, true)?,
            query_key: read_name(reader, version)?,
            ..QueryData::default()
        };
        for _ in 0..reader.u16()? {
            let generation = reader.u32()? as usize;
            let mask = reader.f64()?;
            if mask != mask as u32 as f64 {
                return Err("minECS - invalid query mask".to_owned());
            }
            query.masks.insert(generation, mask as u32);
        }
        for _ in 0..reader.u16()? {
            let generation = reader.f64()?;
            if generation != generation as u16 as f64 {
                return Err("minECS - invalid query generation".to_owned());
            }
            query.generations.push(generation as usize);
        }
        header.queries.push(query);
    }
    for _ in 0..reader.u16()? {
        header.dirty.push(read_name(reader, version)?);
    }
    Ok(header)
}
