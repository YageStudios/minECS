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
    assert_eq!(worker.world().frame(), 2);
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
    assert_eq!(other.world().frame(), 0);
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
