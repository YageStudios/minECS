//! All eight lockstep sessions in test/parity/fuzz.test.ts, using its original
//! commands, seed range and frame counts. Pass PARITY_FIRST_SEED and PARITY_SEEDS
//! to replay the same range in Vitest and cargo test.
use super::*;
mod commands;
mod model;
mod state;
use commands::*;
use model::*;
use state::assert_same;

const FRAMES: usize = 60;

fn seeds() -> std::ops::Range<u32> {
    let number = |key, default| std::env::var(key).map_or(default, |s| s.parse::<u32>().unwrap());
    let start = number("PARITY_FIRST_SEED", 0);
    let count = number("PARITY_SEEDS", 25);
    assert!(count > 0);
    start..start + count
}

#[test]
fn drawing_peeking_timing_and_serializing_do_not_change_the_simulation() -> Result<()> {
    let game = Game::new()?;
    for seed in seeds() {
        let mut random = Random(seed);
        let mut local = Random(1);
        let mut plain = game.world()?;
        let mut busy = game.world()?;
        let mut delta = DeltaSerializer::new();
        for frame in 0..FRAMES {
            let list = random.commands();
            let expected = game.frame(&mut plain, &list, false)?;
            let profile = local.next() < 0.3;
            assert_eq!(
                game.frame(&mut busy, &list, profile)?,
                expected,
                "seed {seed}, frame {frame}"
            );
            if profile {
                busy.clear_timing();
            }
            if local.next() < 0.6 {
                busy.step_draw()?;
            }
            if local.next() < 0.4 {
                busy.peek(&[POS, TAG])?;
            }
            if local.next() < 0.3 {
                busy.peek(&[VEC, TAG, OTHER])?;
            }
            if local.next() < 0.3 {
                busy.serialize_json()?;
            }
            if local.next() < 0.3 {
                delta.serialize_view(&mut busy)?;
            }
            if local.next() < 0.1 {
                delta = DeltaSerializer::new();
            }
            assert_same(&plain, &busy)?;
        }
        assert_eq!(
            plain.serialize_binary()?,
            busy.serialize_binary()?,
            "seed {seed}"
        );
    }
    Ok(())
}

#[test]
fn join_at_a_random_frame_and_run_the_same_commands() -> Result<()> {
    let game = Game::new()?;
    for mode in MODES {
        for seed in seeds() {
            let mut random = Random(seed);
            let join_at = (random.next() * FRAMES as f64 * 0.7) as usize;
            let mut host = game.world()?;
            let mut peer = game.world()?;
            for frame in 0..FRAMES {
                let list = random.commands();
                let expected = game.frame(&mut host, &list, false)?;
                if frame > join_at {
                    assert_eq!(
                        game.frame(&mut peer, &list, false)?,
                        expected,
                        "seed {seed}, frame {frame}, {mode:?}"
                    );
                    assert_same(&host, &peer)?;
                } else if frame == join_at {
                    if seed % 2 != 0 {
                        for _ in 0..5 {
                            game.frame(&mut peer, &random.commands(), false)?;
                        }
                    }
                    peer.deserialize_world(&host.serialize_world(mode)?)?;
                    assert_same(&host, &peer)?;
                }
            }
            assert_eq!(
                peer.serialize_binary()?,
                host.serialize_binary()?,
                "seed {seed}, {mode:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn mid_frame_joiners_follow_the_old_delta_stream() -> Result<()> {
    let game = Game::new()?;
    for mode in MODES {
        for seed in seeds() {
            let mut random = Random(seed);
            let mut host = game.world()?;
            let mut stream = DeltaSerializer::new();
            let mut replica = game.world()?;
            replica.load_binary(stream.serialize_view(&mut host)?)?;
            let mut joiner = None;
            for _ in 0..FRAMES {
                execute(&mut host, &random.commands())?;
                if random.next() < 0.2 {
                    let mut target = game.world()?;
                    target.deserialize_world(&host.serialize_world(mode)?)?;
                    joiner = Some(target);
                }
                game.frame(&mut host, &random.commands(), false)?;
                let payload = stream.serialize_view(&mut host)?;
                for peer in std::iter::once(&mut replica).chain(joiner.iter_mut()) {
                    peer.apply_delta(payload)?;
                    assert_same(&host, peer)?;
                    if random.next() < 0.3 {
                        peer.query(&[POS])?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn different_rates_relay_and_takeover() -> Result<()> {
    let game = Game::new()?;
    for seed in seeds() {
        let mut random = Random(seed);
        let mut host = game.world()?;
        let mut every = DeltaSerializer::new();
        let mut sometimes = DeltaSerializer::new();
        let mut relay = DeltaSerializer::new();
        let mut replica = game.world()?;
        let mut slow = game.world()?;
        let mut relayed = game.world()?;
        replica.load_binary(every.serialize_view(&mut host)?)?;
        slow.load_binary(sometimes.serialize_view(&mut host)?)?;
        relayed.load_binary(relay.serialize_view(&mut replica)?)?;
        for _ in 0..FRAMES {
            game.frame(&mut host, &random.commands(), false)?;
            replica.apply_delta(every.serialize_view(&mut host)?)?;
            assert_same(&host, &replica)?;
            relayed.apply_delta(relay.serialize_view(&mut replica)?)?;
            assert_same(&host, &relayed)?;
            if random.next() < 0.3 {
                slow.apply_delta(sometimes.serialize_view(&mut host)?)?;
                assert_same(&host, &slow)?;
            }
        }
        let mut joiner = game.world()?;
        joiner.load_binary(&host.serialize_binary()?)?;
        for frame in 0..15 {
            let list = random.commands();
            let expected = game.frame(&mut host, &list, false)?;
            for peer in [&mut replica, &mut relayed, &mut joiner] {
                assert_eq!(
                    game.frame(peer, &list, false)?,
                    expected,
                    "seed {seed}, takeover frame {frame}"
                );
                assert_same(&host, peer)?;
            }
        }
    }
    Ok(())
}
