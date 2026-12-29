use super::header::{DELTA, PATCH, Prefix, full_size, payload_size, read_header};
use super::io::Reader;
use super::legacy::read_legacy;
use super::lists::patch_header;
use super::{Key, column_plan};
use crate::codec::{DecodeTable, objects_in};
use crate::{Column, Header, NumericType, Object, Result, World};
use std::collections::HashMap;

/// List history is per receiving world. A full snapshot clears it.
pub(crate) struct Received {
    sequence: u64,
    header: Header,
}

pub(super) fn load(world: &mut World, bytes: &[u8], delta: bool) -> Result<()> {
    let size = if delta {
        let mode = *bytes.get(2).ok_or("minECS - payload is truncated")?;
        if !matches!(mode, DELTA | PATCH) {
            return Err(format!("applyDelta expects delta mode (1), got: {mode}"));
        }
        payload_size(bytes)?
    } else {
        full_size(bytes)?
    };
    let mut reader = Reader::new(bytes);
    let prefix = Prefix::read(&mut reader)?;
    let Some(size) = size else {
        world.clear_entities();
        return Ok(());
    };
    world.assert_fits(size)?;
    let header = if prefix.mode == PATCH {
        let valid = world.received.as_ref().is_some_and(|r| {
            prefix.sequence == r.sequence || Some(prefix.sequence) == r.sequence.checked_add(1)
        });
        if !valid {
            let prior = world.received.as_ref().map_or_else(
                || "a payload with whole lists".to_owned(),
                |r| format!("delta {}", r.sequence),
            );
            return Err(format!(
                "minECS - delta {} does not follow {prior}; was one skipped?",
                prefix.sequence
            ));
        }
        let mut previous = world
            .received
            .take()
            .expect("validated list baseline")
            .header;
        patch_header(&mut reader, &mut previous)?;
        previous
    } else {
        read_header(&mut reader, prefix)?
    };

    let previous_entities = (prefix.version < 6 && delta).then(|| world.entities.dense.clone());
    world.apply_header(&header, delta)?;
    let rebuild = world.restore_queries(&header, delta);
    if let Some(previous) = previous_entities {
        // Legacy deltas do not carry mask changes for deleted entities.
        for eid in previous {
            if !world.entity_exists(eid) {
                for masks in &mut world.masks {
                    // New generations allocated by this load can be shorter
                    // than the old world and have nothing to clear at this id.
                    if let Some(mask) = masks.get_mut(eid as usize) {
                        *mask = 0;
                    }
                }
            }
        }
    }

    let entities = if prefix.version >= 6 {
        read_masks(world, &mut reader, prefix.wide, delta)
            .and_then(|()| read_columns(world, &mut reader, prefix.wide, delta))
    } else {
        read_legacy(world, &mut reader)
    };
    // Query indices may have moved even when reading a column failed.
    if rebuild {
        world.rebuild_query_links()?;
    }
    entities?;
    world.recompute_unseen_queries(&header);
    world.received = if prefix.version >= 6 && delta {
        Some(Received {
            sequence: prefix.sequence,
            header,
        })
    } else {
        world.tracking.resync();
        None
    };
    Ok(())
}

fn read_masks(world: &mut World, reader: &mut Reader<'_>, wide: bool, delta: bool) -> Result<()> {
    let generations = reader.u16()? as usize;
    // A world with exactly 31 components has one trailing empty generation.
    if generations > world.order.len().max(2) + 2 {
        return Err("minECS - invalid mask generation count".to_owned());
    }
    if generations > world.masks.len() {
        world
            .masks
            .resize_with(generations, || vec![0; world.size as usize]);
    }
    for masks in world.masks.iter_mut().take(generations) {
        for _ in 0..reader.u32()? {
            let eid = reader.index(wide)?;
            let mask = reader.u32()?;
            // A larger sender that loaded a smaller world may zero old slots
            // beyond this replica's capacity. Such writes have no local effect.
            if let Some(cell) = masks.get_mut(eid as usize) {
                *cell = mask;
            }
            if delta {
                world.tracking.mark_mask(eid);
            }
        }
    }
    Ok(())
}

fn read_columns(world: &mut World, reader: &mut Reader<'_>, wide: bool, delta: bool) -> Result<()> {
    let keys = column_plan(world);
    let mut listed: HashMap<usize, Vec<Object>> = HashMap::new();
    let mut table = DecodeTable::default();
    let shapes_at = reader.u32()? as usize;
    if shapes_at != 0 {
        let bytes = reader
            .bytes
            .get(shapes_at..)
            .ok_or("minECS - payload is truncated")?;
        table.read_shapes(&mut Reader::new(bytes))?;
    }
    for _ in 0..reader.u16()? {
        let pid = reader.u16()? as usize;
        let &(cid, field) = keys.get(pid).ok_or("minECS - invalid column number")?;
        let count = reader.u32()?;
        let column = world.components[cid]
            .as_mut()
            .expect("registered component")
            .store
            .columns
            .get_mut(field)
            .ok_or("minECS - tag has no value column")?;
        if let Some(kind) = column.kind() {
            for _ in 0..count {
                let eid = reader.index(wide)?;
                read_numeric(reader, eid, kind, column)?;
                if delta {
                    world.tracking.mark(cid, field, eid);
                }
            }
        } else {
            for _ in 0..count {
                let eid = reader.index(wide)?;
                let value = table.read_value(reader, |pid, eid, id| {
                    held_object(world, &keys, &mut listed, pid, eid, id)
                })?;
                if eid >= world.capacity {
                    continue;
                }
                let store = &mut world.components[cid]
                    .as_mut()
                    .expect("registered component")
                    .store;
                store.columns[field].replace(eid, value)?;
                if delta {
                    world.tracking.mark(cid, field, eid);
                }
            }
        }
    }
    if shapes_at != 0 && reader.pos > shapes_at {
        return Err("minECS - invalid shape table offset".to_owned());
    }
    Ok(())
}

fn held_object(
    world: &World,
    keys: &[Key],
    listed: &mut HashMap<usize, Vec<Object>>,
    pid: usize,
    eid: u32,
    id: usize,
) -> Option<Object> {
    let &(cid, field) = keys.get(pid)?;
    let column = world.components[cid].as_ref()?.store.columns.get(field)?;
    let value = column.raw(eid)?;
    let crate::Value::Object(root) = value else {
        return None;
    };
    let graph = listed.entry(root.id()).or_insert_with(|| objects_in(value));
    graph.get(id).cloned()
}

fn read_numeric(
    reader: &mut Reader<'_>,
    eid: u32,
    kind: NumericType,
    column: &mut Column,
) -> Result<()> {
    if !column.is_fixed() {
        let n = reader.number(kind)?;
        if (eid as usize) < column.capacity() {
            column.set_number(eid, n);
        }
        return Ok(());
    }
    let count = reader.varint()?;
    let length = column.length();
    if count > length {
        return Err("minECS - invalid array change count".to_owned());
    }
    for i in 0..count {
        let index = if count == length {
            i
        } else {
            reader.array_index(column.index_bytes())?
        };
        if index >= length {
            return Err("minECS - invalid array change index".to_owned());
        }
        let n = reader.number(kind)?;
        if (eid as usize) < column.capacity() {
            column.set(eid, index, n);
        }
    }
    Ok(())
}
