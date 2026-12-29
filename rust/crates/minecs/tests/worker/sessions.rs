// test/parity/worker.test.ts uses two mask generations and a mix of manual,
// draw and step queries, including queries shared by multiple system phases.
use super::*;
use std::collections::BTreeSet;

const SIZE: u32 = 60;
const POS: usize = 30;
const TAG: usize = 31;
const TEXT: usize = 32;
const VECTOR: usize = 33;
const ALL: [usize; 5] = [POS, VECTOR, TEXT, TAG, 29];

struct Motion;
impl System for Motion {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        let x = w.number(POS, e, 0) + 0.5 + e as f64;
        w.set_number(POS, e, 0, x);
        w.set_number(POS, e, 2, f64::from(w.number(POS, e, 2) == 0.0));
        w.set_element(VECTOR, e, 0, e as usize % 3, -x);
        Ok(())
    }
}
struct Churn;
impl System for Churn {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        if w.number(POS, e, 0) > 90.0 {
            w.remove_component(TAG, e)?;
        }
        Ok(())
    }
}

#[derive(Default, Clone)]
struct Logs {
    drawn: Log,
    hooks: Log,
}
impl Logs {
    fn take_draw(&self) -> Vec<String> {
        std::mem::take(&mut *self.drawn.lock().unwrap())
    }
    fn take_hooks(&self) -> Vec<String> {
        std::mem::take(&mut *self.hooks.lock().unwrap())
    }
}

struct Renderer(usize, Logs);
impl DrawSystem for Renderer {
    fn init(&self, _: &World, e: u32) -> Result<()> {
        if self.0 == POS {
            self.1.hooks.lock().unwrap().push(format!("init {e}"));
        }
        Ok(())
    }
    fn cleanup(&self, _: &World, e: u32) -> Result<()> {
        if self.0 == POS {
            self.1.hooks.lock().unwrap().push(format!("cleanup {e}"));
        }
        Ok(())
    }
    fn run(&self, w: &World, e: u32) -> Result<()> {
        let line = match self.0 {
            POS => format!(
                "{e} {} {} {}",
                w.number(POS, e, 0),
                w.number(POS, e, 1),
                w.number(POS, e, 2) != 0.0
            ),
            TEXT => format!(
                "text {e} {} {}",
                w.read_raw(TEXT, e, 1)?.stringify()?,
                w.number(TEXT, e, 0)
            ),
            VECTOR => format!(
                "vec {e} {:?}",
                [0, 1, 2].map(|i| w.element(VECTOR, e, 0, i).to_bits())
            ),
            _ => unreachable!(),
        };
        self.1.drawn.lock().unwrap().push(line);
        Ok(())
    }
}

struct Manual;
impl System for Manual {}

fn registry(logs: Logs) -> Result<Registry> {
    let mut registry = Registry::new();
    for i in 0..30 {
        registry.register(Schema::new(format!("WkExtra{i:02}")))?;
    }
    registry.register(
        Schema::new("WkPos")
            .field(Field::new("x", FieldType::Number))
            .field(Field::new("y", FieldType::Int16).default_value(3))
            .field(Field::new("on", FieldType::Boolean)),
    )?;
    registry.register(Schema::new("WkVec").field(Field::new(
        "v",
        FieldType::Fixed(Box::new(FieldType::Float32), 3),
    )))?;
    registry.register(
        Schema::new("WkText")
            .field(Field::new("s", FieldType::String).default_value("q"))
            .field(Field::new("n", FieldType::Uint8)),
    )?;
    registry.register(Schema::new("WkTag"))?;
    registry.system(SystemDescriptor::new(
        "WkMove",
        vec!["WkPos".into(), "WkVec".into()],
        || Motion,
    ))?;
    registry.system(SystemDescriptor::new(
        "WkChurn",
        vec!["WkPos".into(), "WkTag".into()],
        || Churn,
    ))?;
    for (cid, name, types) in [
        (POS, "WkDraw", vec!["WkPos".into(), "WkTag".into()]),
        (TEXT, "WkDrawText", vec!["WkText".into(), "WkTag".into()]),
        (VECTOR, "WkDrawVec", vec!["WkVec".into()]),
    ] {
        let logs = logs.clone();
        registry.system(SystemDescriptor::draw(name, types, move || {
            Renderer(cid, logs.clone())
        }))?;
    }
    for (name, depth, draw, a, b) in [
        ("WkManualDraw", -3.0, true, "WkVec", "WkTag"),
        ("WkManual", -3.0, false, "WkText", "WkTag"),
        ("WkManualLater", -2.0, false, "WkText", "WkVec"),
        ("WkManualDrawLast", -1.0, true, "WkPos", "WkText"),
    ] {
        let mut descriptor = SystemDescriptor::new(name, vec![a.into(), b.into()], || Manual);
        descriptor.depth = depth;
        descriptor.draw = draw;
        registry.system(descriptor)?;
    }
    Ok(registry)
}

fn local(logs: Logs) -> Result<World> {
    registry(logs)?.create_world(SIZE, WorldOptions::default())
}
fn open(logs: Logs) -> Result<WorldWorker> {
    WorldWorker::spawn(local(logs)?, || local(Logs::default()))
}
fn add(w: &mut World, c: usize, e: u32) -> Result<()> {
    w.add_component(c, e, &Value::Undefined, true)
}
fn entity(w: &mut World, components: &[usize]) -> Result<u32> {
    let e = w.add_entity()?;
    for &c in components {
        add(w, c, e)?;
    }
    Ok(e)
}

fn random_command(w: &mut World, rand: &mut Random) -> Result<()> {
    let e = w.entities().get(rand.index(w.entities().len())).copied();
    let c = ALL[rand.index(ALL.len())];
    let roll = rand.roll();
    if e.is_none() || (roll < 0.35 && w.entities().len() < SIZE as usize - 5) {
        let picked = ALL
            .into_iter()
            .filter(|_| rand.roll() < 0.6)
            .collect::<Vec<_>>();
        entity(w, &picked)?;
        return Ok(());
    }
    let e = e.unwrap();
    if roll < 0.5 {
        w.remove_entity(e)?;
    } else if roll < 0.7 {
        add(w, c, e)?;
    } else if roll < 0.85 {
        w.remove_component(c, e)?;
    } else if roll < 0.9 {
        w.disable_component(c, e)?;
    } else {
        let v = rand.index(200) as i32 - 100;
        if w.has_component(POS, e) {
            w.set_number(POS, e, 0, v as f64);
        }
        if w.has_component(TEXT, e) {
            w.write(TEXT, e, 1, &format!("é{v}").into())?;
        }
    }
    Ok(())
}

fn frame(w: &mut World, rand: &mut Random, reload: Option<SerialMode>) -> Result<()> {
    for _ in 0..rand.index(6) {
        random_command(w, rand)?;
    }
    w.step()?;
    if let Some(mode) = reload {
        roundtrip(w, mode)?;
    }
    Ok(())
}

fn compare(page: &World, plain: &World, seed: u32, frame: usize) -> Result<()> {
    let mark = format!("seed {seed}, frame {frame}");
    assert_eq!(page.frame(), plain.frame(), "{mark}");
    assert_eq!(page.entity_cursor(), plain.entity_cursor(), "{mark}");
    assert_eq!(page.size(), plain.size(), "{mark}");
    assert_eq!(page.entities(), plain.entities(), "{mark}");
    assert_eq!(page.entity_masks(), plain.entity_masks(), "{mark}");
    assert_eq!(page.peek(&[POS])?, plain.peek(&[POS])?, "{mark}");
    assert_eq!(page.queries().len(), plain.queries().len(), "{mark}");
    for (left, right) in page.queries().iter().zip(plain.queries()) {
        assert_eq!(left.name, right.name, "{mark}");
        assert_eq!(
            left.members.dense, right.members.dense,
            "{mark}, {}",
            left.name
        );
        assert_eq!(
            left.to_remove.dense, right.to_remove.dense,
            "{mark}, {}",
            left.name
        );
        assert_eq!(left.dirty, right.dirty, "{mark}, {}", left.name);
    }
    for &eid in plain.entities() {
        for cid in ALL {
            assert_eq!(
                page.has_component(cid, eid),
                plain.has_component(cid, eid),
                "{mark}"
            );
            if !plain.has_component(cid, eid) {
                continue;
            }
            for col in 0..plain.schema(cid).fields.len() {
                let (a, b) = (
                    page.read_raw(cid, eid, col)?,
                    plain.read_raw(cid, eid, col)?,
                );
                assert!(
                    a.deep_equal(&b),
                    "{mark}, component {cid}, entity {eid}, field {col}, {a:?} vs {b:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn random_sessions_match_unthreaded_simulation_and_draw_order() -> Result<()> {
    for seed in 0..25 {
        let mut rand = Random(seed);
        let serial = Logs::default();
        let threaded = Logs::default();
        let mut plain = local(serial.clone())?;
        let mut worker = open(threaded.clone())?;
        let mut active = BTreeSet::new();
        for tick in 0..40 {
            let reload = (tick == 20).then_some(MODES[seed as usize % 3]);
            let mut other = rand;
            frame(&mut plain, &mut rand, reload)?;
            worker.post(move |w| frame(w, &mut other, reload))?;
            worker.flush()?;
            compare(worker.world(), &plain, seed, tick)?;
            if rand.roll() < 0.5 {
                continue;
            }
            plain.step_draw()?;
            worker.step_draw()?;
            assert_eq!(
                threaded.take_draw(),
                serial.take_draw(),
                "seed {seed}, frame {tick}"
            );
            for event in threaded.take_hooks() {
                let (hook, eid) = event.split_once(' ').unwrap();
                let eid = eid.parse::<u32>().unwrap();
                match hook {
                    "init" => assert!(active.insert(eid), "duplicate init for {eid}"),
                    "cleanup" => assert!(active.remove(&eid), "unmatched cleanup for {eid}"),
                    _ => panic!("unexpected hook"),
                }
            }
            assert_eq!(
                active,
                plain.peek(&[POS, TAG])?.into_iter().collect(),
                "seed {seed}, frame {tick}"
            );
        }
        worker.close()?;
    }
    Ok(())
}

#[test]
fn joins_and_departures_between_draws_use_prior_then_current_order() -> Result<()> {
    let logs = Logs::default();
    let mut worker = open(logs.clone())?;
    worker.post(|w| {
        for _ in 0..3 {
            entity(w, &[POS, TAG, VECTOR])?;
        }
        Ok(())
    })?;
    worker.flush()?;
    worker.step_draw()?;
    assert_eq!(logs.take_hooks(), ["init 0", "init 1", "init 2"]);
    worker.step_draw()?;
    assert_eq!(logs.take_hooks(), Vec::<String>::new());
    worker.post(|w| {
        w.remove_component(TAG, 1)?;
        add(w, TAG, 1)?;
        w.remove_entity(0)
    })?;
    // The page still has the last published frame while the port is pending.
    assert_eq!(worker.world().entities(), &[0, 1, 2]);
    assert_eq!(worker.world().peek(&[POS, VECTOR])?, [0, 1, 2]);
    worker.flush()?;
    assert!(!worker.world().entity_exists(0));
    worker.step_draw()?;
    assert_eq!(logs.take_hooks(), ["cleanup 0", "cleanup 1", "init 1"]);
    worker.close()
}

#[test]
fn leave_then_rejoin_through_full_loads_emits_both_hooks() -> Result<()> {
    for mode in MODES {
        let logs = Logs::default();
        let mut worker = open(logs.clone())?;
        worker.post(|w| entity(w, &[POS, TAG]).map(|_| ()))?;
        worker.flush()?;
        worker.step_draw()?;
        assert_eq!(logs.take_hooks(), ["init 0"]);
        worker.post(move |w| {
            let with_tag = w.serialize_world(mode)?;
            w.remove_component(TAG, 0)?;
            w.commit_removals();
            let without = w.serialize_world(mode)?;
            w.deserialize_world(&with_tag)?;
            w.deserialize_world(&without)?;
            w.deserialize_world(&with_tag)
        })?;
        worker.flush()?;
        worker.step_draw()?;
        assert_eq!(logs.take_hooks(), ["cleanup 0", "init 0"]);
        worker.close()?;
    }
    Ok(())
}

#[test]
fn worker_rejoins_through_whole_list_deltas() -> Result<()> {
    let logs = Logs::default();
    let mut worker = open(logs.clone())?;
    let mut plain = local(Logs::default())?;
    entity(&mut plain, &[POS, TAG])?;
    let mut deltas = DeltaSerializer::new();
    let baseline = deltas.serialize(&mut plain)?;
    worker.post(move |w| w.load_binary(&baseline))?;
    worker.flush()?;
    worker.step_draw()?;
    assert_eq!(logs.take_hooks(), ["init 0"]);
    plain.remove_component(TAG, 0)?;
    plain.serialize_binary()?;
    let leave = deltas.serialize(&mut plain)?;
    add(&mut plain, TAG, 0)?;
    plain.serialize_binary()?;
    let join = deltas.serialize(&mut plain)?;
    worker.post(move |w| {
        w.apply_delta(&leave)?;
        w.apply_delta(&join)
    })?;
    worker.flush()?;
    worker.step_draw()?;
    assert_eq!(logs.take_hooks(), ["cleanup 0", "init 0"]);
    worker.close()
}

#[test]
fn worker_follows_delta_stream_and_rejects_incompatible_loads_before_mutation() -> Result<()> {
    let mut source = local(Logs::default())?;
    let mut worker = open(Logs::default())?;
    let mut deltas = DeltaSerializer::new();
    let mut rand = Random(5);
    for tick in 0..30 {
        for _ in 0..4 {
            random_command(&mut source, &mut rand)?;
        }
        source.step()?;
        let bytes = deltas.serialize(&mut source)?;
        worker.post(move |w| {
            if tick == 0 {
                w.load_binary(&bytes)
            } else {
                w.apply_delta(&bytes)
            }
        })?;
        worker.flush()?;
        compare(worker.world(), &source, 5, tick)?;
    }
    for mode in MODES {
        worker.post(move |w| {
            let mut subset = registry(Logs::default())?.create_world(
                SIZE,
                WorldOptions {
                    components: Some(vec!["WkTag".into(), "WkPos".into()]),
                    systems: None,
                },
            )?;
            w.deserialize_world(&subset.serialize_world(mode)?)
        })?;
        assert!(
            worker
                .flush()
                .unwrap_err()
                .contains("with the same components")
        );
        compare(worker.world(), &source, 5, 30)?;
    }
    worker.close()
}

#[test]
fn each_thread_only_exposes_its_own_systems_including_manual_instances() -> Result<()> {
    let logs = Logs::default();
    let in_thread = logs.clone();
    let mut worker = WorldWorker::spawn(local(Logs::default())?, move || local(in_thread))?;
    let page = worker.world();
    assert!(page.get_system("WkManualDraw").is_some());
    assert!(page.get_system("WkManualDrawLast").is_some());
    assert!(page.get_system("WkManual").is_none());
    assert!(page.get_system("WkChurn").is_none());
    assert!(page.system_descriptors().all(|s| s.draw));
    worker.post(|simulation| {
        assert!(simulation.get_system("WkManual").is_some());
        assert!(simulation.get_system("WkManualDraw").is_none());
        assert!(simulation.get_system("WkDraw").is_none());
        assert!(simulation.system_query("WkDraw").is_none());
        assert!(simulation.system_descriptors().all(|s| !s.draw));
        assert!(simulation.run_system("WkManualDraw").is_err());
        assert!(
            simulation
                .get_systems_by_type("WkPos")
                .iter()
                .all(|group| group.len() == 1)
        );
        entity(simulation, &[POS, TAG])?;
        simulation.run_system("WkManual")?;
        simulation.step_draw()
    })?;
    worker.flush()?;
    assert!(logs.take_draw().is_empty());
    assert!(logs.take_hooks().is_empty());
    worker.close()
}
