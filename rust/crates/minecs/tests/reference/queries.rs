//! test/Query.test.ts, test/parity/queries.test.ts and synthetic stale
//! memberships from test/Coverage.*. Populate private sets via a JSON load.
use super::*;
use std::cell::Cell;

#[derive(Default)]
struct Hooks {
    joined: Cell<u32>,
    left: Cell<u32>,
}

impl System for Hooks {
    fn init(&self, _: &mut World, _: u32) -> Result<()> {
        self.joined.set(self.joined.get() + 1);
        Ok(())
    }
    fn cleanup(&self, _: &mut World, _: u32) -> Result<()> {
        self.left.set(self.left.get() + 1);
        Ok(())
    }
}

fn with_pair() -> Result<World> {
    let mut r = Registry::new();
    r.register(Schema::new("A"))?;
    r.register(Schema::new("B"))?;
    r.system(SystemDescriptor::new(
        "pair",
        vec!["A".into(), "B".into()],
        Hooks::default,
    ))?;
    r.world()
}

#[test]
fn stale_membership_is_cleaned_when_only_half_the_match_returns() -> Result<()> {
    let mut w = with_pair()?;
    let pair = w.get_system_as::<Hooks>("pair").unwrap();
    let id = spawn(&mut w, 0)?;
    w.add_component(1, id, &Value::Undefined, true)?;
    w.disable_component(0, id)?;
    w.disable_component(1, id)?;
    assert_eq!(pair.joined.get(), 1);
    assert_eq!(pair.left.get(), 0);
    w.add_component(0, id, &Value::Undefined, true)?;
    assert_eq!(pair.left.get(), 1);
    assert_eq!(w.system_query("pair").unwrap().to_remove.dense, [id]);
    assert!(w.query(&[0, 1])?.is_empty());
    Ok(())
}

#[test]
fn inconsistent_membership_and_over_attached_queries_are_repaired() -> Result<()> {
    let mut w = with_pair()?;
    let id = w.add_entity()?;
    let pair = w.get_system_as::<Hooks>("pair").unwrap();
    let snapshot = w.serialize_json()?;
    let query = snapshot.get("queryMap").unwrap().get("A|B").unwrap();
    let pending = query.get("toRemove").unwrap();
    pending.set("dense", Value::array([id.into()]))?;
    pending.set("sparse", Value::array([0.into()]))?;
    w.load_json(&snapshot)?;
    w.add_component(1, id, &Value::Undefined, true)?;
    assert!(w.system_query("pair").unwrap().to_remove.dense.is_empty());
    assert_eq!(pair.left.get(), 0);

    pending.set("dense", Value::array([]))?;
    pending.set("sparse", Value::array([]))?;
    query.set("dense", Value::array([id.into()]))?;
    query.set("sparse", Value::array([0.into()]))?;
    w.load_json(&snapshot)?;
    w.add_component(1, id, &Value::Undefined, true)?;
    assert_eq!(pair.left.get(), 1);
    assert!(w.query(&[0, 1])?.is_empty());

    // B is still attached to a query whose mask now only needs A.
    w.add_component(0, id, &Value::Undefined, true)?;
    assert_eq!(pair.joined.get(), 1);
    let snapshot = w.serialize_json()?;
    let query = snapshot.get("queryMap").unwrap().get("A|B").unwrap();
    query.set("masks", Value::object([("0", 1.into())]))?;
    query.set("dense", Value::array([]))?;
    query.set("sparse", Value::array([]))?;
    w.load_json(&snapshot)?;
    w.remove_component(1, id)?;
    assert_eq!(pair.joined.get(), 2);
    assert_eq!(w.query(&[0, 1])?, [id]);
    Ok(())
}

#[test]
fn cross_generation_queries_need_all_bits_and_skip_dead_slots() -> Result<()> {
    let mut r = Registry::new();
    for i in 0..33 {
        r.register(Schema::new(format!("Q{i:02}")))?;
    }
    let mut w = r.world()?;
    let a = w.add_entity()?;
    let dead = w.add_entity()?;
    let b = w.add_entity()?;
    w.remove_entity(dead)?;
    assert!(w.query(&[0, 32])?.is_empty());
    w.add_component(0, a, &Value::Undefined, true)?;
    w.add_component(32, b, &Value::Undefined, true)?;
    assert!(w.query(&[32, 0])?.is_empty());
    w.add_component(32, a, &Value::Undefined, true)?;
    w.add_component(0, b, &Value::Undefined, true)?;
    assert_eq!(w.query(&[0, 32])?, [a, b]);
    assert_eq!(w.query(&[32])?, [a, b]);
    assert_eq!(w.query(&[])?, [a, b]);
    r.register(Schema::new("Q32"))?;
    w.add_component(w.component_id("Q32")?, a, &Value::Undefined, true)?;
    assert_eq!(w.query(&[32])?, [a, b]);
    w.remove_component(0, a)?;
    w.remove_component(32, b)?;
    assert!(w.query(&[0, 32])?.is_empty());
    assert_eq!(w.query(&[32])?, [a]);
    Ok(())
}
