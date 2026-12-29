//! Spawn and removal schedule and delta vectors from test/benchmark.test.ts.
use super::{
    Measurements,
    basic::{HP, POS, VEL},
};
use minecs::*;
use std::collections::VecDeque;

pub fn run(r: &Registry, n: u32, m: &mut Measurements) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut game = r.create_world(20000, Default::default())?;
    for i in 0..5000 {
        let e = game.add_entity()?;
        game.add_component(
            POS,
            e,
            &Value::object([("x", i.into()), ("y", i.into())]),
            true,
        )?;
        game.add_component(
            VEL,
            e,
            &Value::object([("vx", 1.into()), ("vy", 1.into())]),
            true,
        )?;
        game.add_component(
            HP,
            e,
            &Value::object([("hp", 100.into()), ("maxHp", 100.into())]),
            true,
        )?;
    }
    let mut spawned = VecDeque::new();
    m.time("spawnDespawnStep", || {
        for frame in 0..100 {
            for j in 0..50 {
                let e = game.add_entity()?;
                game.add_component(
                    POS,
                    e,
                    &Value::object([("x", frame.into()), ("y", j.into())]),
                    true,
                )?;
                game.add_component(
                    VEL,
                    e,
                    &Value::object([("vx", 1.into()), ("vy", (-1).into())]),
                    true,
                )?;
                spawned.push_back(e);
            }
            for _ in 0..30 {
                game.remove_entity(spawned.pop_front().unwrap())?;
            }
            game.step()?;
        }
        Ok(())
    })?;
    assert_eq!(game.entities().len(), 7000);
    assert_eq!(game.number(POS, 0, 0), 100.);

    let mut w = r.create_world(n * 2, Default::default())?;
    let vec = w.component_id("BenchDeltaVector")?;
    for i in 0..n {
        let e = w.add_entity()?;
        w.add_component(
            POS,
            e,
            &Value::object([("x", i.into()), ("y", (i * 2).into())]),
            true,
        )?;
        w.add_component(
            VEL,
            e,
            &Value::object([("vx", 1.into()), ("vy", (-1).into())]),
            true,
        )?;
        w.add_component(
            vec,
            e,
            &Value::object([("samples", Value::array((0..8).map(|j| (i + j).into())))]),
            true,
        )?;
    }
    let full = m.time("vectorBinary", || w.serialize_binary())?;
    let mut peer = m.time("vectorLoad", || {
        let mut peer = r.create_world(5000, Default::default())?;
        peer.load_binary(&full)?;
        Ok(peer)
    })?;
    let mut d = DeltaSerializer::new();
    d.serialize(&mut w)?;
    let delta = m.time("vectorChangeSend", || {
        for e in (0..n).step_by(10) {
            let j = ((e + 1) % 8) as usize;
            w.set_element(vec, e, 0, j, w.element(vec, e, 0, j) + 1.);
        }
        d.serialize(&mut w)
    })?;
    m.time("vectorApply", || peer.apply_delta(&delta))?;
    assert_eq!(peer.element(vec, 0, 0, 1), 2.);
    assert!(delta.len() < full.len());
    Ok((full, delta))
}
