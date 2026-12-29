// The same seeded command stream as test/parity/values.test.ts. The page
// and the source compare values, key order and identity across all roots.
use super::*;
use std::collections::HashMap;
use std::fmt::Write;

const ALL: [usize; 3] = [DATA, OTHER, DEFAULT];

fn graph(v: i32) -> Value {
    let n = v.into();
    match v.unsigned_abs() % 10 {
        0 => Value::object([("a", n), ("b", (-0.0).into())]),
        1 => Value::object([("b", (-0.0).into()), ("a", n)]),
        2 => Value::object([
            ("a", Value::Undefined),
            ("list", Value::array([n, f64::NAN.into(), Value::Undefined])),
        ]),
        3 => Node::Map(vec![
            ("é".into(), n.clone()),
            (n, Value::object([("deep", "日本".into())])),
        ])
        .into(),
        4 => Node::Set(vec![n, "x".into()]).into(),
        5 => Value::Undefined,
        6 => Value::object([
            ("t", Node::Date(v as f64).into()),
            (
                "f",
                Node::Typed(TypedArray::F32(vec![v as f32, 0.5])).into(),
            ),
        ]),
        7 => Value::array([
            Value::array([]),
            Node::Object(Vec::new()).into(),
            Value::Null,
            f64::INFINITY.into(),
        ]),
        8 => Value::array([n, Value::Hole, "hole".into()]),
        _ => Value::object([("long", "x".repeat((300 + v) as usize).into())]),
    }
}

fn edit(w: &mut World, e: u32, v: i32) -> Result<()> {
    let list = w.read(DATA, e, LIST)?;
    if let Value::Object(items) = &list {
        if let Node::Array(items) = &mut *items.write() {
            items.push(v.into());
        }
    }
    let mut outer = w.read(DATA, e, OBJECT)?;
    if v % 2 != 0 {
        if let Some(inner @ Value::Object(_)) = outer.get("inner") {
            outer = inner;
        }
    }
    let Value::Object(node) = &outer else {
        return Ok(());
    };
    let item = if v % 5 != 0 { v.into() } else { outer.clone() };
    let mut guard = node.write();
    match &mut *guard {
        Node::Array(items) => items.push(item),
        Node::Map(items) => {
            let value = items
                .iter()
                .find(|(k, _)| *k == "é".into())
                .unwrap()
                .1
                .clone();
            if let Some((_, previous)) = items.iter_mut().find(|(k, _)| *k == v.into()) {
                *previous = value;
            } else {
                items.push((v.into(), value));
            }
        }
        Node::Set(items) => {
            let value = if v % 5 != 0 { v.into() } else { list };
            if !items.contains(&value) {
                items.push(value);
            }
        }
        Node::Object(_) => {
            drop(guard);
            if v % 7 != 0 {
                outer.set("a", item)?;
            } else {
                outer.delete("a");
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn command(w: &mut World, r: &mut Random) -> Result<()> {
    let v = r.index(200) as i32 - 100;
    let roll = r.roll();
    let live = w.entities();
    if live.is_empty() || (roll < 0.2 && live.len() < SIZE as usize - 5) {
        let e = w.add_entity()?;
        w.add_component(
            DATA,
            e,
            &Value::object([("s", format!("é{v}").into())]),
            true,
        )?;
        if v % 2 != 0 {
            w.add_component(OTHER, e, &Value::object([("k", v.into())]), true)?;
        }
        return Ok(());
    }
    let e = live[r.index(live.len())];
    let other = live[r.index(live.len())];
    let cid = ALL[r.index(ALL.len())];
    if roll < 0.26 {
        return w.remove_entity(e);
    }
    if roll < 0.34 {
        return w.add_component(cid, e, &Value::Undefined, v % 2 == 0);
    }
    if roll < 0.40 {
        return w.remove_component(cid, e);
    }
    if !w.has_component(DATA, e) || !w.has_component(DATA, other) {
        return Ok(());
    }
    let action = r.index(12);
    match action {
        0 => w.write(
            DATA,
            e,
            TEXT,
            &if v % 3 == 0 {
                String::new()
            } else {
                format!("日{v}")
            }
            .into(),
        ),
        1 => w.write(
            DATA,
            e,
            NUMBER,
            &if v % 3 == 0 { Value::Null } else { v.into() },
        ),
        2 => w.write(DATA, e, LIST, &Value::array([v.into(), (-0.0).into()])),
        3 => w.write(DATA, e, OBJECT, &graph(v)),
        4 | 5 => {
            let field = if action == 4 { OBJECT } else { LIST };
            let value = w.read(DATA, other, field)?;
            w.write(DATA, e, field, &value)
        }
        6 => {
            let outer = Value::object([
                ("list", w.read(DATA, other, LIST)?),
                ("inner", w.read(DATA, other, OBJECT)?),
            ]);
            w.write(DATA, e, OBJECT, &outer)
        }
        7 => {
            if w.has_component(OTHER, other) {
                let value = w.read(DATA, e, OBJECT)?;
                w.write(OTHER, other, 1, &value)?;
            }
            Ok(())
        }
        8 => {
            let value = graph(v);
            w.write(DATA, other, OBJECT, &value)?;
            w.write(DATA, e, OBJECT, &value)
        }
        _ => edit(w, e, v),
    }
}

pub(super) fn show(value: &Value, seen: &mut HashMap<usize, usize>, out: &mut String) {
    match value {
        Value::Number(n) => write!(out, "n{:016x}", n.to_bits()).unwrap(),
        Value::Object(object) => {
            if let Some(id) = seen.get(&object.id()) {
                write!(out, "ref{id};").unwrap();
                return;
            }
            seen.insert(object.id(), seen.len());
            match &*object.read() {
                Node::Array(items) | Node::Set(items) => {
                    out.push(if matches!(&*object.read(), Node::Array(_)) {
                        '['
                    } else {
                        '<'
                    });
                    for value in items {
                        show(value, seen, out);
                    }
                    out.push(']');
                }
                Node::Map(items) => {
                    out.push('(');
                    for (key, value) in items {
                        show(key, seen, out);
                        show(value, seen, out);
                    }
                    out.push(')');
                }
                Node::Object(items) => {
                    out.push('{');
                    for (key, value) in items {
                        write!(out, "{key:?}=").unwrap();
                        show(value, seen, out);
                    }
                    out.push('}');
                }
                Node::Date(ms) => write!(out, "date{}", ms.to_bits()).unwrap(),
                Node::Typed(items) => {
                    write!(out, "{}[", items.kind().name()).unwrap();
                    for value in items.values() {
                        show(&value, seen, out);
                    }
                    out.push(']');
                }
                Node::Projected { .. } => unreachable!(),
            }
        }
        _ => write!(out, "{value:?};").unwrap(),
    }
}

fn values(w: &World) -> Result<Vec<String>> {
    let mut seen = HashMap::new();
    let mut output = Vec::new();
    for c in ALL {
        for &e in w.entities() {
            if !w.has_component(c, e) {
                continue;
            }
            for field in 0..w.schema(c).fields.len() {
                let mut line = format!("{c}.{field}[{e}] ");
                show(&w.read_raw(c, e, field)?, &mut seen, &mut line);
                output.push(line);
            }
        }
    }
    Ok(output)
}

fn compare(page: &World, source: &World, seed: u32, tick: usize) -> Result<()> {
    assert_eq!(
        page.entities(),
        source.entities(),
        "seed {seed}, tick {tick}"
    );
    assert_eq!(page.frame(), source.frame(), "seed {seed}, tick {tick}");
    assert_eq!(
        page.peek(&[DATA])?,
        source.peek(&[DATA])?,
        "seed {seed}, tick {tick}"
    );
    assert_eq!(values(page)?, values(source)?, "seed {seed}, tick {tick}");
    Ok(())
}

fn commands(w: &mut World, rand: &mut Random) -> Result<()> {
    for _ in 0..rand.index(8) {
        command(w, rand)?;
    }
    Ok(())
}

#[test]
fn worker_replays_random_in_place_edits_and_live_loads() -> Result<()> {
    for seed in 0..25 {
        let mut rand = Random(seed);
        let drawn = Log::default();
        let expected = Log::default();
        let mut worker = open(SIZE, drawn.clone())?;
        let mut local = build_values(SIZE, expected.clone())?;
        let mut source = build_values(SIZE, Log::default())?;
        for tick in 0..50 {
            let mut copy = rand;
            commands(&mut local, &mut rand)?;
            if rand.roll() < 0.7 {
                local.step()?;
            }
            worker.post(move |w| {
                commands(w, &mut copy)?;
                if copy.roll() < 0.7 {
                    w.step()?;
                }
                Ok(())
            })?;
            worker.flush()?;
            compare(worker.world(), &local, seed, tick)?;
            if tick % 17 == 16 {
                for _ in 0..10 {
                    command(&mut source, &mut rand)?;
                }
                let mode = MODES[(seed as usize + 1) % 3];
                let bytes = source.serialize_binary()?;
                worker.post(move |w| {
                    let mut other = build_values(SIZE, Log::default())?;
                    other.load_binary(&bytes)?;
                    w.deserialize_world(&other.serialize_world(mode)?)
                })?;
                worker.flush()?;
                compare(worker.world(), &source, seed, tick)?;
                let mode = MODES[seed as usize % 3];
                roundtrip(&mut local, mode)?;
                let bytes = local.serialize_binary()?;
                worker.post(move |w| {
                    w.load_binary(&bytes)?;
                    roundtrip(w, mode)
                })?;
                worker.flush()?;
                compare(worker.world(), &local, seed, tick)?;
            }
            if !local.entities().is_empty() && rand.roll() >= 0.3 && rand.roll() < 0.5 {
                local.step_draw()?;
                worker.step_draw()?;
                assert_eq!(
                    std::mem::take(&mut *drawn.lock().unwrap()),
                    std::mem::take(&mut *expected.lock().unwrap()),
                    "seed {seed}, tick {tick}"
                );
            }
        }
        worker.close()?;
    }
    Ok(())
}

#[test]
fn worker_follows_random_dynamic_value_deltas() -> Result<()> {
    for seed in 0..25 {
        let mut rand = Random(seed);
        let mut worker = open(SIZE, Log::default())?;
        let mut source = build_values(SIZE, Log::default())?;
        add(&mut source, Value::Undefined)?;
        let mut stream = DeltaSerializer::new();
        let baseline = stream.serialize(&mut source)?;
        worker.post(move |w| w.load_binary(&baseline))?;
        worker.flush()?;
        for tick in 0..40 {
            commands(&mut source, &mut rand)?;
            let bytes = stream.serialize(&mut source)?;
            worker.post(move |w| w.apply_delta(&bytes))?;
            worker.flush()?;
            compare(worker.world(), &source, seed, tick)?;
        }
        worker.close()?;
    }
    Ok(())
}
