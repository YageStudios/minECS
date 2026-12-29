//! Native minECS. See [Registry] for component and system definition and [World] for simulation.
#![forbid(unsafe_code)]

/// Errors use the reference runtime's messages where a JavaScript operation can fail.
pub type Result<T> = std::result::Result<T, String>;

mod codec;
mod component;
mod layout;
mod query;
mod registry;
pub mod schema;
mod sparse;
pub mod storage;
mod system;
mod timing;
mod types;
pub mod value;
pub mod wire;
mod world;

pub use component::Accessor;
pub(crate) use layout::{Header, LayoutEntry, QueryData};
pub use query::{Query, QueryInstance};
pub use registry::{Registry, WorldOptions};
pub use schema::*;
pub use sparse::SparseSet;
pub use storage::*;
pub use system::{Access, DrawSystem, System, SystemDescriptor};
pub use timing::{SystemTiming, WorldTiming};
pub use types::*;
pub use value::*;
pub use wire::{DeltaSerializer, payload_size};
pub use world::{World, WorldComponent};
mod json;
pub use json::{SerialMode, SerializedWorld};
#[cfg(not(target_family = "wasm"))]
mod worker;
#[cfg(not(target_family = "wasm"))]
pub use worker::{WorldPort, WorldWorker};
