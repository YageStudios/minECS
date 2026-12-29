//! test/parity/order.test.ts
use super::*;
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Renderer {
    first: RefCell<Vec<u32>>,
    late: RefCell<Vec<u32>>,
    nested: Cell<bool>,
}
impl System for Renderer {
    fn run_all(&self, w: &mut World, _: usize) -> Result<()> {
        let members = w.query(&[0])?.to_vec();
        let late = w.query(&[0, 2])?.to_vec();
        for id in 0..w.entity_cursor() {
            assert_eq!(w.query_has(&[0], id), members.contains(&id));
            assert_eq!(w.query_has(&[0, 2], id), late.contains(&id));
        }
        self.first.replace(members);
        self.late.replace(late);
        w.sort_query(&[0], |a, b| b.cmp(&a))?;
        if self.nested.get() {
            w.step()?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Each(RefCell<Vec<u32>>);
impl System for Each {
    fn run(&self, _: &mut World, id: u32) -> Result<()> {
        self.0.borrow_mut().push(id);
        Ok(())
    }
}

#[derive(Default)]
struct Simulation(RefCell<Vec<Vec<u32>>>);
impl System for Simulation {
    fn run_all(&self, w: &mut World, _: usize) -> Result<()> {
        self.0.borrow_mut().push(w.query(&[0])?.to_vec());
        self.0.borrow_mut().push(w.query(&[0, 2])?.to_vec());
        Ok(())
    }
}

fn registry() -> Result<Registry> {
    let mut r = Registry::new();
    for name in ["A", "B", "Late"] {
        r.register(Schema::new(name))?;
    }
    let mut draw = SystemDescriptor::new("all", vec!["A".into()], Renderer::default);
    draw.draw = true;
    draw.run_empty = true;
    r.system(draw)?;
    let mut each = SystemDescriptor::new("each", vec!["B".into()], Each::default);
    each.draw = true;
    r.system(each)?;
    let mut sim = SystemDescriptor::new("simulation", vec!["B".into()], Simulation::default);
    sim.run_empty = true;
    r.system(sim)?;
    Ok(r)
}

fn pending(r: &Registry) -> Result<World> {
    let mut w = r.create_world(100, Default::default())?;
    for _ in 0..5 {
        let id = spawn(&mut w, 0)?;
        w.add_component(1, id, &Value::Undefined, true)?;
    }
    w.remove_component(0, 0)?;
    w.remove_component(1, 0)?;
    w.remove_entity(2)?;
    Ok(w)
}

#[test]
fn rendering_reads_committed_order_without_changing_snapshots_or_pending_removals() -> Result<()> {
    let r = registry()?;
    let mut w = pending(&r)?;
    w.add_component(2, 1, &Value::Undefined, true)?;
    let bytes = w.serialize_binary()?;
    let draw = w.get_system_as::<Renderer>("all").unwrap();
    let each = w.get_system_as::<Each>("each").unwrap();
    for direct in [false, true] {
        if direct {
            w.run_system("all")?;
            w.run_system("each")?;
        } else {
            w.step_draw()?;
        }
        assert_eq!(draw.first.take(), [3, 1, 4]);
        assert_eq!(each.0.take(), [3, 1, 4]);
        assert_eq!(draw.late.take(), [1]);
        assert_eq!(w.serialize_binary()?, bytes);
        assert_eq!(w.system_query("all").unwrap().to_remove.dense, [0, 2]);
        assert!(w.query_has(&[0], 0));
        assert_eq!(w.queries().len(), 2);
    }
    let mut clone = r.deserialize_binary(&bytes, Default::default())?;
    assert_eq!(clone.queries().len(), 2);
    assert_eq!(clone.serialize_binary()?, bytes);
    w.peek(&[0])?.clear();
    w.add_component(0, 0, &Value::Undefined, true)?;
    w.add_component(1, 0, &Value::Undefined, true)?;
    assert_eq!(w.query(&[0])?, [0, 1, 4, 3]);
    w.peek(&[0])?.clear();
    assert_eq!(w.query(&[0])?, [0, 1, 4, 3]);
    Ok(())
}

#[test]
fn a_draw_only_query_is_fresh_on_every_call() -> Result<()> {
    let mut w = registry()?.world()?;
    for _ in 0..4 {
        let id = spawn(&mut w, 0)?;
        w.add_component(2, id, &Value::Undefined, true)?;
    }
    let draw = w.get_system_as::<Renderer>("all").unwrap();
    let bytes = w.serialize_binary()?;
    for expected in [vec![0, 1, 2, 3], vec![1, 2, 3], vec![0, 1, 2, 3]] {
        w.step_draw()?;
        assert_eq!(draw.late.take(), expected);
        assert_eq!(draw.first.take(), [0, 1, 2, 3]);
        assert_eq!(w.queries().len(), 2);
        if w.has_component(2, 0) {
            w.remove_component(2, 0)?;
        } else {
            w.add_component(2, 0, &Value::Undefined, true)?;
        }
    }
    w.add_component(2, 0, &Value::Undefined, true)?;
    assert_eq!(w.serialize_binary()?, bytes);
    assert_eq!(w.query(&[0, 2])?, [0, 1, 2, 3]);
    Ok(())
}

#[test]
fn ordinary_nested_and_timed_steps_commit_at_the_same_point() -> Result<()> {
    let r = registry()?;
    let mut plain = pending(&r)?;
    let mut nested = pending(&r)?;
    let mut timed = pending(&r)?;
    nested
        .get_system_as::<Renderer>("all")
        .unwrap()
        .nested
        .set(true);
    let mut tracked = DeltaSerializer::new();
    tracked.serialize_view(&mut timed)?;
    for frame in 1..=2 {
        plain.step()?;
        nested.step_draw()?;
        timed.step_timing()?;
        tracked.serialize_view(&mut timed)?;
        let expected = plain.serialize_binary()?;
        for w in [&mut plain, &mut nested, &mut timed] {
            assert_eq!(w.frame(), f64::from(frame));
            assert_eq!(w.serialize_binary()?, expected);
            let orders = w
                .get_system_as::<Simulation>("simulation")
                .unwrap()
                .0
                .take();
            if frame == 1 {
                assert_eq!(orders, [vec![3, 1, 4], vec![]]);
                w.add_component(0, 0, &Value::Undefined, true)?;
                w.remove_component(0, 4)?;
            } else {
                assert_eq!(orders, [vec![3, 1, 0], vec![]]);
            }
        }
    }
    Ok(())
}

const NAMES: [&str; 8] = [
    "LcCzech", "LcChat", "LcHotel", "LcZebra", "LcÄpple", "Lcapple", "Lc_first", "LcApple",
];
const QUERIES: [&str; 15] = [
    "LcApple",
    "LcApple|LcCzech",
    "LcChat",
    "LcChat|LcCzech",
    "LcCzech",
    "LcCzech|LcHotel",
    "LcCzech|LcZebra",
    "LcCzech|Lc_first",
    "LcCzech|Lcapple",
    "LcCzech|LcÄpple",
    "LcHotel",
    "LcZebra",
    "Lc_first",
    "Lcapple",
    "LcÄpple",
];

struct Ordered(&'static str, std::rc::Rc<RefCell<Vec<&'static str>>>);
impl System for Ordered {
    fn init(&self, _: &mut World, _: u32) -> Result<()> {
        self.1.borrow_mut().push(self.0);
        Ok(())
    }
    fn run_all(&self, _: &mut World, _: usize) -> Result<()> {
        self.1.borrow_mut().push(self.0);
        Ok(())
    }
    fn cleanup(&self, _: &mut World, _: u32) -> Result<()> {
        self.1.borrow_mut().push(self.0);
        Ok(())
    }
}

#[test]
fn utf16_query_order_controls_callbacks_and_bytes_across_registration_orders() -> Result<()> {
    let mut baseline = None;
    for reverse in [false, true] {
        let mut r = Registry::new();
        let mut components = NAMES;
        let mut systems = QUERIES;
        if reverse {
            components.reverse();
            systems.reverse();
        }
        for name in components {
            r.register(Schema::new(name))?;
        }
        let events = std::rc::Rc::new(RefCell::new(Vec::new()));
        for key in systems {
            let log = events.clone();
            let names = key.split('|').map(String::from).collect();
            r.system(SystemDescriptor::new(key, names, move || {
                Ordered(key, log.clone())
            }))?;
        }
        let mut w = r.create_world(10, Default::default())?;
        for (index, name) in [
            "LcApple", "LcChat", "LcCzech", "LcHotel", "LcZebra", "Lc_first", "Lcapple", "LcÄpple",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(w.component_layout(w.component_id(name)?), (0, 1 << index));
        }
        let id = w.add_entity()?;
        for name in NAMES {
            w.add_component(w.component_id(name)?, id, &Value::Undefined, true)?;
        }
        assert_eq!(
            events.take(),
            [
                "LcCzech",
                "LcChat",
                "LcChat|LcCzech",
                "LcHotel",
                "LcCzech|LcHotel",
                "LcZebra",
                "LcCzech|LcZebra",
                "LcÄpple",
                "LcCzech|LcÄpple",
                "Lcapple",
                "LcCzech|Lcapple",
                "Lc_first",
                "LcCzech|Lc_first",
                "LcApple",
                "LcApple|LcCzech"
            ]
        );
        w.step()?;
        assert_eq!(events.take(), QUERIES);
        assert_eq!(
            w.queries()
                .iter()
                .map(|q| q.name.as_str())
                .collect::<Vec<_>>(),
            QUERIES
        );
        w.remove_entity(id)?;
        assert_eq!(events.take(), QUERIES.into_iter().rev().collect::<Vec<_>>());
        let bytes = w.serialize_base64()?;
        if let Some(first) = &baseline {
            assert_eq!(&bytes, first);
        } else {
            baseline = Some(bytes);
        }
    }
    Ok(())
}
