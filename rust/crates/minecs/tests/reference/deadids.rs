//! test/parity/deadids.test.ts. A disabled component loses its mask but
//! retains query membership until an actual removal.
use super::*;
use std::{cell::RefCell, rc::Rc};

type Log = Rc<RefCell<Vec<(&'static str, u32)>>>;
struct Watch(&'static str, Log);

impl System for Watch {
    fn run(&self, w: &mut World, eid: u32) -> Result<()> {
        if self.0 == "A" {
            w.add_component(2, eid, &Value::Undefined, true)?;
        }
        Ok(())
    }
    fn cleanup(&self, _: &mut World, eid: u32) -> Result<()> {
        self.1.borrow_mut().push((self.0, eid));
        Ok(())
    }
}

fn setup() -> Result<(Registry, Log)> {
    let mut r = Registry::new();
    r.register(Schema::new("A").field(Field::new("x", FieldType::Number)))?;
    r.register(Schema::new("B"))?;
    r.register(Schema::new("C"))?;
    for i in 0..32 {
        r.register(Schema::new(format!("Fill{i}")))?;
    }
    r.register(Schema::new("ZLast"))?;
    let log = Log::default();
    for (name, query) in [("A", vec!["A"]), ("B", vec!["B"]), ("AB", vec!["A", "B"])] {
        let events = log.clone();
        r.system(SystemDescriptor::new(
            name,
            query.into_iter().map(String::from).collect(),
            move || Watch(name, events.clone()),
        ))?;
    }
    Ok((r, log))
}

fn three(r: &Registry) -> Result<World> {
    let mut w = r.create_world(64, Default::default())?;
    for _ in 0..3 {
        let id = spawn(&mut w, 0)?;
        w.set_number(0, id, 0, id.into());
    }
    Ok(w)
}

#[test]
fn deferred_removal_after_disable_and_recycling() -> Result<()> {
    let (r, log) = setup()?;
    for remove_disabled in [false, true] {
        let mut w = three(&r)?;
        w.disable_component(0, 1)?;
        assert_eq!(w.query(&[0])?, [0, 1, 2]);
        assert!(!w.has_component(0, 1));
        assert_eq!(w.number(0, 1, 0), 1.);
        if remove_disabled {
            w.remove_component(0, 1)?;
        }
        assert!(log.borrow().is_empty());
        let spare = w.add_entity()?;
        w.remove_entity(spare)?;
        w.remove_entity(1)?;
        assert_eq!(log.take(), [("A", 1)]);
        assert_eq!(w.queries()[0].members.dense, [0, 1, 2]);
        assert_eq!(w.queries()[0].to_remove.dense, [1]);
        assert_eq!(w.peek(&[0])?, [0, 2]);
        assert_alive(&w);
        if remove_disabled {
            assert_eq!(w.add_entity()?, 1);
            assert!(!w.has_component(0, 1));
        }
        w.step()?;
        assert_eq!(w.query(&[2])?, [0, 2]);
        assert_eq!(w.query(&[0])?, [0, 2]);
        assert!(!w.query_has(&[0], 1));
    }

    let mut w = three(&r)?;
    w.disable_component(0, 1)?;
    w.add_component(0, 1, &Value::object([("x", 7.into())]), true)?;
    assert_eq!(w.query(&[0])?, [0, 1, 2]);
    assert_eq!(w.number(0, 1, 0), 7.);
    assert!(log.borrow().is_empty());
    Ok(())
}

#[test]
fn cleanup_order_survives_disabling_one_or_both_components() -> Result<()> {
    let (r, log) = setup()?;
    for disabled in [vec![], vec![0], vec![1], vec![0, 1]] {
        let mut w = r.world()?;
        let id = spawn(&mut w, 0)?;
        w.add_component(1, id, &Value::Undefined, true)?;
        for cid in disabled {
            w.disable_component(cid, id)?;
        }
        assert!(log.borrow().is_empty());
        w.remove_entity(id)?;
        w.remove_entity(id)?;
        assert_eq!(log.take(), [("B", id), ("AB", id), ("A", id)]);
        assert_alive(&w);
    }
    let mut w = r.world()?;
    let last = w.component_id("ZLast")?;
    assert_eq!(w.component_layout(last).0, 1);
    let id = spawn(&mut w, last)?;
    assert_eq!(w.query(&[last])?, [id]);
    w.disable_component(last, id)?;
    w.remove_entity(id)?;
    assert!(w.query(&[last])?.is_empty());
    Ok(())
}

#[test]
fn disabled_membership_survives_every_join_mode_and_delta_takeover() -> Result<()> {
    let (r, log) = setup()?;
    for mode in MODES.into_iter().map(Some).chain([None]) {
        let mut host = three(&r)?;
        let mut peer = r.create_world(64, Default::default())?;
        let mut deltas = DeltaSerializer::new();
        if mode.is_none() {
            peer.load_binary(deltas.serialize_view(&mut host)?)?;
        }
        host.disable_component(0, 1)?;
        if let Some(mode) = mode {
            peer.deserialize_world(&host.serialize_world(mode)?)?;
        } else {
            peer.apply_delta(deltas.serialize_view(&mut host)?)?;
        }
        for w in [&mut host, &mut peer] {
            assert_eq!(w.peek(&[0])?, [0, 1, 2]);
            assert!(!w.has_component(0, 1));
            w.remove_entity(1)?;
            assert_eq!(log.take(), [("A", 1)]);
            assert_eq!(w.query(&[0])?, [0, 2]);
            assert_alive(w);
        }
        assert_eq!(host.serialize_binary()?, peer.serialize_binary()?);
        host.step()?;
        peer.step()?;
        assert_eq!(host.serialize_binary()?, peer.serialize_binary()?);
    }
    Ok(())
}

struct Late(&'static str, Log);
impl System for Late {
    fn cleanup(&self, w: &mut World, id: u32) -> Result<()> {
        self.1.borrow_mut().push((self.0, id));
        if self.0 == "A" {
            w.add_component(1, id, &Value::Undefined, true)?;
            w.disable_component(1, id)?;
        }
        Ok(())
    }
}

#[test]
fn cleanup_observes_a_component_an_earlier_hook_added_and_disabled() -> Result<()> {
    let mut r = Registry::new();
    let log = Log::default();
    for name in ["A", "Late"] {
        let events = log.clone();
        r.register(Schema::new(name))?;
        r.system(SystemDescriptor::new(name, vec![name.into()], move || {
            Late(name, events.clone())
        }))?;
    }
    let mut w = r.world()?;
    let id = spawn(&mut w, 0)?;
    w.remove_entity(id)?;
    assert_eq!(log.take(), [("A", id), ("Late", id)]);
    assert!(!w.entity_exists(id));
    assert!(w.query(&[1])?.is_empty());
    Ok(())
}
