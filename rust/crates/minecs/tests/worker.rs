#![cfg(not(target_family = "wasm"))]
use minecs::*;
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<String>>>;

struct Move;
impl System for Move {
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        w.set_number(0, e, 0, w.number(0, e, 0) + 1.);
        Ok(())
    }
}
struct Draw(Log);
impl DrawSystem for Draw {
    fn init(&self, _: &World, e: u32) -> Result<()> {
        self.0.lock().unwrap().push(format!("init {e}"));
        Ok(())
    }
    fn cleanup(&self, _: &World, e: u32) -> Result<()> {
        self.0.lock().unwrap().push(format!("cleanup {e}"));
        Ok(())
    }
    fn run(&self, w: &World, e: u32) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .push(format!("draw {e} {}", w.number(0, e, 0)));
        Ok(())
    }
}
fn build(log: Log) -> Result<World> {
    let mut r = Registry::new();
    r.register(
        Schema::new("Position")
            .field(Field::new("x", FieldType::Number))
            .field(Field::new("label", FieldType::String)),
    )?;
    r.system(SystemDescriptor::new(
        "Move",
        vec!["Position".into()],
        || Move,
    ))?;
    r.system(SystemDescriptor::draw(
        "Draw",
        vec!["Position".into()],
        move || Draw(log.clone()),
    ))?;
    r.create_world(5, WorldOptions::default())
}
fn spawn(w: &mut World) -> Result<()> {
    let eid = w.add_entity()?;
    w.add_component(0, eid, &Value::object([("label", "座標".into())]), true)
}

#[test]
fn asynchronous_steps_publish_in_order_and_preserve_rejoins() -> Result<()> {
    let log = Log::default();
    let mut worker = WorldWorker::spawn(build(log.clone())?, || build(Log::default()))?;
    let mut other = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    worker.post(spawn)?;
    worker.step()?;
    worker.step()?;
    worker.flush()?;
    assert_eq!(worker.world().frame(), 2.0);
    assert_eq!(worker.world().read_raw(0, 0, 1)?, "座標".into());
    assert!(log.lock().unwrap().is_empty());
    worker.step_draw()?;
    worker.post(|w| {
        w.remove_entity(0)?;
        spawn(w)
    })?;
    worker.flush()?;
    worker.step_draw()?;
    worker.step_draw()?;
    assert_eq!(
        *log.lock().unwrap(),
        [
            "init 0",
            "draw 0 2",
            "cleanup 0",
            "init 0",
            "draw 0 0",
            "draw 0 0"
        ]
    );
    other.flush()?;
    assert_eq!(other.world().frame(), 0.0);
    worker.close()?;
    other.close()
}

#[test]
fn worker_checks_layout_and_reports_command_errors() -> Result<()> {
    assert!(WorldWorker::spawn(build(Log::default())?, || Registry::new().world()).is_err());
    let mut worker = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    worker.post(|w| w.remove_component(0, 500))?;
    assert!(worker.flush().unwrap_err().contains("does not exist"));
    worker.post(spawn)?;
    worker.flush()?;
    assert_eq!(worker.world().entities(), [0]);
    worker.close()
}

#[path = "worker/sessions.rs"]
mod sessions;
#[path = "worker/values.rs"]
mod values;

// Mulberry32, with the same wrapping operations as the TS worker fixtures.
// The high half of the product is Math.floor(rand() * length).
#[derive(Clone, Copy)]
struct Random(u32);
impl Random {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(1 | t);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t));
        t ^ (t >> 14)
    }
    fn index(&mut self, length: usize) -> usize {
        ((u64::from(self.next()) * length as u64) >> 32) as usize
    }
    fn roll(&mut self) -> f64 {
        f64::from(self.next()) / 4_294_967_296.0
    }
}

fn roundtrip(w: &mut World, mode: SerialMode) -> Result<()> {
    let payload = w.serialize_world(mode)?;
    w.deserialize_world(&payload)
}

const MODES: [SerialMode; 3] = [SerialMode::Binary, SerialMode::Json, SerialMode::Base64];

#[test]
fn ports_forward_steps_from_separate_threads_and_close_independently() -> Result<()> {
    use std::thread;
    let mut first = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    let mut second = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    let port = second.port();
    let current = thread::current().id();
    let another = port.clone();
    thread::spawn(move || {
        let sender = thread::current().id();
        another.post(move |world| {
            let simulated = thread::current().id();
            if current == simulated || sender == simulated {
                return Err("command executed on the wrong thread".into());
            }
            spawn(world)
        })?;
        another.step()
    })
    .join()
    .unwrap()?;
    assert_eq!(second.world().frame(), 0.0);
    first.flush()?;
    second.flush()?;
    assert_eq!(first.world().frame(), 0.0);
    assert_eq!(second.world().frame(), 1.0);
    assert_eq!(second.world().number(0, 0, 0), 1.0);
    second.close()?;
    assert_eq!(port.step().unwrap_err(), "minECS - worker disconnected");
    first.step()?;
    first.flush()?;
    assert_eq!(first.world().frame(), 1.0);
    first.close()
}

#[test]
fn failed_action_preserves_earlier_mutations_and_later_replies() -> Result<()> {
    let mut worker = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    worker.post(|world| {
        spawn(world)?;
        Err("action failed".into())
    })?;
    assert_eq!(worker.flush().unwrap_err(), "action failed");
    assert_eq!(worker.world().entities(), &[0]);
    worker.post(|_| Err("first".into()))?;
    worker.post(|_| Err("second".into()))?;
    worker.step()?;
    assert_eq!(worker.flush().unwrap_err(), "first");
    assert_eq!(worker.world().frame(), 1.0);
    worker.step()?;
    worker.flush()?;
    assert_eq!(worker.world().frame(), 2.0);
    worker.close()
}

#[test]
fn failed_startup_and_dropping_a_backlogged_worker_do_not_block() -> Result<()> {
    let result = WorldWorker::spawn(build(Log::default())?, || Err("setup failed".into()));
    assert!(matches!(result, Err(ref s) if s == "setup failed"));
    let worker = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    let port = worker.port();
    for _ in 0..20 {
        port.step()?;
    }
    drop(worker);
    Ok(())
}

#[test]
fn layout_compares_declared_keys_and_primitive_columns_independently_of_heap_addresses()
-> Result<()> {
    fn nested(width: usize, reversed: bool) -> Result<World> {
        let inner = Schema::new("Inner").plain().field(
            Field::new("bag", FieldType::Object).default_value(Value::object([("hp", 1.into())])),
        );
        let shape = Field::new("shape", FieldType::Nested(Box::new(inner)));
        let vector = Field::new(
            "vector",
            FieldType::Fixed(Box::new(FieldType::Float32), width),
        );
        let schema = if reversed {
            Schema::new("Data").field(vector).field(shape)
        } else {
            Schema::new("Data").field(shape).field(vector)
        };
        let mut registry = Registry::new();
        registry.register(schema)?;
        registry.create_world(4, WorldOptions::default())
    }
    WorldWorker::spawn(nested(2, false)?, || nested(2, false))?.close()?;
    assert!(WorldWorker::spawn(nested(2, false)?, || nested(3, false)).is_err());
    assert!(WorldWorker::spawn(nested(2, false)?, || nested(2, true)).is_err());
    Ok(())
}

#[test]
fn page_keeps_draw_instances_and_leaves_recycling_to_the_simulation() -> Result<()> {
    let log = Log::default();
    let mut worker = WorldWorker::spawn(build(log.clone())?, || build(Log::default()))?;
    assert!(worker.world().get_system("Move").is_none());
    assert!(worker.world().get_system("Draw").is_some());
    let systems = worker.world().get_systems_by_type("Position");
    assert_eq!(systems.len(), 1);
    assert_eq!(systems[0].len(), 1);
    worker.post(spawn)?;
    worker.flush()?;
    worker.step_draw()?;
    worker.post(|world| world.remove_entity(0))?;
    worker.flush()?;
    assert!(worker.world().removed().is_empty());
    assert!(worker.world().entities().is_empty());
    worker.step_draw()?;
    worker.post(|w| {
        if w.removed() != [0] {
            return Err("missing worker recycling id".into());
        }
        spawn(w)
    })?;
    worker.step()?;
    worker.flush()?;
    worker.step_draw()?;
    assert_eq!(worker.world().entities(), &[0]);
    assert_eq!(
        *log.lock().unwrap(),
        ["init 0", "draw 0 0", "cleanup 0", "init 0", "draw 0 1"]
    );
    worker.close()
}

#[test]
fn lost_simulation_reports_disconnection_instead_of_rendering_stale_state() -> Result<()> {
    let mut worker = WorldWorker::spawn(build(Log::default())?, || build(Log::default()))?;
    worker.post(|_| panic!("simulated worker failure"))?;
    assert_eq!(worker.flush().unwrap_err(), "minECS - worker disconnected");
    assert_eq!(
        worker.step_draw().unwrap_err(),
        "minECS - worker disconnected"
    );
    assert_eq!(worker.close().unwrap_err(), "minECS - worker panicked");
    Ok(())
}
