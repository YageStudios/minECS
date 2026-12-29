//! Native worker transport. A single ordered command stream owns the simulation.
//! Publish only completed changes, using the same wire format as network replicas.
mod values;
use crate::{DeltaSerializer, FieldType, NumericType, Result, Value, World};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use values::{Path, Shared, Slot};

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
    links: Vec<(Path, Path)>,
    skipped: Vec<Slot>,
    error: Option<String>,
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
    /// Queue a change on the simulation thread. Captures must be transferable
    /// to that thread. Construct dynamic values inside the closure. A successful
    /// return means the change was queued. [WorldWorker::flush] reports errors
    /// returned by the closure and publishes mutations made before an error.
    pub fn post(
        &self,
        change: impl FnOnce(&mut World) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        self.0
            .send(Command::Change(Box::new(change)))
            .map_err(|_| CLOSED.into())
    }
    /// Queue one simulation step, in order with earlier posted changes.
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

/// The TypeScript handshake compares primitive layout and declared keys.
/// Dynamic defaults may be heap objects, with identities local to a thread.
#[derive(PartialEq, Eq)]
struct ComponentLayout {
    name: String,
    properties: Vec<String>,
    typed: Vec<(String, NumericType, Option<usize>)>,
}

fn layout(world: &World) -> Vec<ComponentLayout> {
    world
        .order
        .iter()
        .map(|&id| {
            let schema = world.schema(id);
            let properties = schema
                .declared_fields()
                .map(|field| field.name.clone())
                .collect();
            let typed = schema
                .fields
                .iter()
                .filter_map(|field| {
                    let kind = field.kind.numeric()?;
                    let width = match field.kind {
                        FieldType::Fixed(_, length) => Some(length),
                        _ => None,
                    };
                    Some((field.name.clone(), kind, width))
                })
                .collect();
            ComponentLayout {
                name: schema.name.clone(),
                properties,
                typed,
            }
        })
        .collect()
}

fn publish(
    world: &mut World,
    serializer: &mut DeltaSerializer,
    shared: &mut Shared,
    mut error: Option<String>,
) -> Result<Frame> {
    let mut skipped = Vec::new();
    let (bytes, links) = match serializer.serialize(world) {
        Ok(bytes) => (bytes, shared.publish(world)),
        Err(failure) => {
            let invalid = values::invalid(world);
            if invalid.is_empty() {
                return Err(error.unwrap_or(failure));
            }
            error.get_or_insert(failure);
            // Keep the prior page values of failed cells. Restore the source
            // before reporting any error. Start a fresh baseline next time,
            // including if a failed slot is subsequently set to undefined.
            for &(slot, _) in &invalid {
                slot.write(world, Value::Undefined)?;
                skipped.push(slot);
            }
            serializer.reset();
            let result = world
                .serialize_binary()
                .map(|bytes| (bytes, shared.publish(world)));
            for (slot, value) in invalid {
                slot.write(world, value)?;
            }
            result?
        }
    };
    let changes = std::mem::take(world.worker_events.as_mut().unwrap());
    Ok(Frame {
        bytes,
        changes,
        links,
        skipped,
        error,
    })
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
                let mut shared = Shared::default();
                if publish_to
                    .send(Reply::Published(publish(
                        &mut world,
                        &mut serializer,
                        &mut shared,
                        None,
                    )))
                    .is_err()
                {
                    return;
                }
                while let Ok(command) = commands.recv() {
                    let reply = match command {
                        Command::Stop => break,
                        Command::Barrier => Reply::Barrier,
                        Command::Change(action) => {
                            let error = action(&mut world).err();
                            Reply::Published(publish(
                                &mut world,
                                &mut serializer,
                                &mut shared,
                                error,
                            ))
                        }
                    };
                    if publish_to.send(reply).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        // The page owns only draw instances, including manual draws. Rebind
        // indices after filtering since multiple phases can share a query.
        page.systems.retain(|instance| instance.descriptor.draw);
        for query in &mut page.queries {
            query.systems.clear();
        }
        for (index, instance) in page.systems.iter().enumerate() {
            page.queries[instance.query].systems.push(index);
        }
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

    /// Borrow the most recently received page state. A draw or [Self::flush]
    /// receives pending simulation updates. Mutate and serialize the world on
    /// the simulation thread using [Self::post].
    ///
    /// ```compile_fail
    /// fn invalid(worker: &minecs::WorldWorker) {
    ///     worker.world().add_entity().unwrap();
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// fn invalid(worker: &minecs::WorldWorker) {
    ///     worker.world().serialize_binary().unwrap();
    /// }
    /// ```
    pub fn world(&self) -> &World {
        &self.page
    }
    /// Obtain a cloneable sender bound to this simulation.
    pub fn port(&self) -> WorldPort {
        self.port.clone()
    }
    /// Submit a simulation command through this worker's [WorldPort::post].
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
        let retained = frame
            .links
            .into_iter()
            .filter_map(|(previous, next)| previous.get(&self.page).map(|object| (object, next)))
            .collect();
        let skipped = frame
            .skipped
            .into_iter()
            .map(|slot| (slot, slot.read(&self.page)))
            .collect::<Vec<_>>();
        if frame.bytes[2] == 0 {
            self.page.load_binary(&frame.bytes)?;
        } else {
            self.page.apply_delta(&frame.bytes)?;
        }
        // The simulation owns the recycling queue. The wire receiver keeps
        // an independent header for applying subsequent list patches.
        self.page.removed.clear();
        for (slot, value) in skipped {
            slot.write(&mut self.page, value)?;
        }
        values::reconcile(&mut self.page, retained)?;
        self.changes.extend(frame.changes);
        frame.error.map_or(Ok(()), Err)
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
        loop {
            match self.incoming.try_recv() {
                Ok(Reply::Published(frame)) => self.apply(frame?)?,
                Ok(Reply::Barrier) | Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err(CLOSED.into()),
            }
        }
        for i in 0..self.page.systems.len() {
            let instance = &self.page.systems[i];
            if instance.descriptor.depth < 0.0 {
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

    /// Flush pending commands and join the simulation thread. Sender clones
    /// report disconnection after this returns. Dropping without closing
    /// requests shutdown without waiting for a final result.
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
