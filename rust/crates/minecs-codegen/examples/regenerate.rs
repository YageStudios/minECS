//! Refresh the checked-in modules from their source descriptors.
#[path = "../fixtures/mod.rs"]
mod fixtures;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (path, source) in fixtures::bindings()? {
        std::fs::write(&path, source)?;
        println!("Wrote {}", path.display());
    }
    Ok(())
}
