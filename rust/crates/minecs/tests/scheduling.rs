use minecs::*;
use std::{cell::Cell, rc::Rc};

struct Count(Rc<Cell<usize>>);
impl System for Count {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        self.0.set(self.0.get() + 1);
        w.set_number(0, e, 0, w.number(0, e, 0) + 1.);
        Ok(())
    }
}

struct Custom(Rc<Cell<usize>>);
impl System for Custom {
    fn run_all(&self, _: &mut World, _: usize) -> Result<()> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

fn base() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(Schema::new("A").field(Field::new("count", FieldType::Number)))?;
    r.register(Schema::new("B"))?;
    Ok(r)
}

fn add(w: &mut World) -> Result<()> {
    let e = w.add_entity()?;
    w.add_component(0, e, &Value::Undefined, true)
}

#[test]
fn modulation_and_mutable_schedules() -> Result<()> {
    for timed in [false, true] {
        for (period, offset, expected) in [
            (1., 0., 10),
            (2., 0., 5),
            (3., 0., 4),
            (2., 1., 5),
            (0., -1., 10),
            (5., 50., 2),
            (61., 0., 1),
        ] {
            let mut r = base()?;
            let counter = Rc::new(Cell::new(0));
            for name in ["step", "draw"] {
                let count = counter.clone();
                let mut desc =
                    SystemDescriptor::new(name, vec!["A".into()], move || Count(count.clone()));
                desc.draw = name == "draw";
                desc.frame_mod = period;
                desc.frame_mod_offset = offset;
                r.system(desc)?;
            }
            let mut w = r.world()?;
            add(&mut w)?;
            for frame in 1..=10 {
                if timed {
                    w.step_timing()?;
                } else {
                    w.step()?;
                }
                w.step_draw()?;
                assert_eq!(w.frame(), f64::from(frame));
                if frame == 1 && offset > 0. {
                    assert_eq!(counter.get(), 0);
                }
            }
            assert_eq!(counter.get(), expected * 2);
            w.set_schedule("step", 1., 0., false)?;
            w.step()?;
            assert_eq!(counter.get(), expected * 2 + 1);
            assert_eq!(w.timing().is_some(), timed);
            if period == 61. {
                w.set_schedule("step", 600., 0., false)?;
                for _ in 12..=60 {
                    w.step()?;
                }
                assert_eq!(counter.get(), 3);
                w.step()?;
                assert_eq!(counter.get(), 4);
            }
        }
    }
    Ok(())
}

#[test]
fn timing_manual_lookup_and_empty_scheduling() -> Result<()> {
    let mut r = base()?;
    let custom = Rc::new(Cell::new(0));
    for (name, depth, draw) in [
        ("automatic", 1, false),
        ("manual", -1, false),
        ("other", 1, false),
        ("renderer", 0, true),
    ] {
        let mut s = SystemDescriptor::new(name, vec!["A".into()], || Count(Rc::default()));
        s.depth = f64::from(depth);
        s.draw = draw;
        s.category = 42.0;
        r.system(s)?;
    }
    for name in ["empty", "draw_empty"] {
        let c = custom.clone();
        let mut d = SystemDescriptor::new(name, vec!["A".into(), "B".into()], move || {
            Custom(c.clone())
        });
        d.draw = name == "draw_empty";
        d.run_empty = true;
        r.system(d)?;
    }
    let mut w = r.world()?;
    assert!(!Rc::ptr_eq(
        &w.get_system("manual").unwrap(),
        &r.world()?.get_system("manual").unwrap()
    ));
    assert!(w.get_system("absent").is_none());
    assert!(w.run_system("absent").is_err());
    assert_eq!(
        w.get_systems_by_type("A")
            .iter()
            .map(Vec::len)
            .collect::<Vec<_>>(),
        [4, 2]
    );
    assert!(w.get_systems_by_type("missing").is_empty());
    w.step_timing()?;
    let t = w.timing().unwrap();
    assert_eq!(t.systems.len(), 1);
    assert_eq!(t.systems[0].name, "empty");
    assert_eq!(t.systems[0].total_calls, 0);
    assert_eq!(t.systems[0].average_time, 0.);
    w.step_draw()?;
    assert_eq!(custom.get(), 2);
    for _ in 0..3 {
        add(&mut w)?;
    }
    w.step_timing()?;
    assert_eq!(w.number(0, 1, 0), 2.);
    w.run_system("manual")?;
    w.run_system("manual")?;
    assert_eq!(w.number(0, 1, 0), 4.);
    w.get_system("manual").unwrap().run(&mut w, 1)?;
    assert_eq!(w.number(0, 1, 0), 5.);
    let t = w.timing().unwrap();
    assert!(t.total_time >= 0.);
    assert_eq!(
        t.systems
            .iter()
            .map(|s| (s.name.as_str(), s.total_calls))
            .collect::<Vec<_>>(),
        [("empty", 0), ("automatic", 3), ("other", 3), ("manual", 6)]
    );
    for stat in &t.systems {
        if stat.total_calls > 0 {
            assert_eq!(stat.average_time, stat.total_time / stat.total_calls as f64);
        }
    }
    w.step_timing()?;
    assert_eq!(w.timing().unwrap().systems.len(), 3);
    w.clear_timing();
    w.step()?;
    assert!(w.timing().is_none());
    Ok(())
}

#[test]
fn custom_clock_and_explicit_system_subsets() -> Result<()> {
    let mut r = base()?;
    r.system(SystemDescriptor::new("one", vec!["A".into()], || {
        Count(Rc::default())
    }))?;
    r.system(SystemDescriptor::new(
        "both",
        vec!["B".into(), "A".into()],
        || Count(Rc::default()),
    ))?;
    let mut options = WorldOptions {
        components: Some(vec!["A".into()]),
        systems: None,
    };
    let mut w = r.create_world(3, options.clone())?;
    assert_eq!(w.system_descriptors().count(), 1);
    assert!(w.get_system("both").is_none());
    w.set_clock(|| 10.0);
    w.step_timing()?;
    assert_eq!(w.timing().unwrap().systems.len(), 0);
    add(&mut w)?;
    w.step_timing()?;
    assert_eq!(w.timing().unwrap().total_time, 0.);
    options.systems = Some(vec!["both".into()]);
    assert!(
        r.create_world(3, options.clone())
            .err()
            .unwrap()
            .contains("system both queries B")
    );
    options.systems = Some(vec!["unknown".into()]);
    assert!(
        r.create_world(3, options.clone())
            .err()
            .unwrap()
            .contains("not a defined system")
    );
    options.systems = Some(vec![]);
    assert_eq!(r.create_world(3, options)?.system_descriptors().count(), 0);
    Ok(())
}

#[test]
fn randomized_peek_preserves_commit_order_without_side_effects() -> Result<()> {
    let r = base()?;
    for seed in 1u32..=64 {
        let mut state = seed;
        let mut w = r.world()?;
        w.query(&[0])?;
        for _ in 0..90 {
            add(&mut w)?;
        }
        for _ in 0..120 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let e = state % 90;
            if state >> 31 == 0 {
                w.remove_component(0, e)?;
            } else {
                w.add_component(0, e, &Value::Undefined, true)?;
            }
        }
        let before = w.serialize_binary()?;
        let peek = w.peek(&[0])?;
        assert_eq!(w.serialize_binary()?, before);
        assert_eq!(w.query(&[0])?, peek, "seed {seed}");
    }
    Ok(())
}

#[test]
fn typed_system_lookup_includes_manual_state_and_inactive_timing() -> Result<()> {
    let mut registry = base()?;
    let mut manual = SystemDescriptor::new("manual", vec!["A".into()], || Count(Rc::default()));
    manual.depth = -0.25;
    manual.category = 1.5;
    registry.system(manual)?;
    let mut w = registry.world()?;
    let system = w.get_system_as::<Count>("manual").unwrap();
    assert!(w.get_system_as::<Custom>("manual").is_none());
    assert!(w.get_system_as::<Count>("missing").is_none());
    assert!(w.system_timing("manual").is_none());
    add(&mut w)?;
    w.step_timing()?;
    assert_eq!(w.system_query("manual").unwrap().members.dense, [0]);
    assert_eq!(w.system_timing("manual").unwrap().total_calls, 0);
    assert!(w.timing().unwrap().systems.is_empty());
    assert!(w.system_timing("unknown").is_none());
    w.run_system("manual")?;
    assert_eq!(w.system_timing("manual").unwrap().total_calls, 1);
    assert_eq!(system.0.get(), 1);
    w.clear_timing();
    assert!(w.system_timing("manual").is_none());
    Ok(())
}

#[test]
fn frames_use_javascript_addition_and_only_wrap_on_the_wire() -> Result<()> {
    let mut registry = Registry::new();
    let mut world = registry.world()?;
    let mut peer = registry.world()?;
    for (initial, next, encoded) in [
        (4_294_967_295., 4_294_967_296., 0.),
        (9_007_199_254_740_992., 9_007_199_254_740_992., 0.),
        (-2.75, -1.75, 4_294_967_295.),
        (f64::INFINITY, f64::INFINITY, 0.),
        (f64::NAN, f64::NAN, 0.),
    ] {
        world.set_frame(initial);
        world.step()?;
        assert!(Value::Number(world.frame()).same(&Value::Number(next)));
        peer.load_json(&world.serialize_json()?)?;
        assert!(Value::Number(peer.frame()).same(&Value::Number(next)));
        peer.load_binary(&world.serialize_binary()?)?;
        assert_eq!(peer.frame(), encoded);
    }
    Ok(())
}
