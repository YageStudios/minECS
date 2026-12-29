//! test/System.test.ts, test/Systems.test.ts, test/LimitedWorld.test.ts.
use super::*;
use std::cell::Cell;

struct Add(f64);

impl System for Add {
    fn run(&self, w: &mut World, id: u32) -> Result<()> {
        w.set_number(0, id, 0, w.number(0, id, 0) + self.0);
        Ok(())
    }
}

fn counter() -> Result<Registry> {
    let mut r = Registry::new();
    r.register(Schema::new("A").field(Field::new("count", FieldType::Number)))?;
    Ok(r)
}

#[test]
fn shared_step_draw_and_manual_systems_remain_separate_instances() -> Result<()> {
    let mut r = counter()?;
    for (name, step, draw) in [
        ("one", 1., false),
        ("hundred", 100., false),
        ("drawOne", 1., true),
        ("drawTen", 10., true),
        ("manualOne", 1., false),
        ("manualHundred", 100., false),
    ] {
        let mut descriptor = SystemDescriptor::new(name, vec!["A".into()], move || Add(step));
        descriptor.draw = draw;
        if name.starts_with("manual") {
            descriptor.depth = -1.;
        }
        descriptor.category = 5.;
        r.system(descriptor)?;
    }
    let mut w = r.world()?;
    assert!(w.system_descriptors().all(|d| d.category == 5.));
    assert_eq!(w.queries().len(), 1);
    assert_eq!(w.get_systems_by_type("A")[0].len(), 6);
    assert_eq!(w.get_system_as::<Add>("one").unwrap().0, 1.);
    assert_eq!(w.get_system_as::<Add>("hundred").unwrap().0, 100.);
    let id = spawn(&mut w, 0)?;
    w.step()?;
    assert_eq!(w.number(0, id, 0), 101.);
    w.step_draw()?;
    assert_eq!(w.number(0, id, 0), 112.);
    w.run_system("manualOne")?;
    assert_eq!(w.number(0, id, 0), 113.);
    w.run_system("manualHundred")?;
    assert_eq!(w.number(0, id, 0), 213.);
    Ok(())
}

#[test]
fn subset_restore_retains_only_selected_components_and_systems() -> Result<()> {
    let mut r = counter()?;
    r.register(Schema::new("B"))?;
    r.register(Schema::new("C"))?;
    r.system(SystemDescriptor::new("increment", vec!["A".into()], || {
        Add(1.)
    }))?;
    r.system(SystemDescriptor::new("skip", vec!["B".into()], || Add(10.)))?;
    let options = WorldOptions {
        components: Some(vec!["B".into(), "A".into()]),
        systems: Some(vec!["increment".into()]),
    };
    let mut source = r.create_world(8, options.clone())?;
    let id = spawn(&mut source, 0)?;
    source.add_component(1, id, &Value::Undefined, true)?;
    source.set_number(0, id, 0, 6.);
    source.step()?;
    assert_eq!(source.number(0, id, 0), 7.);
    for mode in MODES {
        let snapshot = source.serialize_world(mode)?;
        let mut restored = r.deserialize_world(&snapshot, options.clone())?;
        assert_eq!(restored.component_list(), [0, 1]);
        assert!(!restored.is_component_registered(2));
        assert!(!restored.has_component(2, id));
        assert_eq!(restored.system_descriptors().count(), 1);
        assert!(restored.get_system("skip").is_none());
        assert_eq!(restored.number(0, id, 0), 7.);
        restored.step()?;
        assert_eq!(restored.number(0, id, 0), 8.);
        restored.deserialize_world(&snapshot)?;
        assert_eq!(restored.number(0, id, 0), 7.);
    }
    Ok(())
}

struct Hook {
    label: i32,
    cleaned: Cell<bool>,
}
impl System for Hook {
    fn init(&self, w: &mut World, id: u32) -> Result<()> {
        let list = w.read(0, id, 1)?;
        let next = list.get("length").unwrap().to_number()?;
        list.set(&next.to_string(), self.label.into())
    }
    fn cleanup(&self, w: &mut World, id: u32) -> Result<()> {
        self.cleaned.set(true);
        w.write(0, id, 0, &true.into())
    }
}

#[test]
fn init_order_uses_query_length_then_name_and_cleanup_sees_old_storage() -> Result<()> {
    let mut r = Registry::new();
    r.register(
        Schema::new("InitOrder")
            .field(
                Field::new("order", FieldType::Array(Box::new(FieldType::Number)))
                    .default_value(Value::array([])),
            )
            .field(Field::new("cleaned", FieldType::Boolean).default_value(false)),
    )?;
    for other in ["InitOrderZ", "InitOrderA", "InitOrder3"] {
        r.register(Schema::new(other))?;
    }
    for (label, components) in [
        (3, vec!["InitOrder", "InitOrderZ", "InitOrder3"]),
        (-1, vec!["InitOrder", "InitOrderA"]),
        (2, vec!["InitOrder", "InitOrderZ"]),
        (1, vec!["InitOrder"]),
    ] {
        r.system(SystemDescriptor::new(
            format!("hook{label}"),
            components.into_iter().map(String::from).collect(),
            move || Hook {
                label,
                cleaned: Cell::new(false),
            },
        ))?;
    }
    for component_only in [false, true] {
        let mut w = r.world()?;
        let id = w.add_entity()?;
        for cid in [1, 3, 2, 0] {
            w.add_component(cid, id, &Value::Undefined, true)?;
        }
        let hooks = w.get_system_as::<Hook>("hook1").unwrap();
        let expected = Value::array([1, -1, 2, 3].map(Value::from));
        assert!(w.read(0, id, 1)?.deep_equal(&expected));
        w.step()?;
        assert!(w.read(0, id, 1)?.deep_equal(&expected));
        assert!(!hooks.cleaned.get());
        assert_eq!(w.read(0, id, 0)?, false.into());
        if component_only {
            w.remove_component(0, id)?;
        } else {
            w.remove_entity(id)?;
        }
        assert!(hooks.cleaned.get());
        assert_eq!(w.read(0, id, 0)?, true.into());
    }
    Ok(())
}

struct Custom;
impl System for Custom {
    fn run_all(&self, w: &mut World, query: usize) -> Result<()> {
        w.for_each(query, |w, id| {
            w.set_number(0, id, 0, w.number(0, id, 0) + 10.);
            Ok(())
        })
    }
}

#[test]
fn timing_counts_custom_loops_and_excludes_drawing() -> Result<()> {
    let mut r = counter()?;
    r.system(SystemDescriptor::new("custom", vec!["A".into()], || Custom))?;
    let mut draw = SystemDescriptor::new("draw", vec!["A".into()], || Add(1.));
    draw.draw = true;
    r.system(draw)?;
    let mut w = r.world()?;
    w.set_clock(|| {
        thread_local! { static NEXT: Cell<i32> = const { Cell::new(0) }; }
        NEXT.with(|t| {
            t.set(t.get() + 3);
            f64::from(t.get())
        })
    });
    for _ in 0..3 {
        spawn(&mut w, 0)?;
    }
    w.step_timing()?;
    assert_eq!(w.number(0, 2, 0), 10.);
    assert_eq!(w.timing().unwrap().total_time, 3.);
    let stats = w.system_timing("custom").unwrap();
    assert_eq!(stats.total_calls, 3);
    assert_eq!(stats.average_time, 1.);
    w.step_draw()?;
    assert_eq!(w.number(0, 2, 0), 11.);
    assert!(w.system_timing("draw").is_none());
    assert_eq!(w.timing().unwrap().systems.len(), 1);
    w.run_system("custom")?;
    assert_eq!(w.timing().unwrap().total_time, 6.);
    assert_eq!(w.system_timing("custom").unwrap().total_calls, 6);
    w.step_timing()?;
    assert_eq!(w.timing().unwrap().total_time, 3.);
    assert_eq!(w.system_timing("custom").unwrap().total_calls, 3);
    w.clear_timing();
    w.run_system("custom")?;
    assert_eq!(w.number(0, 2, 0), 41.);
    assert!(w.system_timing("custom").is_none());
    Ok(())
}

#[test]
fn staggered_schedules_across_the_full_sixty_frame_window() -> Result<()> {
    let mut r = counter()?;
    for (name, period, offset, step) in [
        ("every", 1., 0., 1.),
        ("odd", 2., 0., 10.),
        ("even", 2., 1., 100.),
        ("first", 60., 0., 1000.),
    ] {
        let mut system = SystemDescriptor::new(name, vec!["A".into()], move || Add(step));
        system.frame_mod = period;
        system.frame_mod_offset = offset;
        r.system(system)?;
    }
    let mut w = r.world()?;
    let id = spawn(&mut w, 0)?;
    for frame in 1..=61 {
        let before = w.number(0, id, 0);
        w.step_timing()?;
        let window = frame == 1 || frame == 61;
        let odd = frame % 2 == 1;
        let extra = if window { 1000. } else { 0. };
        assert_eq!(
            w.number(0, id, 0) - before,
            1. + if odd { 10. } else { 100. } + extra
        );
        assert_eq!(
            w.system_timing("first").unwrap().total_calls,
            usize::from(window)
        );
        assert_eq!(
            w.system_timing("even").unwrap().total_calls,
            usize::from(!odd)
        );
        assert_eq!(
            w.system_timing("odd").unwrap().total_calls,
            usize::from(odd)
        );
    }
    Ok(())
}
