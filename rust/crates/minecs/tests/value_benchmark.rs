//! Targeted benchmark for building JS objects keyed by entity ids. Run with
//! cargo test -p minecs --release --test value_benchmark -- --ignored --nocapture.
use minecs::Value;
use std::hint::black_box;
use std::time::Instant;

#[test]
#[ignore = "wall-clock benchmark"]
fn object_with_entity_keys() {
    let mut ids: Vec<u32> = (0..10_000).collect();
    for order in ["dense", "swap removed"] {
        if order == "swap removed" {
            for i in 0..500 {
                ids.swap_remove(i * 3);
            }
        }
        let run = || {
            let start = Instant::now();
            let value = Value::object(ids.iter().map(|&eid| (eid.to_string(), eid.into())));
            let elapsed = start.elapsed();
            assert_eq!(black_box(value).get("2000"), Some(2000.into()));
            elapsed.as_secs_f64() * 1000.0
        };
        run();
        let mut samples: Vec<_> = (0..7).map(|_| run()).collect();
        samples.sort_by(f64::total_cmp);
        println!("{order}: {} keys, median {:.3} ms", ids.len(), samples[3]);
    }
}
