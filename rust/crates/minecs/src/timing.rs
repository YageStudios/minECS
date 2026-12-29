use crate::{Result, World};

/// Elapsed times are milliseconds, including custom run_all implementations.
#[derive(Debug, Default, Clone)]
pub struct SystemTiming {
    /// System identity from the registered descriptor.
    pub name: String,
    /// Inclusive elapsed milliseconds for this system.
    pub total_time: f64,
    /// Number of entity visits attributed to measured batches.
    pub total_calls: usize,
    /// Elapsed milliseconds per entity, or zero when no entities were counted.
    pub average_time: f64,
}

/// Aggregate profile since the most recent timed frame.
#[derive(Debug, Default, Clone)]
pub struct WorldTiming {
    /// Only systems that ran, in first completion order.
    pub systems: Vec<SystemTiming>,
    /// Sum of measured system times in milliseconds.
    pub total_time: f64,
}

#[cfg(not(target_family = "wasm"))]
fn now() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

impl World {
    /// Supply a monotonic millisecond clock. Bare WebAssembly has no clock.
    pub fn set_clock(&mut self, clock: fn() -> f64) {
        self.clock = Some(clock);
    }
    /// Inspect the active profile, including later manual calls.
    pub fn timing(&self) -> Option<&WorldTiming> {
        self.timing.as_ref()
    }
    /// The reference enables timing for inactive and manual instances too,
    /// but only lists systems that ran in the aggregate world timing report.
    pub fn system_timing(&self, name: &str) -> Option<SystemTiming> {
        let timing = self.timing.as_ref()?;
        let instance = self.systems.iter().find(|s| s.descriptor.name == name)?;
        if instance.descriptor.phase() == crate::system::Phase::Draw {
            return None;
        }
        Some(
            timing
                .systems
                .iter()
                .find(|s| s.name == name)
                .cloned()
                .unwrap_or_else(|| SystemTiming {
                    name: name.into(),
                    ..SystemTiming::default()
                }),
        )
    }
    /// Disable profiling and release all accumulated counters.
    pub fn clear_timing(&mut self) {
        self.timing = None;
    }

    /// Start a fresh profile and execute one simulation step. Bare WASM requires a clock.
    pub fn step_timing(&mut self) -> Result<()> {
        #[cfg(not(target_family = "wasm"))]
        self.clock.get_or_insert(now);
        if self.clock.is_none() {
            return Err("minECS - use set_clock before profiling on this target".into());
        }
        self.timing = Some(WorldTiming::default());
        self.step()
    }

    pub(crate) fn start_timing(&self, query: usize) -> (f64, Option<usize>) {
        let q = &self.queries[query];
        // A dirty query returns a copy, otherwise the reference counts the
        // length of its live list *after* runAll.
        let copied = q.dirty.then(|| q.peek().len());
        (self.clock.unwrap()(), copied)
    }

    pub(crate) fn finish_timing(&mut self, index: usize, (start, count): (f64, Option<usize>)) {
        let Some(timing) = &mut self.timing else {
            return;
        };
        let elapsed = self.clock.unwrap()() - start;
        let system = &self.systems[index];
        let name = &system.descriptor.name;
        let calls = count.unwrap_or_else(|| self.queries[system.query].members.dense.len());
        let i = timing
            .systems
            .iter()
            .position(|s| s.name == *name)
            .unwrap_or_else(|| {
                timing.systems.push(SystemTiming {
                    name: name.clone(),
                    ..Default::default()
                });
                timing.systems.len() - 1
            });
        let t = &mut timing.systems[i];
        t.total_calls += calls;
        t.total_time += elapsed;
        t.average_time = if t.total_calls == 0 {
            0.0
        } else {
            t.total_time / t.total_calls as f64
        };
        timing.total_time += elapsed;
    }
}
