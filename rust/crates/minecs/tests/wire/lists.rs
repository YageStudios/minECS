//! Header patch behavior from test/parity/lists.test.ts.
use super::*;
use minecs::SerialMode;

fn filled(size: u32, count: u32) -> (Registry, World) {
    let registry = registry([Schema::new("A"), Schema::new("B")]);
    let mut host = world(&registry, size);
    host.query(&[0, 1]).unwrap();
    host.query(&[0]).unwrap();
    for eid in 0..count {
        spawn(&mut host, 0);
        add(&mut host, 1, eid);
    }
    (registry, host)
}

fn assert_lists(a: &World, b: &World) {
    assert_eq!(a.entities(), b.entities());
    assert_eq!(a.removed(), b.removed());
    assert_eq!(a.entity_cursor(), b.entity_cursor());
    assert_eq!(a.size(), b.size());
    assert_eq!(a.queries().len(), b.queries().len());
    for (x, y) in a.queries().iter().zip(b.queries()) {
        assert_eq!(x.name, y.name);
        assert_eq!(x.dirty, y.dirty);
        assert_eq!(x.members.dense, y.members.dense);
        assert_eq!(x.to_remove.dense, y.to_remove.dense);
    }
}

#[test]
fn idle_and_small_changes_stay_small_across_index_widths() {
    for count in [100, 5000, 60000, 70000] {
        let (registry, mut host) = filled(count + 50, count);
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        send(&mut stream, &mut host, &mut peer);
        assert!(send(&mut stream, &mut host, &mut peer) < 100);
        let new = spawn(&mut host, 0);
        add(&mut host, 1, new);
        host.remove_entity(40).unwrap();
        assert!(send(&mut stream, &mut host, &mut peer) < 200);
        assert_lists(&host, &peer);
        host.query(&[0]).unwrap();
        assert!(send(&mut stream, &mut host, &mut peer) < 200);
        assert_lists(&host, &peer);
    }
}

#[test]
fn growing_shrinking_sorting_emptying_and_refilling() {
    let (registry, mut host) = filled(200, 30);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    host.sort_query(&[0, 1], |a, b| b.cmp(&a)).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    for _ in 0..40 {
        let eid = spawn(&mut host, 0);
        add(&mut host, 1, eid);
    }
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    for eid in (0..70).step_by(2) {
        host.remove_entity(eid).unwrap();
    }
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    host.query(&[0, 1]).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    for eid in host.entities().to_vec() {
        host.remove_entity(eid).unwrap();
    }
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    host.commit_removals();
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    spawn(&mut host, 0);
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
}

#[test]
fn replicas_can_sort_commit_and_replay_the_same_delta() {
    let (registry, mut host) = filled(60, 10);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    host.remove_entity(2).unwrap();
    host.remove_entity(5).unwrap();
    let patch = stream.serialize(&mut host).unwrap();
    assert_eq!(patch[2], 2);
    for _ in 0..2 {
        peer.apply_delta(&patch).unwrap();
        assert_lists(&host, &peer);
    }
    peer.query(&[0]).unwrap();
    peer.sort_query(&[0, 1], |a, b| b.cmp(&a)).unwrap();
    peer.sort_entities(|a, b| b.cmp(&a));
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    let eid = spawn(&mut host, 0);
    add(&mut host, 1, eid);
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    assert_eq!(host.query(&[0]).unwrap(), peer.query(&[0]).unwrap());
}

#[test]
fn skipped_patch_or_whole_list_delta_is_detected_before_mutation() {
    for before in [0, 1, 3] {
        let (registry, mut host) = filled(60, 10);
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        for _ in 0..before {
            send(&mut stream, &mut host, &mut peer);
        }
        if before != 0 {
            host.serialize_binary().unwrap();
        }
        spawn(&mut host, 0);
        let skipped = stream.serialize(&mut host).unwrap();
        assert_eq!(skipped[2], 1);
        spawn(&mut host, 0);
        let later = stream.serialize(&mut host).unwrap();
        assert_eq!(later[2], 2);
        let old = peer.serialize_binary().unwrap();
        assert!(
            peer.apply_delta(&later)
                .unwrap_err()
                .contains("was one skipped?")
        );
        assert_eq!(peer.serialize_binary().unwrap(), old);
        peer.apply_delta(&skipped).unwrap();
        peer.apply_delta(&later).unwrap();
        assert_lists(&host, &peer);
    }
}

#[test]
fn loading_snapshots_or_registering_new_queries_changes_the_delta_layout() {
    let (registry, mut host) = filled(64, 20);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    send(&mut stream, &mut host, &mut peer);
    host.query(&[1]).unwrap();
    let changed = stream.serialize(&mut host).unwrap();
    assert_eq!(changed[2], 1);
    peer.apply_delta(&changed).unwrap();
    assert_lists(&host, &peer);
    let (_, mut smaller) = filled(30, 9);
    smaller.remove_entity(3).unwrap();
    host.load_binary(&smaller.serialize_binary().unwrap())
        .unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    spawn(&mut host, 0);
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
}

#[test]
fn lists_that_change_and_change_back_around_a_snapshot() {
    for mode in [SerialMode::Binary, SerialMode::Json, SerialMode::Base64] {
        let (registry, mut host) = filled(60, 10);
        let (mut stream, mut peer) = baseline(&registry, &mut host);
        send(&mut stream, &mut host, &mut peer);
        send(&mut stream, &mut host, &mut peer);
        let transient = spawn(&mut host, 0);
        let snapshot = host.serialize_world(mode).unwrap();
        let mut joiner = registry
            .deserialize_world(&snapshot, WorldOptions::default())
            .unwrap();
        host.remove_entity(transient).unwrap();
        host.commit_removals();
        for i in 0..3 {
            let patch = stream.serialize(&mut host).unwrap();
            assert_eq!(patch[2], if i == 0 { 1 } else { 2 });
            for target in [&mut peer, &mut joiner] {
                target.apply_delta(&patch).unwrap();
                assert_lists(&host, target);
                assert_eq!(host.entity_masks(), target.entity_masks());
            }
            spawn(&mut host, 0);
        }
    }
}

#[test]
fn half_million_entity_run_outgrows_the_initial_buffer() {
    let registry = Registry::new();
    let mut host = world(&registry, 600000);
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    for _ in 0..500000 {
        host.add_entity().unwrap();
    }
    let bytes = stream.serialize_view(&mut host).unwrap();
    assert_eq!(bytes[2], 2);
    assert!(bytes.len() > 1_000_000);
    peer.apply_delta(bytes).unwrap();
    assert_eq!(peer.entities().len(), 500000);
    assert_lists(&host, &peer);
}

#[test]
fn late_query_and_component_appear_between_deltas() {
    let registry = registry([Schema::new("A"), Schema::new("B"), Schema::new("Late")]);
    let mut host = registry
        .create_world(
            55,
            WorldOptions {
                components: Some(vec!["A".into(), "B".into()]),
                systems: None,
            },
        )
        .unwrap();
    host.query(&[0, 1]).unwrap();
    host.query(&[0]).unwrap();
    for i in 0..5 {
        spawn(&mut host, 0);
        add(&mut host, 1, i);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    send(&mut stream, &mut host, &mut peer);
    host.query(&[1]).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    assert_eq!(host.component_list(), &[0, 1]);
    assert_eq!(peer.component_list(), &[0, 1, 2]);
    let id = spawn(&mut host, 0);
    add(&mut host, 1, id);
    send(&mut stream, &mut host, &mut peer);
    assert_lists(&host, &peer);
    add(&mut host, 2, 1);
    let change = stream.serialize_view(&mut host).unwrap();
    assert_eq!(change[2], 1);
    peer.apply_delta(change).unwrap();
    assert_eq!(peer.component_list(), host.component_list());
    assert!(peer.has_component(2, 1));
    host.remove_entity(1).unwrap();
    send(&mut stream, &mut host, &mut peer);
    assert_eq!(
        host.serialize_binary().unwrap(),
        peer.serialize_binary().unwrap()
    );
}

#[test]
fn disabled_membership_can_be_retired_after_a_replica_takes_over() {
    let registry = registry([Schema::new("A")]);
    let mut host = world(&registry, 64);
    host.query(&[0]).unwrap();
    for _ in 0..3 {
        spawn(&mut host, 0);
    }
    let (mut stream, mut peer) = baseline(&registry, &mut host);
    send(&mut stream, &mut host, &mut peer);
    host.disable_component(0, 1).unwrap();
    send(&mut stream, &mut host, &mut peer);
    let mut worlds = vec![peer];
    for mode in [SerialMode::Binary, SerialMode::Base64, SerialMode::Json] {
        worlds.push(
            registry
                .deserialize_world(&host.serialize_world(mode).unwrap(), Default::default())
                .unwrap(),
        );
    }
    host.remove_entity(1).unwrap();
    assert_eq!(host.query(&[0]).unwrap(), &[0, 2]);
    host.step().unwrap();
    for mut w in worlds {
        assert!(w.query_has(&[0], 1));
        assert!(!w.has_component(0, 1));
        w.remove_entity(1).unwrap();
        assert_eq!(w.query(&[0]).unwrap(), &[0, 2]);
        w.step().unwrap();
        assert_eq!(
            w.serialize_binary().unwrap(),
            host.serialize_binary().unwrap()
        );
    }
}
