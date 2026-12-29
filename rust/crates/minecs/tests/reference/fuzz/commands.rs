//! The same Mulberry32 stream and four-command frames as test/parity/fuzz.test.ts.
use super::*;

pub(super) struct Random(pub(super) u32);

impl Random {
    pub(super) fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }

    pub(super) fn commands(&mut self) -> [Command; 4] {
        let choices = [POS, VEC, DATA, TAG, OTHER, EXTRA_00, EXTRA_28, EXTRA_29];
        std::array::from_fn(|_| Command {
            op: self.next(),
            at: (self.next() * 1e6) as usize,
            component: choices[(self.next() * choices.len() as f64) as usize],
            value: (self.next() * 200.) as i32 - 100,
            reset: self.next() < 0.6,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Command {
    op: f64,
    at: usize,
    component: usize,
    value: i32,
    reset: bool,
}

pub(super) fn execute(world: &mut World, list: &[Command]) -> Result<()> {
    for &Command {
        op,
        at,
        component,
        value,
        reset,
    } in list
    {
        let live = world.entities();
        if op < 0.3 {
            if live.len() < (SIZE - 2) as usize {
                let eid = world.add_entity()?;
                world.add_component(POS, eid, &Value::object([("x", value.into())]), true)?;
                world.add_component(component, eid, &Value::Undefined, true)?;
                if at % 2 != 0 {
                    world.add_component(DATA, eid, &Value::Undefined, true)?;
                }
            }
            continue;
        }
        if live.is_empty() {
            continue;
        }
        let eid = live[at % live.len()];
        if op < 0.42 {
            world.remove_entity(eid)?;
        } else if op < 0.62 {
            world.add_component(component, eid, &Value::Undefined, reset)?;
        } else if op < 0.76 {
            world.remove_component(component, eid)?;
        } else if op < 0.8 {
            world.disable_component(component, eid)?;
        } else if op < 0.86 {
            if world.has_component(VEC, eid) {
                world.set_number(VEC, eid, K, value.into());
            }
        } else if op < 0.95 {
            if at % 4 > 1 {
                share_or_edit(world, eid, at, value)?;
            } else if world.has_component(DATA, eid) {
                world.write(DATA, eid, OBJECT, &object(value))?;
                world.write(
                    DATA,
                    eid,
                    N,
                    &if value % 3 == 0 {
                        Value::Null
                    } else {
                        value.into()
                    },
                )?;
                world.write(
                    DATA,
                    eid,
                    LIST,
                    &Value::array([value.into(), (-0.0).into()]),
                )?;
            }
        } else if at % 2 != 0 {
            world.query(&[POS])?;
        } else {
            world.query(&[DATA, EXTRA_28])?;
        }
    }
    Ok(())
}

fn object(v: i32) -> Value {
    match v.unsigned_abs() % 8 {
        0 => Value::object([("a", v.into()), ("b", (-0.0).into())]),
        1 => Value::object([("b", (-0.0).into()), ("a", v.into())]),
        2 => Value::object([
            ("a", Value::Undefined),
            (
                "list",
                Value::array([v.into(), f64::NAN.into(), Value::Undefined]),
            ),
        ]),
        3 => Node::Map(vec![
            ("é".into(), v.into()),
            (v.into(), Value::object([("deep", "日本".into())])),
        ])
        .into(),
        4 => Node::Set(vec![v.into(), "x".into()]).into(),
        5 => Value::Undefined,
        6 => "text😀".into(),
        _ => Value::array([
            Value::array([]),
            Node::Object(vec![]).into(),
            Value::Null,
            f64::INFINITY.into(),
        ]),
    }
}

fn share_or_edit(world: &mut World, mut eid: u32, at: usize, v: i32) -> Result<()> {
    let holders: Vec<_> = world
        .entities()
        .iter()
        .copied()
        .filter(|e| world.has_component(DATA, *e))
        .collect();
    if holders.is_empty() {
        return Ok(());
    }
    if !world.has_component(DATA, eid) {
        eid = holders[at % holders.len()];
    }
    let other = holders[(at >> 5) % holders.len()];
    match (at >> 2) % 7 {
        action @ (0 | 1) => {
            let field = if action == 0 { OBJECT } else { LIST };
            let source = world.read(DATA, other, field)?;
            world.write(DATA, eid, field, &source)?;
        }
        2 => {
            let wrapped = Value::object([
                ("list", world.read(DATA, other, LIST)?),
                ("inner", world.read(DATA, other, OBJECT)?),
            ]);
            world.write(DATA, eid, OBJECT, &wrapped)?;
        }
        3 => {
            let shared = object(v);
            world.write(DATA, other, OBJECT, &shared)?;
            world.write(DATA, eid, OBJECT, &shared)?;
        }
        4 => {
            if let Value::Object(list) = world.read(DATA, eid, LIST)? {
                let items = list.read().clone();
                world.write(DATA, eid, LIST, &items.into())?;
            }
        }
        _ => {
            let list = world.read(DATA, eid, LIST)?;
            if let Value::Object(items) = &list {
                if let Node::Array(elements) = &mut *items.write() {
                    elements.push(v.into());
                }
            }
            let mut target = world.read(DATA, eid, OBJECT)?;
            if v % 2 != 0 {
                if let Some(inner @ Value::Object(_)) = target.get("inner") {
                    target = inner;
                }
            }
            edit(target, list, v)?;
        }
    }
    Ok(())
}

fn edit(target: Value, list: Value, v: i32) -> Result<()> {
    let Value::Object(reference) = &target else {
        return Ok(());
    };
    let value = if v % 5 != 0 { v.into() } else { target.clone() };
    // A self-reference is a valid value. Release the exclusive borrow before
    // assigning an object property through Value::set.
    let mut node = reference.write();
    match &mut *node {
        Node::Array(items) => items.push(value),
        Node::Object(_) => {
            drop(node);
            target.set("a", value)?;
        }
        Node::Map(entries) => {
            let from = entries[0].1.clone();
            if let Some((_, old)) = entries.iter_mut().find(|(k, _)| *k == Value::from(v)) {
                *old = from;
            } else {
                entries.push((v.into(), from));
            }
        }
        Node::Set(items) => {
            let item = if v % 5 == 0 { list } else { v.into() };
            if !items.contains(&item) {
                items.push(item);
            }
        }
        _ => unreachable!("Only arrays, objects, maps and sets occur in these commands"),
    }
    Ok(())
}
