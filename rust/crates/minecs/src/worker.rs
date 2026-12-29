//! Native worker transport. A single ordered command stream owns the simulation.
//! Publish only completed changes, using the same wire format as network replicas.
use crate::{DeltaSerializer, Result, World};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

const CLOSED: &str = "minECS - worker disconnected";
type Action = Box<dyn FnOnce(&mut World) -> Result<()> + Send>;
enum Command {
    Change(Action),
    Barrier,
    Stop,
}
struct Frame {
    bytes: Vec<u8>,
    changes: Vec<(String, u32)>,
}
enum Reply {
    Published(Result<Frame>),
    Barrier,
}

/// Clones can send commands from other native threads. The simulation executes
/// each closure on its own thread, in channel order.
#[derive(Clone)]
pub struct WorldPort(Sender<Command>);
impl WorldPort {
    pub fn post(
        &self,
        change: impl FnOnce(&mut World) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        self.0
            .send(Command::Change(Box::new(change)))
            .map_err(|_| CLOSED.into())
    }
    pub fn step(&self) -> Result<()> {
        self.post(World::step)
    }
}

/// Page-side adapter. The page world supplies the draw system instances.
/// Build the simulation inside its own thread so its graphs and systems
/// never need to implement Send.
pub struct WorldWorker {
    page: World,
    port: WorldPort,
    incoming: Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
    known: Vec<Vec<u32>>,
    changes: HashSet<(String, u32)>,
}

fn layout(world: &World) -> Vec<(String, String)> {
    world
        .order
        .iter()
        .map(|&id| {
            let s = world.schema(id);
            (
                s.name.clone(),
                format!(
                    "{:?}",
                    s.fields
                        .iter()
                        .map(|f| (&f.name, &f.kind))
                        .collect::<Vec<_>>()
                ),
            )
        })
        .collect()
}

fn publish(world: &mut World, serializer: &mut DeltaSerializer) -> Result<Frame> {
    let bytes = serializer.serialize(world)?;
    let changes = std::mem::take(world.worker_events.as_mut().unwrap());
    Ok(Frame { bytes, changes })
}

impl WorldWorker {
    /// The two worlds must start with identical components and draw queries.
    pub fn spawn(
        mut page: World,
        build: impl FnOnce() -> Result<World> + Send + 'static,
    ) -> Result<Self> {
        let (send, commands) = mpsc::channel();
        let (publish_to, incoming) = mpsc::sync_channel(2);
        let expected = layout(&page);
        let size = page.capacity();
        let draw = page
            .system_descriptors()
            .filter(|s| s.draw)
            .map(|s| s.query_key.clone())
            .collect::<Vec<_>>();
        let thread = thread::Builder::new()
            .name("minecs".into())
            .spawn(move || {
                let mut world = match build() {
                    Ok(world) => world,
                    Err(error) => {
                        let _ = publish_to.send(Reply::Published(Err(error)));
                        return;
                    }
                };
                if size != world.capacity()
                    || layout(&world) != expected
                    || !world
                        .system_descriptors()
                        .filter(|s| s.draw)
                        .map(|s| &s.query_key)
                        .eq(draw.iter())
                {
                    let _ = publish_to.send(Reply::Published(Err(
                        "minECS - incompatible worker world layout".into(),
                    )));
                    return;
                }
                world.worker_events = Some(Vec::new());
                let mut serializer = DeltaSerializer::new();
                if publish_to
                    .send(Reply::Published(publish(&mut world, &mut serializer)))
                    .is_err()
                {
                    return;
                }
                while let Ok(command) = commands.recv() {
                    let reply = match command {
                        Command::Stop => break,
                        Command::Barrier => Reply::Barrier,
                        Command::Change(action) => {
                            let update = action(&mut world)
                                .and_then(|()| publish(&mut world, &mut serializer));
                            Reply::Published(update)
                        }
                    };
                    if publish_to.send(reply).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        page.drawing = true;
        let mut worker = Self {
            known: vec![Vec::new(); page.systems.len()],
            page,
            port: WorldPort(send),
            incoming,
            thread: Some(thread),
            changes: HashSet::new(),
        };
        worker.flush()?;
        Ok(worker)
    }

    pub fn world(&self) -> &World {
        &self.page
    }
    pub fn port(&self) -> WorldPort {
        self.port.clone()
    }
    pub fn post(
        &self,
        change: impl FnOnce(&mut World) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        self.port.post(change)
    }
    /// Asynchronous. Call flush before a draw that must see this step.
    pub fn step(&self) -> Result<()> {
        self.port.step()
    }

    fn apply(&mut self, frame: Frame) -> Result<()> {
        if frame.bytes[2] == 0 {
            self.page.load_binary(&frame.bytes)?;
        } else {
            self.page.apply_delta(&frame.bytes)?;
        }
        self.changes.extend(frame.changes);
        Ok(())
    }

    /// Wait for every command posted so far. Drain through the barrier even
    /// on failure, so the next flush cannot return at a previous barrier.
    pub fn flush(&mut self) -> Result<()> {
        let sent = self.port.0.send(Command::Barrier).is_ok();
        let mut result = Ok(());
        while let Ok(reply) = self.incoming.recv() {
            match reply {
                Reply::Barrier if sent => return result,
                Reply::Barrier => break,
                Reply::Published(frame) => {
                    result = result.and(frame.and_then(|frame| self.apply(frame)))
                }
            }
        }
        result.and(Err(CLOSED.into()))
    }

    /// Apply available frames, reconcile draw events once per draw (including
    /// leave/rejoin within a single command), then execute the page renderer.
    pub fn step_draw(&mut self) -> Result<()> {
        while let Ok(Reply::Published(frame)) = self.incoming.try_recv() {
            self.apply(frame?)?;
        }
        for i in 0..self.page.systems.len() {
            let instance = &self.page.systems[i];
            if !instance.descriptor.draw || instance.descriptor.depth < 0.0 {
                continue;
            }
            let q = &self.page.queries[instance.query];
            let next = q.peek();
            let name = q.name.clone();
            let system = instance.system.clone();
            let old = std::mem::replace(&mut self.known[i], next);
            let previous = old.iter().copied().collect::<HashSet<_>>();
            let current = self.known[i].iter().copied().collect::<HashSet<_>>();
            let changed = |eid| self.changes.contains(&(name.clone(), eid));
            for eid in old {
                if !current.contains(&eid) || changed(eid) {
                    system.cleanup(&mut self.page, eid)?;
                }
            }
            for &eid in &self.known[i] {
                if !previous.contains(&eid) || changed(eid) {
                    system.init(&mut self.page, eid)?;
                }
            }
        }
        self.changes.clear();
        self.page.step_draw()
    }

    pub fn close(mut self) -> Result<()> {
        let result = self.flush();
        let _ = self.port.0.send(Command::Stop);
        while self.incoming.recv().is_ok() {}
        self.thread
            .take()
            .unwrap()
            .join()
            .map_err(|_| "minECS - worker panicked")?;
        result
    }
}

impl Drop for WorldWorker {
    fn drop(&mut self) {
        // Disconnecting the bounded reply channel also unblocks a publisher.
        let _ = self.port.0.send(Command::Stop);
    }
}
