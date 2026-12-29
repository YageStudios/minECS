use crate::{Result, World};
use std::any::Any;
use std::rc::Rc;

/// One instance of a system is created per world. Shared receivers allow an
/// init or cleanup triggered by a run to re-enter the same instance.
pub trait System: Any {
    /// Invoked immediately on first joining the bound query, after property writes.
    fn init(&self, _world: &mut World, _eid: u32) -> Result<()> {
        Ok(())
    }
    /// Invoked at a scheduled exit while stored data is still readable.
    fn cleanup(&self, _world: &mut World, _eid: u32) -> Result<()> {
        Ok(())
    }
    /// Explicit lifecycle hook. World deletion does not call this automatically.
    fn destroy(&self, _world: &mut World) -> Result<()> {
        Ok(())
    }
    /// Per-entity work in live dense order. Returned errors stop the current step.
    fn run(&self, _world: &mut World, _eid: u32) -> Result<()> {
        Ok(())
    }
    /// Override for batch work. Use World::run_system for timing and drawing semantics.
    /// When porting a class with no `run` method, override this to return `Ok(())`
    /// without resolving the query. A default per-entity loop would commit exits.
    fn run_all(&self, world: &mut World, query: usize) -> Result<()> {
        world.for_each(query, |w, eid| self.run(w, eid))
    }
}

/// For rendering code that only needs immutable world access.
/// Use a System with draw=true when implementing an explicit run_all.
pub trait DrawSystem: 'static {
    /// Observe a new draw member. Worker pages dispatch this before drawing.
    fn init(&self, _world: &World, _eid: u32) -> Result<()> {
        Ok(())
    }
    /// Observe an exit from the draw query.
    fn cleanup(&self, _world: &World, _eid: u32) -> Result<()> {
        Ok(())
    }
    /// Explicit teardown for renderer-owned resources.
    fn destroy(&self, _world: &World) -> Result<()> {
        Ok(())
    }
    /// Inspect a member without mutable access to simulation storage.
    fn run(&self, world: &World, eid: u32) -> Result<()>;
}

struct Draw<S>(S);
impl<S: DrawSystem> System for Draw<S> {
    fn init(&self, w: &mut World, e: u32) -> Result<()> {
        self.0.init(w, e)
    }
    fn cleanup(&self, w: &mut World, e: u32) -> Result<()> {
        self.0.cleanup(w, e)
    }
    fn destroy(&self, w: &mut World) -> Result<()> {
        self.0.destroy(w)
    }
    fn run(&self, w: &mut World, e: u32) -> Result<()> {
        self.0.run(w, e)
    }
}

/// Optional access information for generated code and static analysis. The
/// runtime deliberately schedules systems sequentially even for disjoint sets.
#[derive(Clone, Debug, Default)]
pub struct Access {
    /// Components read by the system, including both sides of compound assignments.
    pub reads: Vec<String>,
    /// Components whose state the system may change.
    pub writes: Vec<String>,
}

/// System registration and scheduling metadata.
#[derive(Clone)]
pub struct SystemDescriptor {
    /// Stable key for lookup, explicit world selection and timing reports.
    pub name: String,
    /// Required component names, in definition order.
    pub components: Vec<String>,
    /// Canonical sorted key computed by Registry::system.
    pub query_key: String,
    /// Optional game-defined numeric metadata.
    pub category: f64,
    /// Lower depths run first. Negative values select manual execution.
    pub depth: f64,
    /// Run during the drawing phase using noncommitting queries.
    pub draw: bool,
    /// Frame interval, clamped to the range 1 to 60 during scheduling.
    pub frame_mod: f64,
    /// Zero-based offset, clamped below the interval.
    pub frame_mod_offset: f64,
    /// Allow batch execution when the bound query is empty.
    pub run_empty: bool,
    /// Read and write declarations for analysis by a compiler or editor.
    pub access: Access,
    factory: Rc<dyn Fn() -> Rc<dyn System>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Phase {
    Manual,
    Step,
    Draw,
}

impl SystemDescriptor {
    /// Supply a factory that creates a fresh instance for each compatible world.
    pub fn new<S: System>(
        name: impl Into<String>,
        components: Vec<String>,
        factory: impl Fn() -> S + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            components,
            query_key: String::new(),
            category: 0.0,
            depth: 0.0,
            draw: false,
            frame_mod: 1.0,
            frame_mod_offset: 0.0,
            run_empty: false,
            access: Access::default(),
            factory: Rc::new(move || Rc::new(factory())),
        }
    }

    /// Wrap a read-only renderer and select the drawing phase.
    pub fn draw<S: DrawSystem>(
        name: impl Into<String>,
        components: Vec<String>,
        factory: impl Fn() -> S + 'static,
    ) -> Self {
        let mut descriptor = Self::new(name, components, move || Draw(factory()));
        descriptor.draw = true;
        descriptor
    }

    pub(crate) fn phase(&self) -> Phase {
        if self.depth < 0.0 {
            Phase::Manual
        } else if self.draw {
            Phase::Draw
        } else {
            Phase::Step
        }
    }

    fn due(&self, frame: f64) -> bool {
        if self.frame_mod <= 1.0 && self.frame_mod_offset == 0.0 {
            return true;
        }
        let period = self.frame_mod.clamp(1.0, 60.0);
        if period.is_nan() {
            return false;
        }
        let offset = self.frame_mod_offset.clamp(0.0, period - 1.0);
        frame > offset && (frame - 1.0 - offset) % period == 0.0
    }
}

pub(crate) struct Instance {
    pub descriptor: SystemDescriptor,
    pub query: usize,
    pub system: Rc<dyn System>,
}

impl World {
    pub(crate) fn bind_system(&mut self, descriptor: &SystemDescriptor) -> Result<()> {
        let names: Vec<_> = descriptor.components.iter().map(String::as_str).collect();
        let query = self.ensure_query(&self.definitions.define(&names))?;
        self.queries[query].systems.push(self.systems.len());
        self.systems.push(Instance {
            descriptor: descriptor.clone(),
            query,
            system: (descriptor.factory)(),
        });
        Ok(())
    }

    pub(crate) fn hooks(&mut self, query: usize, eid: u32, joining: bool) -> Result<()> {
        for i in 0..self.queries[query].systems.len() {
            let index = self.queries[query].systems[i];
            if let Some(events) = self.worker_events.as_mut() {
                if self.systems[index].descriptor.draw {
                    events.push((self.queries[query].name.clone(), eid));
                    continue;
                }
            }
            let system = self.systems[index].system.clone();
            if joining {
                system.init(self, eid)?;
            } else {
                system.cleanup(self, eid)?;
            }
        }
        Ok(())
    }

    // The simulation keeps draw query bindings for the page's hook stream.
    // Draw instances can be inspected and executed only on the page.
    fn exposes_system(&self, system: &Instance) -> bool {
        self.worker_events.is_none() || !system.descriptor.draw
    }

    fn find_system(&self, name: &str) -> Option<usize> {
        self.systems
            .iter()
            .position(|s| s.descriptor.name == name && self.exposes_system(s))
    }

    /// Bound systems in phase, depth and query-key order.
    pub fn system_descriptors(&self) -> impl Iterator<Item = &SystemDescriptor> {
        self.systems
            .iter()
            .filter(|s| self.exposes_system(s))
            .map(|s| &s.descriptor)
    }

    /// Clone the instance handle so callbacks may also borrow the world mutably.
    pub fn get_system(&self, name: &str) -> Option<Rc<dyn System>> {
        self.find_system(name)
            .map(|i| self.systems[i].system.clone())
    }

    /// Recover application-specific state without holding a borrow of the world.
    pub fn get_system_as<S: System>(&self, name: &str) -> Option<Rc<S>> {
        let system: Rc<dyn Any> = self.get_system(name)?;
        system.downcast().ok()
    }

    /// Borrow the renderer registered by [SystemDescriptor::draw].
    pub fn get_draw_system_as<S: DrawSystem>(&self, name: &str) -> Option<&S> {
        let system: &dyn Any = self.systems[self.find_system(name)?].system.as_ref();
        system.downcast_ref::<Draw<S>>().map(|draw| &draw.0)
    }

    /// Resolve the metadata of a handle returned by [Self::get_systems_by_type].
    /// Instances from other worlds have independent state and are not recognized.
    pub fn system_descriptor(&self, system: &Rc<dyn System>) -> Option<&SystemDescriptor> {
        self.systems
            .iter()
            .find(|s| self.exposes_system(s) && Rc::ptr_eq(&s.system, system))
            .map(|s| &s.descriptor)
    }

    /// The bound query includes pending removals. Use Query::peek for draw order.
    pub fn system_query(&self, name: &str) -> Option<&crate::Query> {
        let instance = &self.systems[self.find_system(name)?];
        self.queries.get(instance.query)
    }

    fn bound_query(&self, name: &str) -> Result<(usize, bool)> {
        let instance = &self.systems[self.system_index(name)?];
        // The constructor of a draw system receives a read-only query even
        // when the instance is manual or inspected outside a drawing phase.
        Ok((instance.query, self.drawing || instance.descriptor.draw))
    }

    /// Test a bound query without committing exits. Draw systems see only
    /// members remaining after pending removals, including between frames.
    pub fn system_has(&self, name: &str, eid: u32) -> Result<bool> {
        let (index, preview) = self.bound_query(name)?;
        let q = &self.queries[index];
        Ok(if preview {
            q.peek_has(eid)
        } else {
            q.members.has(eid)
        })
    }

    /// Execute the system's public query. Draw systems always preview exits.
    /// Other systems commit them when dispatched outside the drawing phase.
    pub fn system_entities(&mut self, name: &str) -> Result<&[u32]> {
        let (query, preview) = self.bound_query(name)?;
        if preview {
            self.draw_result = self.queries[query].peek();
            return Ok(&self.draw_result);
        }
        self.commit_removals();
        Ok(&self.queries[query].members.dense)
    }

    /// Preserves the historical nested groups by query key, in system registration order.
    pub fn get_systems_by_type(&self, name: &str) -> Vec<Vec<Rc<dyn System>>> {
        let mut groups = Vec::new();
        for (index, s) in self.systems.iter().enumerate() {
            let group = &self.queries[s.query].systems;
            if group.first() == Some(&index)
                && s.descriptor.query_key.split('|').any(|part| part == name)
            {
                let visible: Vec<_> = group
                    .iter()
                    .map(|&i| &self.systems[i])
                    .filter(|s| self.exposes_system(s))
                    .map(|s| s.system.clone())
                    .collect();
                if !visible.is_empty() {
                    groups.push(visible);
                }
            }
        }
        groups
    }

    fn system_index(&self, name: &str) -> Result<usize> {
        self.find_system(name)
            .ok_or_else(|| format!("minECS - system {name} is not registered in this world"))
    }

    /// Change a bound instance's interval, offset and empty-query behavior.
    pub fn set_schedule(
        &mut self,
        name: &str,
        frame_mod: f64,
        offset: f64,
        run_empty: bool,
    ) -> Result<()> {
        let i = self.system_index(name)?;
        let d = &mut self.systems[i].descriptor;
        d.frame_mod = frame_mod;
        d.frame_mod_offset = offset;
        d.run_empty = run_empty;
        Ok(())
    }

    /// Invoke runAll explicitly, including drawing and timing behavior, regardless of schedule.
    pub fn run_system(&mut self, name: &str) -> Result<()> {
        self.run_instance(self.system_index(name)?)
    }

    fn run_instance(&mut self, index: usize) -> Result<()> {
        let instance = &self.systems[index];
        let timed = self.timing.is_some() && instance.descriptor.phase() != Phase::Draw;
        let system = instance.system.clone();
        let query = instance.query;
        let previous = self.drawing;
        if instance.descriptor.draw {
            self.drawing = true;
        }
        let before = timed.then(|| self.start_timing(query));
        let result = system.run_all(self, query);
        self.drawing = previous;
        result?;
        if let Some(start) = before {
            self.finish_timing(index, start);
        }
        Ok(())
    }

    fn execute_phase(&mut self, phase: Phase) -> Result<()> {
        let frame = self.frame;
        for i in 0..self.systems.len() {
            let s = &self.systems[i];
            if s.descriptor.phase() != phase || !s.descriptor.due(frame) {
                continue;
            }
            let query = s.query;
            if !s.descriptor.run_empty {
                if self.drawing {
                    let q = &self.queries[query];
                    if q.members.dense.is_empty() || (q.dirty && q.peek().is_empty()) {
                        continue;
                    }
                } else {
                    self.commit_removals();
                    if self.queries[query].members.dense.is_empty() {
                        continue;
                    }
                }
            }
            self.run_instance(i)?;
        }
        Ok(())
    }

    /// Advance the simulation frame and run due systems sequentially.
    pub fn step(&mut self) -> Result<()> {
        let previous = self.drawing;
        self.drawing = false;
        self.frame += 1.0;
        let result = self.execute_phase(Phase::Step);
        self.drawing = previous;
        result
    }

    /// Run due renderers at the current frame without committing query exits.
    pub fn step_draw(&mut self) -> Result<()> {
        if self.worker_events.is_some() {
            return Ok(());
        }
        let previous = self.drawing;
        self.drawing = true;
        let result = self.execute_phase(Phase::Draw);
        self.drawing = previous;
        result
    }
}
