use super::header::{DELTA, FULL, PATCH, VERSION, write_header};
use super::io::{write_array_index, write_index, write_number, write_varint, write_varint64};
use super::lists::{same_layout, write_patches};
use super::tracking::Pending;
use super::values::{HeldPositions, ValueShadows};
use super::{Key, column_plan};
use crate::codec::{ObjectTable, ShapeTable};
use crate::{Column, Header, NumericType, Result, TypedArray, Value, World};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Shadows {
    masks: Vec<Vec<u32>>,
    numbers: HashMap<Key, Column>,
    values: ValueShadows,
    lists: Option<Header>,
}

pub(super) struct SendPlan<'a> {
    pub pending: Option<&'a Pending>,
    pub failed: bool,
    pub limit: u32,
    wide: bool,
}

impl SendPlan<'_> {
    pub fn resend(&self) -> bool {
        self.pending.is_some_and(|p| p.resend)
    }

    pub fn resync(&self) -> bool {
        self.pending.is_some_and(|p| p.resync)
    }

    // A missing batch denotes a scan, an empty batch denotes no changes.
    fn numeric_ids(&self, key: Key) -> Option<&[u32]> {
        let pending = self.pending.filter(|p| !p.resync)?;
        pending
            .columns
            .get(&key)
            .map_or(Some(&[]), |ids| ids.slice())
    }

    fn candidates(&self, ids: Option<&[u32]>) -> impl Iterator<Item = u32> {
        let count = ids.map_or(self.limit as usize, <[u32]>::len);
        (0..count).map(move |i| ids.map_or(i as u32, |ids| ids[i]))
    }
}

pub(super) fn encode(
    world: &World,
    out: &mut Vec<u8>,
    mut shadows: Option<&mut Shadows>,
    pending: Option<&Pending>,
    failed: bool,
    sequence: u64,
) -> Result<()> {
    out.clear();
    let wide = world.size > 0xffff
        || world.entity_cursor > 0xffff
        || (pending.is_some() && world.capacity > 0xffff);
    let limit = if pending.is_some() {
        world.capacity
    } else {
        world.entity_cursor.min(world.capacity)
    };
    let plan = SendPlan {
        pending,
        failed,
        limit,
        wide,
    };
    let mode = match pending {
        None => FULL,
        Some(p)
            if !failed
                && !p.resend
                && shadows
                    .as_ref()
                    .and_then(|s| s.lists.as_ref())
                    .is_some_and(|last| same_layout(world, last)) =>
        {
            PATCH
        }
        Some(_) => DELTA,
    };

    out.extend_from_slice(&VERSION.to_be_bytes());
    out.push(mode);
    out.push(if wide { 4 } else { 2 });
    if pending.is_some() {
        write_varint64(out, sequence);
    }
    if mode == PATCH {
        let previous = shadows
            .as_mut()
            .and_then(|s| s.lists.as_mut())
            .expect("patch baseline");
        write_patches(world, out, previous);
    } else {
        write_header(world, out, wide)?;
        // The first delta after a snapshot always carries whole lists.
        if mode == DELTA {
            shadows.as_mut().expect("delta baseline").lists = Some(world.header());
        }
    }
    write_masks(world, out, shadows.as_mut().map(|s| &mut s.masks), &plan)?;
    write_columns(world, out, shadows, &plan)
}

fn write_masks(
    world: &World,
    out: &mut Vec<u8>,
    mut shadows: Option<&mut Vec<Vec<u32>>>,
    plan: &SendPlan<'_>,
) -> Result<()> {
    let generations = world
        .masks
        .len()
        .max(shadows.as_ref().map_or(0, |s| s.len()));
    let count = u16::try_from(generations).map_err(|_| "minECS - too many mask generations")?;
    out.extend_from_slice(&count.to_be_bytes());
    if let Some(shadows) = &mut shadows {
        shadows.resize_with(generations, || vec![0; world.capacity as usize]);
    }
    let ids = plan
        .pending
        .filter(|p| !p.resync)
        .and_then(|p| p.masks.slice());
    let force = plan.failed || plan.resend();
    for g in 0..generations {
        let masks = world.masks.get(g).map_or(&[][..], Vec::as_slice);
        let mut shadow = shadows.as_mut().map(|s| &mut s[g]);
        let count_at = out.len();
        out.extend_from_slice(&0_u32.to_be_bytes());
        let mut count: u32 = 0;
        for eid in plan.candidates(ids) {
            let mask = masks.get(eid as usize).copied().unwrap_or(0);
            if let Some(previous) = &mut shadow {
                if !force && previous[eid as usize] == mask {
                    continue;
                }
                previous[eid as usize] = mask;
            } else if mask == 0 {
                continue;
            }
            write_index(out, eid, plan.wide);
            out.extend_from_slice(&mask.to_be_bytes());
            count += 1;
        }
        out[count_at..count_at + 4].copy_from_slice(&count.to_be_bytes());
    }
    Ok(())
}

fn write_columns(
    world: &World,
    out: &mut Vec<u8>,
    shadows: Option<&mut Shadows>,
    plan: &SendPlan<'_>,
) -> Result<()> {
    let keys = column_plan(world);
    let (mut numbers, mut values) = match shadows {
        Some(s) => (Some(&mut s.numbers), Some(&mut s.values)),
        None => (None, None),
    };
    let changes = values
        .as_mut()
        .map(|v| v.scan(world, &keys, plan))
        .transpose()?;
    let mut table = ObjectTable::default();
    let mut positions = HeldPositions::new();
    let mut shapes = ShapeTable::default();
    let start = out.len();
    out.extend_from_slice(&[0; 6]);
    let mut columns = 0_u16;
    for (pid, &(cid, field)) in keys.iter().enumerate() {
        let Some(column) = world.component(cid)?.store.columns.get(field) else {
            // A tag takes up a column number but has no values.
            continue;
        };
        let key = (cid, field);
        let column_at = out.len();
        out.extend_from_slice(&[0; 6]);
        let mut count = 0_u32;
        if let Some(kind) = column.kind() {
            let ids = plan.numeric_ids(key);
            if !ids.is_some_and(<[u32]>::is_empty) {
                let previous = numbers
                    .as_mut()
                    .map(|n| n.entry(key).or_insert_with(|| column.zero_like()));
                count = write_numeric(out, plan, column, kind, ids, previous);
            }
        } else if let (Some(shadows), Some(changed)) = (&mut values, &changes) {
            for &eid in changed.ids(key) {
                let value = column.raw(eid).unwrap_or(&Value::Undefined);
                write_index(out, eid, plan.wide);
                shadows.write(out, &mut table, changed, &mut positions, (key, eid), value)?;
                count += 1;
            }
        } else {
            for eid in 0..plan.limit {
                let Some(value) = column.raw(eid) else {
                    continue;
                };
                if matches!(value, Value::Undefined) {
                    continue;
                }
                write_index(out, eid, plan.wide);
                table.write_value(out, &mut shapes, value, |_| None)?;
                count += 1;
            }
        }
        if count == 0 {
            out.truncate(column_at);
        } else {
            let pid = u16::try_from(pid).map_err(|_| "minECS - invalid column number")?;
            out[column_at..column_at + 2].copy_from_slice(&pid.to_be_bytes());
            out[column_at + 2..column_at + 6].copy_from_slice(&count.to_be_bytes());
            columns = columns.checked_add(1).ok_or("minECS - too many columns")?;
        }
    }
    out[start + 4..start + 6].copy_from_slice(&columns.to_be_bytes());
    if !table.used.is_empty() {
        let offset = u32::try_from(out.len()).map_err(|_| "minECS - payload exceeds 4 GiB")?;
        out[start..start + 4].copy_from_slice(&offset.to_be_bytes());
        table.write_shapes(out, values.map_or(&shapes, |v| &v.shapes));
    }
    Ok(())
}

fn same_number(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

fn write_numeric(
    out: &mut Vec<u8>,
    plan: &SendPlan<'_>,
    column: &Column,
    kind: NumericType,
    ids: Option<&[u32]>,
    mut previous: Option<&mut Column>,
) -> u32 {
    let force = plan.failed || plan.resend();
    // A baseline populates a new shadow. Compare to zero even where a
    // late-registered column is shorter than the world's original capacity.
    let baseline = plan.pending.is_none();
    let mut count = 0;
    if !column.is_fixed() {
        // Use direct slices when both columns span every candidate id.
        // A late registration after a smaller load may need the fallback
        // below, which also models reads past the end of a typed array.
        let limit = plan.limit as usize;
        if let Some(TypedArray::F64(numbers)) = column.typed_data().filter(|v| v.len() >= limit) {
            if baseline {
                // Newly allocated shadow pages read as zero. Only touch
                // them when writing a nonzero scalar, including -0.
                for (eid, &n) in numbers[..limit].iter().enumerate() {
                    if n.to_bits() == 0 {
                        continue;
                    }
                    write_index(out, eid as u32, plan.wide);
                    out.extend_from_slice(&n.to_be_bytes());
                    if let Some(p) = &mut previous {
                        p.set_number(eid as u32, n);
                    }
                    count += 1;
                }
                return count;
            }
            if let Some(old) = previous
                .as_deref_mut()
                .and_then(Column::scalar_f64_mut)
                .filter(|v| v.len() >= limit)
            {
                // Dirty ids can repeat when one peer falls behind. Update
                // the shadow before inspecting the next candidate.
                for eid in plan.candidates(ids) {
                    let n = numbers[eid as usize];
                    let saved = &mut old[eid as usize];
                    if !force && same_number(n, *saved) {
                        continue;
                    }
                    write_index(out, eid, plan.wide);
                    out.extend_from_slice(&n.to_be_bytes());
                    *saved = n;
                    count += 1;
                }
                return count;
            }
        }
        for eid in plan.candidates(ids) {
            let n = column.number(eid);
            let old = previous.as_ref().filter(|_| !baseline);
            if !force && same_number(n, old.map_or(0.0, |p| p.number(eid))) {
                continue;
            }
            write_index(out, eid, plan.wide);
            write_number(out, kind, n);
            if let Some(p) = &mut previous {
                p.set_number(eid, n);
            }
            count += 1;
        }
        return count;
    }

    let len = column.length();
    for eid in plan.candidates(ids) {
        let old = previous.as_ref().filter(|_| !baseline);
        let changed = if force {
            len
        } else {
            (0..len)
                .filter(|&i| !same_number(column.get(eid, i), old.map_or(0.0, |p| p.get(eid, i))))
                .count()
        };
        if changed == 0 {
            continue;
        }
        write_index(out, eid, plan.wide);
        write_varint(out, changed);
        // Whole fixed arrays omit indices. Otherwise each changed index is explicit.
        for i in 0..len {
            let n = column.get(eid, i);
            if changed < len {
                let old = previous.as_ref().filter(|_| !baseline);
                if same_number(n, old.map_or(0.0, |p| p.get(eid, i))) {
                    continue;
                }
                write_array_index(out, i, column.index_bytes());
            }
            write_number(out, kind, n);
            if let Some(p) = &mut previous {
                p.set(eid, i, n);
            }
        }
        count += 1;
    }
    count
}
