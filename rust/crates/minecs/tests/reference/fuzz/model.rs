use super::*;
use std::{cell::RefCell, rc::Rc};

// The frozen registry orders FzData, FzExtra00..29, FzOther, FzPos, FzTag, FzVec.
pub(super) const DATA: usize = 0;
pub(super) const EXTRA_00: usize = 1;
pub(super) const EXTRA_28: usize = 29;
pub(super) const EXTRA_29: usize = 30;
pub(super) const OTHER: usize = 31;
pub(super) const POS: usize = 32;
pub(super) const TAG: usize = 33;
pub(super) const VEC: usize = 34;
// Numeric columns precede the object fields.
pub(super) const N: usize = 0;
const TEXT: usize = 1;
pub(super) const OBJECT: usize = 2;
pub(super) const LIST: usize = 3;
pub(super) const K: usize = 1;
pub(super) const SIZE: u32 = 40;

type Event = (&'static str, &'static str, u32);
type Trace = Rc<RefCell<Vec<Event>>>;
struct Traced(&'static str, Trace);

impl System for Traced {
    fn init(&self, _: &mut World, eid: u32) -> Result<()> {
        self.1.borrow_mut().push(("init", self.0, eid));
        Ok(())
    }
    fn cleanup(&self, _: &mut World, eid: u32) -> Result<()> {
        self.1.borrow_mut().push(("cleanup", self.0, eid));
        Ok(())
    }
    fn run(&self, w: &mut World, eid: u32) -> Result<()> {
        self.1.borrow_mut().push(("run", self.0, eid));
        match self.0 {
            "FzMove" => {
                let x = w.number(POS, eid, 0) + w.number(VEC, eid, K);
                w.set_number(POS, eid, 0, x);
                w.set_element(VEC, eid, 0, (eid % 3) as usize, -x);
            }
            "FzChurn" => {
                let x = w.number(POS, eid, 0);
                if x > 60. {
                    w.remove_component(TAG, eid)?;
                } else if x < -60. {
                    w.add_component(OTHER, eid, &Value::Undefined, true)?;
                }
            }
            "FzKill" => w.remove_entity(eid)?,
            "FzText" => w.write(
                DATA,
                eid,
                TEXT,
                &format!("{}é日{eid}", w.frame() % 7.0).into(),
            )?,
            _ => unreachable!(),
        }
        Ok(())
    }
}

struct Draw;
impl System for Draw {
    fn run_all(&self, w: &mut World, _: usize) -> Result<()> {
        w.sort_query(&[POS, TAG], |a, b| b.cmp(&a))?;
        w.query(&[VEC, TAG, OTHER])?;
        w.query(&[DATA, EXTRA_28])?;
        Ok(())
    }
}

pub(super) struct Game {
    registry: Registry,
    trace: Trace,
}

impl Game {
    pub(super) fn new() -> Result<Self> {
        let mut registry = Registry::new();
        registry.register(
            Schema::new("FzPos")
                .field(Field::new("x", FieldType::Number))
                .field(Field::new("y", FieldType::Number).default_value(7)),
        )?;
        registry.register(
            Schema::new("FzVec")
                .field(Field::new(
                    "v",
                    FieldType::Fixed(Box::new(FieldType::Float32), 3),
                ))
                .field(Field::new("k", FieldType::Int16)),
        )?;
        registry.register(
            Schema::new("FzData")
                .field(Field::new("s", FieldType::String).default_value("q"))
                .field(Field::new("o", FieldType::Object))
                .field(Field::new("n", FieldType::Number).nullable())
                .field(Field::new(
                    "list",
                    FieldType::Array(Box::new(FieldType::Number)),
                )),
        )?;
        registry.register(Schema::new("FzTag"))?;
        registry.register(Schema::new("FzOther"))?;
        for i in 0..30 {
            registry.register(Schema::new(format!("FzExtra{i:02}")))?;
        }
        let trace = Trace::default();
        for (name, components) in [
            ("FzMove", vec!["FzPos", "FzVec"]),
            ("FzChurn", vec!["FzPos", "FzTag"]),
            ("FzKill", vec!["FzOther", "FzExtra29"]),
            ("FzText", vec!["FzData"]),
        ] {
            let log = trace.clone();
            registry.system(SystemDescriptor::new(
                name,
                components.into_iter().map(String::from).collect(),
                move || Traced(name, log.clone()),
            ))?;
        }
        let mut draw =
            SystemDescriptor::new("FzDraw", vec!["FzPos".into(), "FzTag".into()], || Draw);
        draw.draw = true;
        draw.run_empty = true;
        registry.system(draw)?;
        Ok(Self { registry, trace })
    }

    pub(super) fn world(&self) -> Result<World> {
        self.registry.create_world(SIZE, Default::default())
    }

    pub(super) fn frame(
        &self,
        world: &mut World,
        commands: &[Command],
        timed: bool,
    ) -> Result<Vec<Event>> {
        self.trace.borrow_mut().clear();
        execute(world, commands)?;
        if timed {
            world.step_timing()?;
        } else {
            world.step()?;
        }
        assert_alive(world);
        Ok(self.trace.take())
    }
}
