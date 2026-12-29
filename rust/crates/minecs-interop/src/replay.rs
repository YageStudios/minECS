//! Re-run the recorded TypeScript operations without requiring Node in cargo test.
use super::*;
use std::fs;
use std::path::Path;

fn check(expected: &Json, actual: &Json, path: &str) {
    match (expected, actual) {
        // The operation protocol carries JS numbers, independent of serde_json's
        // choice of integer or fractional internal representation.
        (Json::Number(a), Json::Number(b)) => {
            assert_eq!(
                a.as_f64().map(f64::to_bits),
                b.as_f64().map(f64::to_bits),
                "{path}"
            );
        }
        (Json::Object(a), Json::Object(b)) => {
            assert_eq!(
                a.keys().collect::<Vec<_>>(),
                b.keys().collect::<Vec<_>>(),
                "{path}"
            );
            for (key, value) in a {
                check(value, &b[key], &format!("{path}.{key}"));
            }
        }
        (Json::Array(a), Json::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                check(x, y, &format!("{path}[{i}]"));
            }
        }
        _ => assert_eq!(expected, actual, "{path}"),
    }
}

fn replay(inject: bool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../parity");
    let mut files: Vec<_> = fs::read_dir(root.join("fixtures"))
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    files.sort();
    assert!(!files.is_empty());
    for file in files {
        let name = file.to_str().unwrap();
        if !name.ends_with(".json") {
            continue;
        }
        let input = fs::read(root.join("fixtures").join(name)).unwrap();
        let operations: Vec<Json> = serde_json::from_slice(&input).unwrap();
        let text = fs::read_to_string(root.join("reference").join(format!("{name}l"))).unwrap();
        assert_eq!(text.lines().count(), operations.len(), "{name}");
        let mut runner = Runner::default();
        let mut packets: HashMap<String, Json> = HashMap::new();
        for (i, (mut op, line)) in operations.into_iter().zip(text.lines()).enumerate() {
            let expected: Json = serde_json::from_str(line).unwrap();
            if inject
                && matches!(op["op"].as_str(), Some("deserializeWorld" | "applyDelta"))
                && op.get("payload").is_none()
            {
                op["payload"] = packets[op["from"].as_str().unwrap()].clone();
            }
            let actual = runner.next(&op).unwrap();
            check(&expected, &actual, &format!("{name} operation {i}"));
            if let Some(prior) = op["sameAs"].as_str() {
                check(
                    &packets[prior],
                    &actual["result"],
                    &format!("{name} operation {i} sameAs {prior}"),
                );
            }
            if matches!(
                op["op"].as_str(),
                Some("generateDelta" | "serializeWorld" | "hashWorldState")
            ) && op["as"].is_string()
                && expected.get("result").is_some()
            {
                packets.insert(
                    op["as"].as_str().unwrap().to_owned(),
                    expected["result"].clone(),
                );
            }
        }
    }
}

#[test]
fn replay_native_roundtrips() {
    replay(false);
}

#[test]
fn consume_typescript_snapshots_and_deltas() {
    replay(true);
}
