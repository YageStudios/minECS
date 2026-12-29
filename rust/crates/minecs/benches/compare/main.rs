//! The TypeScript and native workloads are run separately by parity/bench/run.mjs.
mod basic;
mod complex;
/// Generated benchmark bindings.
#[path = "../../examples/generated/bench.rs"]
pub mod generated;
mod mixed;
use minecs::Result;
use serde_json::json;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

#[derive(Default)]
struct Measurements(BTreeMap<&'static str, f64>);
impl Measurements {
    fn time<T>(&mut self, name: &'static str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let start = Instant::now();
        let value = black_box(f()?);
        self.0.insert(name, start.elapsed().as_secs_f64() * 1000.);
        Ok(value)
    }
}

fn rss() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |hash, &v| {
        hash.wrapping_mul(31).wrapping_add(v as u32)
    })
}

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mode = args.first().map_or("basic", String::as_str);
    let n = args.get(1).map_or(1000, |a| a.parse::<u32>().unwrap());
    let samples = args.get(2).map_or(7, |a| a.parse::<usize>().unwrap());
    let warm = args.get(3).map_or(4, |a| a.parse::<usize>().unwrap());
    let registry = if mode != "complex" {
        basic::registry()?
    } else {
        complex::registry()?
    };
    for i in 0..warm + samples {
        let mut row = Measurements::default();
        let (full, delta) = match mode {
            "basic" => basic::run(&registry, n, &mut row)?,
            "mixed" => mixed::run(&registry, n, &mut row)?,
            "complex" => complex::run(&registry, n, &mut row)?,
            _ => return Err(format!("unknown benchmark {mode}")),
        };
        if i >= warm {
            println!(
                "{}",
                json!({"row":row.0,"rss":rss(),"full":full.len(),"delta":delta.len(),"checks":[checksum(&full),checksum(&delta)]})
            );
        }
    }
    Ok(())
}
