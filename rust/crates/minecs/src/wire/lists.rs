//! Mode 2 deltas encode changed runs relative to the previous delta's lists.
//! A replica may have sorted a list or committed removals since receiving it,
//! so patch a private copy and use that to restore the live sparse sets.
use super::io::{Reader, write_varint};
use crate::{Header, Result, World};

pub(super) fn same_layout(world: &World, previous: &Header) -> bool {
    world.order.len() == previous.layout.len()
        && world.queries.len() == previous.queries.len()
        && world
            .order
            .iter()
            .zip(&previous.layout)
            .all(|(&cid, entry)| {
                let component = world.components[cid]
                    .as_ref()
                    .expect("registered component");
                entry.name == world.schemas[cid].name
                    && entry.generation == component.generation
                    && entry.bitflag == component.bitflag
            })
        && world
            .queries
            .iter()
            .zip(&previous.queries)
            .all(|(q, entry)| {
                entry.name == q.name
                    && entry.query_key == q.query_key
                    && entry.masks == q.masks
                    && entry.generations == q.generations
            })
}

fn write_list_patch(out: &mut Vec<u8>, ids: &[u32], sent: &mut Vec<u32>) {
    if ids == sent {
        write_varint(out, 0);
        return;
    }
    write_varint(out, ids.len() + 1);
    let mut end = 0;
    let mut i = 0;
    while i < ids.len() {
        if sent.get(i) == Some(&ids[i]) {
            i += 1;
            continue;
        }
        let skip = i - end;
        end = i + 1;
        let mut j = end;
        // The protocol includes gaps of at most two in the current run.
        while j < ids.len() && j - end <= 2 {
            if sent.get(j) != Some(&ids[j]) {
                end = j + 1;
            }
            j += 1;
        }
        write_varint(out, end - i);
        write_varint(out, skip);
        for &eid in &ids[i..end] {
            write_varint(out, eid.wrapping_add(1) as usize);
        }
        i = end;
    }
    write_varint(out, 0);
    sent.clear();
    sent.extend_from_slice(ids);
}

pub(super) fn write_patches(world: &World, out: &mut Vec<u8>, previous: &mut Header) {
    write_varint(out, world.entity_cursor as usize);
    write_varint(out, world.size as usize);
    out.extend_from_slice(&world.bitflag.to_be_bytes());
    out.extend_from_slice(&crate::to_uint32(world.frame).to_be_bytes());
    write_list_patch(out, &world.entities.dense, &mut previous.dense);
    write_list_patch(out, &world.removed, &mut previous.removed);
    for (query, old) in world.queries.iter().zip(&mut previous.queries) {
        write_list_patch(out, &query.members.dense, &mut old.dense);
        write_list_patch(out, &query.to_remove.dense, &mut old.to_remove_dense);
    }
    for query in &world.queries {
        write_varint(out, query.dirty as usize);
    }
}

const BAD_PATCH: &str = "minECS - invalid list patch";

fn patch_list(reader: &mut Reader<'_>, list: &mut Vec<u32>) -> Result<()> {
    let Some(len) = reader.varint()?.checked_sub(1) else {
        return Ok(());
    };
    list.truncate(len);
    let mut at: usize = 0;
    loop {
        let count = reader.varint()?;
        if count == 0 {
            break;
        }
        at = at.checked_add(reader.varint()?).ok_or(BAD_PATCH)?;
        if at > list.len() || count > len - at {
            return Err(BAD_PATCH.to_owned());
        }
        for _ in 0..count {
            let eid = u32::try_from(reader.varint()?)
                .map_err(|_| BAD_PATCH)?
                .wrapping_sub(1);
            if at == list.len() {
                list.push(eid);
            } else {
                list[at] = eid;
            }
            at += 1;
        }
    }
    if list.len() != len {
        return Err(BAD_PATCH.to_owned());
    }
    Ok(())
}

pub(super) fn patch_header(reader: &mut Reader<'_>, previous: &mut Header) -> Result<()> {
    previous.entity_cursor = u32::try_from(reader.varint()?).map_err(|_| BAD_PATCH)?;
    previous.size = u32::try_from(reader.varint()?).map_err(|_| BAD_PATCH)?;
    previous.bitflag = reader.u32()?;
    previous.frame = reader.u32()? as f64;
    patch_list(reader, &mut previous.dense)?;
    patch_list(reader, &mut previous.removed)?;
    previous.dirty.clear();
    for query in &mut previous.queries {
        patch_list(reader, &mut query.dense)?;
        patch_list(reader, &mut query.to_remove_dense)?;
    }
    for query in &previous.queries {
        if reader.varint()? != 0 {
            previous.dirty.push(query.name.clone());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_encoding_bridges_exactly_two_unchanged_ids_and_preserves_sentinel() {
        let mut previous = vec![0; 8];
        let mut actual = Vec::new();
        let changed = [u32::MAX, 0, 0, 8, 0, 0, 0, 127];
        write_list_patch(&mut actual, &changed, &mut previous);
        assert_eq!(actual, [9, 4, 0, 0, 1, 1, 9, 1, 3, 128, 1, 0]);
        let mut list = vec![0; 8];
        for _ in 0..2 {
            patch_list(&mut Reader::new(&actual), &mut list).unwrap();
            assert_eq!(list, changed);
        }
    }

    #[test]
    fn invalid_run_rejects_gaps_overruns_and_short_lengths() {
        for patch in [
            &[2, 1, 2, 3, 0][..],
            &[2, 2, 0, 1, 2, 0],
            &[3, 0],
            &[2, 1, 0, 1],
        ] {
            assert!(patch_list(&mut Reader::new(patch), &mut Vec::new()).is_err());
        }
    }
}
