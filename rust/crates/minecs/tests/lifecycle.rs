use minecs::*;
use serde_json::{Value as Json, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Log = Rc<RefCell<Vec<Json>>>;
struct Trace(&'static str, Log);
impl System for Trace {
    fn init(&self, _: &mut World, eid: u32) -> Result<()> {
        self.1.borrow_mut().push(json!([self.0, "init", eid]));
        Ok(())
    }
    fn cleanup(&self, w: &mut World, eid: u32) -> Result<()> {
        self.1
            .borrow_mut()
            .push(json!([self.0, "cleanup", eid, w.number(0, eid, 0)]));
        Ok(())
    }
    fn run(&self, _: &mut World, eid: u32) -> Result<()> {
        self.1.borrow_mut().push(json!([self.0, "run", eid]));
        Ok(())
    }
    fn destroy(&self, _: &mut World) -> Result<()> {
        self.1.borrow_mut().push(json!([self.0, "destroy"]));
        Ok(())
    }
}

#[test]
fn characterization_matches_typescript() -> Result<()> {
    let expected: Json = serde_json::from_str(include_str!(
        "../../../../parity/reports/characterization.json"
    ))
    .unwrap();
    let mut r = Registry::new();
    r.register(Schema::new("A").field(Field::new("n", FieldType::Number)))?;
    r.register(Schema::new("B"))?;
    r.register(Schema::new("C").field(Field::new("s", FieldType::String).required()))?;
    let events = Log::default();
    for (name, depth, query) in [
        ("pair", 0, vec!["A".into(), "B".into()]),
        ("single", 1, vec!["A".into()]),
        ("draw", 2, vec!["A".into()]),
    ] {
        let log = events.clone();
        let mut s = SystemDescriptor::new(name, query, move || Trace(name, log.clone()));
        s.depth = f64::from(depth);
        s.draw = name == "draw";
        r.system(s)?;
    }
    let mut w = r.create_world(100, Default::default())?;
    for i in 0..4 {
        let e = w.add_entity()?;
        w.add_component(1, e, &Value::Undefined, true)?;
        w.add_component(0, e, &Value::object([("n", (i as f64 + 0.5).into())]), true)?;
    }
    assert_eq!(Json::Array(events.take()), expected["initial"]);
    assert_eq!(json!(w.query(&[])?), expected["emptyFirst"]);
    w.remove_component(0, 1)?;
    w.disable_component(0, 0)?;
    assert_eq!(
        json!([
            w.query_has(&[0], 1),
            w.peek(&[0])?,
            w.queries()[1].members.dense
        ]),
        expected["pending"]
    );
    w.step_draw()?;
    assert_eq!(json!(w.queries()[1].members.dense), expected["afterDraw"]);
    w.add_component(0, 1, &Value::Undefined, false)?;
    w.remove_entity(2)?;
    let a = w.add_entity()?;
    w.remove_entity(0)?;
    assert_eq!(json!([a, w.add_entity()?]), expected["reuse"]);
    w.step()?;
    assert_eq!(json!(w.query(&[])?), expected["emptyAfter"]);
    assert_eq!(
        w.serialize_json()?.to_json()["residual"],
        expected["leftovers"]
    );
    assert_eq!(w.snapshot().to_json(), expected["snapshot"]);
    w.add_component(2, 1, &Value::object([("s", "a".into())]), true)?;
    let err = r
        .deserialize_world(&w.serialize_world(SerialMode::Json)?, Default::default())
        .err()
        .unwrap();
    assert_eq!(err, expected["jsonRequired"]);
    w.delete_world();
    assert_eq!(Json::Array(events.take()), expected["events"]);
    Ok(())
}

struct Recursive;
impl System for Recursive {
    fn init(&self, w: &mut World, e: u32) -> Result<()> {
        if e == 5 {
            w.remove_component(0, e)?;
        }
        Ok(())
    }
    fn cleanup(&self, w: &mut World, e: u32) -> Result<()> {
        match e {
            0 => w.remove_entity(e),
            1 => w.add_component(1, e, &Value::Undefined, true),
            2 => {
                w.remove_component(1, e)?;
                w.add_component(1, e, &Value::Undefined, true)
            }
            3 => w.remove_entity(4),
            _ => Ok(()),
        }
    }
}
#[test]
fn cleanup_reentrancy_and_init_removal() -> Result<()> {
    let mut r = Registry::new();
    for name in ["A", "B"] {
        r.register(Schema::new(name))?;
    }
    r.system(SystemDescriptor::new("nested", vec!["A".into()], || {
        Recursive
    }))?;
    let mut w = r.create_world(8, Default::default())?;
    w.query(&[0, 1])?;
    w.query(&[1])?;
    for _ in 0..6 {
        let e = w.add_entity()?;
        if e != 1 {
            w.add_component(1, e, &Value::Undefined, true)?;
        }
        w.add_component(0, e, &Value::Undefined, true)?;
    }
    assert_eq!(w.query(&[0, 1])?, [0, 2, 3, 4]);
    for e in 0..5 {
        w.remove_entity(e)?;
    }
    assert_eq!(w.removed(), [0, 1, 2, 4, 3]);
    assert_eq!(w.entities(), [5]);
    assert!(w.query(&[0])?.is_empty());
    assert!(w.query(&[0, 1])?.is_empty());
    assert_eq!(w.query(&[1])?, [5]);
    Ok(())
}

struct Live {
    calls: Log,
    action: &'static str,
    replaced: Cell<bool>,
}
impl System for Live {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        let label = if self.replaced.get() {
            "replaced"
        } else {
            self.action
        };
        self.calls.borrow_mut().push(json!([label, e]));
        match self.action {
            "append" if e < 2 => {
                let e = w.add_entity()?;
                w.add_component(0, e, &Value::Undefined, true)?;
            }
            "remove" if e == 0 => w.remove_entity(2)?,
            "replace" => self.replaced.set(true),
            "throw" if e == 1 => return Err("stop".into()),
            _ => {}
        }
        Ok(())
    }
}
#[test]
fn live_loop_observes_mutations_and_stops_on_error() -> Result<()> {
    for action in ["append", "remove", "replace", "throw", "plain"] {
        let mut r = Registry::new();
        r.register(Schema::new("A"))?;
        let calls = Log::default();
        for name in [action, "second"] {
            let calls = calls.clone();
            r.system(SystemDescriptor::new(name, vec!["A".into()], move || {
                Live {
                    calls: calls.clone(),
                    action: name,
                    replaced: Cell::new(false),
                }
            }))?;
        }
        let mut w = r.world()?;
        for _ in 0..3 {
            let e = w.add_entity()?;
            w.add_component(0, e, &Value::Undefined, true)?;
        }
        if action == "throw" {
            assert_eq!(w.step().unwrap_err(), "stop");
            assert_eq!(json!(calls.take()), json!([["throw", 0], ["throw", 1]]));
            continue;
        }
        w.step()?;
        let n = if action == "append" { 5 } else { 3 };
        let mut expected = (0..n)
            .map(|i| {
                json!([
                    if i > 0 && action == "replace" {
                        "replaced"
                    } else {
                        action
                    },
                    i
                ])
            })
            .collect::<Vec<_>>();
        expected.extend((0..if action == "remove" { 2 } else { n }).map(|i| json!(["second", i])));
        assert_eq!(calls.take(), expected);
    }
    Ok(())
}

struct Draw;
impl System for Draw {
    fn run_all(&self, w: &mut World, _: usize) -> Result<()> {
        assert_eq!(w.query(&[0])?, [3, 1, 4]);
        assert!(!w.query_has(&[0], 0));
        assert!(w.query_has(&[0, 1], 1));
        assert_eq!(w.query(&[1, 0])?, [1]);
        w.sort_query(&[0], |a, b| a.cmp(&b))?;
        if w.frame() == 0.0 {
            w.step()?;
        }
        Err("draw failed".into())
    }
}
#[test]
fn read_only_queries_nested_step_and_error_restoration() -> Result<()> {
    let mut r = Registry::new();
    for name in ["A", "B"] {
        r.register(Schema::new(name))?;
    }
    let mut draw = SystemDescriptor::new("draw", vec!["A".into()], || Draw);
    draw.draw = true;
    r.system(draw)?;
    let mut w = r.world()?;
    for _ in 0..5 {
        let e = w.add_entity()?;
        w.add_component(0, e, &Value::Undefined, true)?;
    }
    w.add_component(1, 1, &Value::Undefined, true)?;
    w.remove_component(0, 0)?;
    w.remove_entity(2)?;
    // Reverse pending order removes 2 first (swapping 4), then 0 (swapping 3).
    assert_eq!(w.peek(&[0])?, [3, 1, 4]);
    assert_eq!(w.step_draw().unwrap_err(), "draw failed");
    assert_eq!(w.frame(), 1.0);
    assert_eq!(w.run_system("draw").unwrap_err(), "draw failed");
    assert_eq!(w.queries().len(), 1);
    assert!(w.queries()[0].dirty);
    assert_eq!(w.queries()[0].members.dense, [0, 1, 2, 3, 4]);
    assert!(w.query_has(&[0], 0));
    assert_eq!(w.query(&[0])?, [3, 1, 4]);
    assert!(!w.queries()[0].dirty);
    Ok(())
}
