// Mirrors test/parity/values.test.ts with a native simulation thread.
use super::*;
use std::sync::mpsc;

const DATA: usize = 0;
const DEFAULT: usize = 1;
const OTHER: usize = 2;
const NUMBER: usize = 0;
const TEXT: usize = 1;
const OBJECT: usize = 2;
const LIST: usize = 3;
const SIZE: u32 = 40;

struct VaDraw(Log);
impl DrawSystem for VaDraw {
    fn run(&self, w: &World, eid: u32) -> Result<()> {
        let data = [TEXT, OBJECT, NUMBER, LIST].map(|field| w.read_raw(DATA, eid, field).unwrap());
        let data = Value::array(data);
        let text = match data.stringify() {
            Ok(text) => text,
            Err(reason) if reason == "Converting circular structure to JSON" => {
                let mut out = String::new();
                sessions::show(&data, &mut Default::default(), &mut out);
                out
            }
            Err(reason) => return Err(reason),
        };
        self.0.lock().unwrap().push(format!("{eid} {text}"));
        Ok(())
    }
}

fn build_values(size: u32, log: Log) -> Result<World> {
    use FieldType::*;
    let mut r = Registry::new();
    r.register(
        Schema::new("VaData")
            .field(Field::new("s", String).default_value("q"))
            .field(Field::new("o", Object))
            .field(Field::new("n", Number).nullable())
            .field(Field::new("list", Array(Box::new(Number)))),
    )?;
    r.register(
        Schema::new("VaOther")
            .field(Field::new("o", Object))
            .field(Field::new("k", Int16)),
    )?;
    r.register(
        Schema::new("VaDefault").field(
            Field::new("list", Array(Box::new(Number)))
                .default_value(Value::array([1.into(), 2.into()])),
        ),
    )?;
    r.system(SystemDescriptor::draw(
        "VaDraw",
        vec!["VaData".into()],
        move || VaDraw(log.clone()),
    ))?;
    r.create_world(size, WorldOptions::default())
}
fn open(size: u32, log: Log) -> Result<WorldWorker> {
    WorldWorker::spawn(build_values(size, log)?, move || {
        build_values(size, Log::default())
    })
}
fn add(w: &mut World, object: Value) -> Result<u32> {
    let e = w.add_entity()?;
    w.add_component(DATA, e, &Value::Undefined, true)?;
    w.write(DATA, e, OBJECT, &object)?;
    Ok(e)
}
fn object(w: &World, e: u32) -> Value {
    w.read_raw(DATA, e, OBJECT).unwrap()
}

#[test]
fn defaults_draw_and_all_fields_without_a_step() -> Result<()> {
    let drawn = Log::default();
    let mut worker = open(SIZE, drawn.clone())?;
    worker.post(|w| {
        let eid = w.add_entity()?;
        w.add_component(DEFAULT, eid, &Value::Undefined, true)?;
        w.add_component(
            DATA,
            eid,
            &Value::object([
                ("s", "日本".into()),
                ("n", 5.into()),
                ("list", Value::array([3.into()])),
                (
                    "o",
                    Value::object([(
                        "a",
                        Value::array([1.into(), Value::object([("b", 2.into())])]),
                    )]),
                ),
            ]),
            true,
        )
    })?;
    worker.flush()?;
    let page = worker.world();
    assert_eq!(page.frame(), 0.0);
    assert_eq!(page.read_raw(DEFAULT, 0, 0)?.stringify()?, "[1,2]");
    assert_eq!(page.read_raw(DATA, 0, TEXT)?, "日本".into());
    assert_eq!(page.read_raw(DATA, 0, NUMBER)?, 5.into());
    assert_eq!(page.read_raw(DATA, 0, LIST)?.stringify()?, "[3]");
    assert_eq!(object(page, 0).stringify()?, r#"{"a":[1,{"b":2}]}"#);
    assert_eq!(page.schema(DATA).name, "VaData");
    worker.step_draw()?;
    assert_eq!(
        *drawn.lock().unwrap(),
        [r#"0 ["日本",{"a":[1,{"b":2}]},5,[3]]"#]
    );
    worker.close()
}

#[test]
fn unchanged_single_and_edited_shared_objects_keep_page_identity() -> Result<()> {
    let mut worker = open(SIZE, Log::default())?;
    worker.post(|w| {
        let value = Value::object([("hp", 1.into()), ("bag", Value::array(["a".into()]))]);
        add(w, value.clone())?;
        add(w, value)?;
        add(w, Value::object([("hp", 1.into())]))?;
        w.write(DATA, 2, LIST, &Value::array([1.into()]))?;
        w.step()
    })?;
    worker.flush()?;
    let before = object(worker.world(), 0);
    let single = object(worker.world(), 2);
    let list = worker.world().read_raw(DATA, 2, LIST)?;
    assert!(before.same(&object(worker.world(), 1)));
    worker.post(|w| {
        w.read(DATA, 1, OBJECT)?
            .get("bag")
            .unwrap()
            .set("1", "b".into())?;
        w.read(DATA, 2, OBJECT)?.set("hp", 1.into())?;
        w.write(DATA, 2, TEXT, &"other".into())?;
        w.step()
    })?;
    worker.flush()?;
    assert!(before.same(&object(worker.world(), 0)));
    assert!(before.same(&object(worker.world(), 1)));
    assert_eq!(before.stringify()?, r#"{"hp":1,"bag":["a","b"]}"#);
    assert!(single.same(&object(worker.world(), 2)));
    assert!(list.same(&worker.world().read_raw(DATA, 2, LIST)?));
    worker.close()
}

fn money(amount: i32) -> Value {
    Node::Projected {
        source: Value::object([("amount", amount.into())]),
        to_json: |source| Ok(Value::object([("euro", source.get("amount").unwrap())])),
    }
    .into()
}

fn set_amount(value: &Value, amount: i32) -> Result<()> {
    let Value::Object(value) = value else {
        panic!("expected money")
    };
    let Node::Projected { source, .. } = &*value.read() else {
        panic!("expected projection")
    };
    source.set("amount", amount.into())
}

#[test]
fn edits_reach_remaining_holders_when_an_outer_object_releases_them() -> Result<()> {
    let mut worker = open(SIZE, Log::default())?;
    worker.post(|w| {
        let x = Value::object([("hp", 1.into())]);
        let y = Value::object([("hp", 1.into())]);
        let z = money(1);
        let outer = Value::object([("x", x.clone())]);
        add(w, x.clone())?;
        add(w, x)?;
        add(w, outer.clone())?;
        add(w, outer)?;
        w.write(DATA, 0, LIST, &Value::array([y.clone(), z.clone()]))?;
        w.write(DATA, 1, LIST, &Value::object([("y", y), ("z", z)]))?;
        w.step()
    })?;
    worker.flush()?;
    let child = worker.world().read_raw(DATA, 0, LIST)?.get("0").unwrap();
    worker.post(|w| {
        w.read(DATA, 1, OBJECT)?.set("hp", 2.into())?;
        w.write(DATA, 1, OBJECT, &"none".into())?;
        let holder = w.read(DATA, 1, LIST)?;
        holder.get("y").unwrap().set("hp", 2.into())?;
        set_amount(&holder.get("z").unwrap(), 2)?;
        holder.set("y", Value::Null)?;
        holder.set("z", Value::Null)?;
        let outer = w.read(DATA, 2, OBJECT)?;
        outer.get("x").unwrap().set("hp", 3.into())?;
        outer.set("x", Value::Null)?;
        w.step()
    })?;
    worker.flush()?;
    assert_eq!(object(worker.world(), 0).stringify()?, r#"{"hp":3}"#);
    assert_eq!(object(worker.world(), 3).stringify()?, r#"{"x":null}"#);
    assert_eq!(
        worker.world().read_raw(DATA, 0, LIST)?.stringify()?,
        r#"[{"hp":2},{"euro":2}]"#
    );
    assert_eq!(
        worker.world().read_raw(DATA, 1, LIST)?.stringify()?,
        r#"{"y":null,"z":null}"#
    );
    assert_eq!(child.get("hp"), Some(2.into()));
    worker.close()
}

#[test]
fn adding_a_holder_or_mutating_a_projection_refreshes_other_holders() -> Result<()> {
    let mut worker = open(SIZE, Log::default())?;
    worker.post(|w| {
        add(w, money(1))?;
        add(w, Value::Undefined)?;
        add(w, Value::Undefined)?;
        w.step()
    })?;
    worker.flush()?;
    worker.post(|w| {
        let value = w.read_raw(DATA, 0, OBJECT)?;
        set_amount(&value, 2)?;
        w.write(DATA, 1, OBJECT, &value)?;
        w.write(DATA, 2, OBJECT, &Value::object([("money", value)]))?;
        w.step()
    })?;
    worker.flush()?;
    for eid in [0, 1] {
        assert_eq!(object(worker.world(), eid).get("euro"), Some(2.into()));
    }
    worker.post(|w| {
        set_amount(&w.read(DATA, 0, OBJECT)?, 6)?;
        w.step()
    })?;
    worker.flush()?;
    assert_eq!(object(worker.world(), 0).get("euro"), Some(6.into()));
    assert_eq!(
        object(worker.world(), 2).get("money").unwrap().get("euro"),
        Some(6.into())
    );
    worker.close()
}

#[test]
fn self_and_mutual_cycles_preserve_cross_column_identity() -> Result<()> {
    let mut worker = open(SIZE, Log::default())?;
    worker.post(|w| {
        let x = Value::object([("name", "x".into())]);
        let y = Value::object([("name", "y".into()), ("x", x.clone())]);
        x.set("self", x.clone())?;
        x.set("y", y.clone())?;
        add(w, x)?;
        add(w, y.clone())?;
        w.add_component(OTHER, 0, &Value::Undefined, true)?;
        w.write(OTHER, 0, 1, &y)?;
        w.step()
    })?;
    worker.flush()?;
    let x = object(worker.world(), 0);
    let y = object(worker.world(), 1);
    assert!(x.same(&x.get("self").unwrap()));
    assert!(y.same(&x.get("y").unwrap()));
    assert!(x.same(&y.get("x").unwrap()));
    assert!(y.same(&worker.world().read_raw(OTHER, 0, 1)?));
    worker.post(|w| w.read(DATA, 1, OBJECT)?.set("name", "edited".into()))?;
    worker.flush()?;
    assert!(x.same(&object(worker.world(), 0)));
    assert!(x.same(&y.get("x").unwrap()));
    assert!(y.same(&x.get("y").unwrap()));
    assert_eq!(y.get("name"), Some("edited".into()));
    worker.close()
}

#[test]
fn failed_projection_keeps_last_good_value_and_publishes_other_cells() -> Result<()> {
    let mut worker = open(SIZE, Log::default())?;
    worker.post(|w| {
        add(w, Value::object([("old", true.into())]))?;
        add(w, Value::Undefined)?;
        w.step()
    })?;
    worker.flush()?;
    worker.post(|w| {
        let broken = Node::Projected {
            source: Value::Null,
            to_json: |_| Err("no json".into()),
        };
        w.write(DATA, 0, OBJECT, &broken.into())?;
        w.write(DATA, 1, TEXT, &"c".into())?;
        w.step()
    })?;
    assert_eq!(worker.flush().unwrap_err(), "no json");
    assert_eq!(worker.world().read_raw(DATA, 1, TEXT)?, "c".into());
    assert_eq!(object(worker.world(), 0).get("old"), Some(true.into()));
    worker.post(|w| {
        w.write(DATA, 0, OBJECT, &Value::object([("fine", 1.into())]))?;
        w.step()
    })?;
    worker.flush()?;
    assert_eq!(object(worker.world(), 0).get("fine"), Some(1.into()));
    worker.close()
}

#[test]
fn large_pages_and_shape_table_overflow() -> Result<()> {
    let mut worker = open(400, Log::default())?;
    worker.post(|w| {
        for i in 0..350 {
            add(
                w,
                Value::object([(format!("key{i}"), i.into()), ("all".into(), true.into())]),
            )?;
        }
        w.step()
    })?;
    worker.flush()?;
    for i in 0..350 {
        assert_eq!(
            object(worker.world(), i).get(&format!("key{i}")),
            Some(i.into())
        );
    }
    worker.post(|w| {
        for i in 0..350 {
            w.read(DATA, i, OBJECT)?
                .set(&format!("key{i}"), "x".into())?;
        }
        w.step()
    })?;
    worker.flush()?;
    for i in 0..350 {
        assert_eq!(
            object(worker.world(), i).get(&format!("key{i}")),
            Some("x".into())
        );
    }
    for i in 0..40 {
        worker.post(move |w| {
            w.write(DATA, 0, TEXT, &"é日".repeat(20_000 + i * 3_000).into())?;
            w.write(
                DATA,
                0,
                LIST,
                &Value::array((0..5000 + i).map(|j| Value::from((i * j) as u32))),
            )?;
            w.step()
        })?;
        worker.flush()?;
        assert_eq!(
            worker.world().read_raw(DATA, 0, TEXT)?,
            "é日".repeat(20_000 + i * 3_000).into()
        );
        let list = worker.world().read_raw(DATA, 0, LIST)?;
        assert_eq!(list.get("length"), Some(((5000 + i) as u32).into()));
        for j in 0..5000 + i {
            assert_eq!(list.get(&j.to_string()), Some(((i * j) as u32).into()));
        }
    }
    worker.close()
}

#[test]
fn a_concurrent_load_preserves_all_values_until_draw_finishes() -> Result<()> {
    use std::cell::RefCell;
    use std::rc::Rc;
    type Pending = Rc<RefCell<Option<WorldPort>>>;
    struct PublishDuringDraw(Pending, Log);
    impl DrawSystem for PublishDuringDraw {
        fn run(&self, world: &World, eid: u32) -> Result<()> {
            if let Some(port) = self.0.borrow_mut().take() {
                let (send, arrived) = mpsc::channel();
                port.post(|w| {
                    let mut smaller = build_values(SIZE, Log::default())?;
                    smaller.add_entity()?;
                    w.load_binary(&smaller.serialize_binary()?)
                })?;
                port.post(move |_| send.send(()).map_err(|e| e.to_string()))?;
                arrived
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
            }
            self.1.lock().unwrap().push(format!(
                "{eid} {} {}",
                world.read_raw(DATA, eid, TEXT)?.stringify()?,
                object(world, eid).stringify()?
            ));
            Ok(())
        }
    }
    let pending = Pending::default();
    let log = Log::default();
    let mut page = build_values(SIZE, Log::default())?;
    // Separate page-only system instances can use non-Send renderer resources.
    let mut registry = Registry::new();
    for &cid in page.component_list() {
        registry.register(page.schema(cid).clone())?;
    }
    let draw = PublishDuringDraw(pending.clone(), log.clone());
    registry.system(SystemDescriptor::draw(
        "VaDraw",
        vec!["VaData".into()],
        move || PublishDuringDraw(draw.0.clone(), draw.1.clone()),
    ))?;
    page = registry.create_world(SIZE, WorldOptions::default())?;
    let mut worker = WorldWorker::spawn(page, || build_values(SIZE, Log::default()))?;
    worker.post(|w| {
        for i in 1..=3 {
            let id = add(w, Value::object([("v", i.into())]))?;
            w.write(DATA, id, TEXT, &format!("s{i}").into())?;
        }
        w.step()
    })?;
    worker.flush()?;
    *pending.borrow_mut() = Some(worker.port());
    worker.step_draw()?;
    assert_eq!(
        *log.lock().unwrap(),
        [
            r#"0 "s1" {"v":1}"#,
            r#"1 "s2" {"v":2}"#,
            r#"2 "s3" {"v":3}"#
        ]
    );
    worker.flush()?;
    assert_eq!(worker.world().entities(), &[0]);
    assert!(!worker.world().has_component(DATA, 0));
    worker.close()
}

#[path = "value_sessions.rs"]
mod sessions;
