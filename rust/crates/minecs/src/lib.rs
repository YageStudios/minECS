//! Native minECS runs a sequential simulation without a JavaScript host.
//!
//! A [Registry] holds sorted [Schema] definitions and [SystemDescriptor]
//! factories. Each [World] owns its entity allocator, columns, queries, and
//! system instances. Define components before constructing the first world.
//! A [QueryInstance] can then be reused across worlds in that registry.
//!
//! # Example
//!
//! ```
//! use minecs::{DeltaSerializer, Field, FieldType, Registry, Result, Schema};
//!
//! # fn main() -> Result<()> {
//! let mut registry = Registry::new();
//! registry.register(Schema::new("Position")
//!     .field(Field::new("x", FieldType::Number).default_value(0))
//!     .field(Field::new("y", FieldType::Number).default_value(0)))?;
//! let positions = registry.define_query(&["Position"])?;
//! let mut world = registry.world()?;
//! let pos = world.component_id("Position")?;
//! let x = world.schema(pos).handle::<f64>(pos, "x")?;
//! let entity = world.add_entity()?;
//! world.add_numbers(pos, entity, &[3., 4.])?;
//!
//! let mut sender = DeltaSerializer::new();
//! let bytes = sender.serialize_view(&mut world)?;
//! let mut peer = registry.deserialize_binary(bytes, Default::default())?;
//! positions.for_each(&mut world, |world, eid| {
//!     world.set(x, eid, world.get(x, eid) + 2.);
//!     Ok(())
//! })?;
//! peer.apply_delta(sender.serialize_view(&mut world)?)?;
//! assert_eq!(peer.get(x, entity), 5.);
//! # Ok(())
//! # }
//! ```
//!
//! # Choosing an access path
//!
//! * [World::get] and [World::set] use checked-at-binding [FieldHandle]s.
//!   Use [World::number] and [World::set_number] for JS arithmetic that
//!   must wrap or round only at the storage boundary.
//! * [World::read] and [World::write] use dynamic [Value]s. Object handles
//!   retain identity. [World::snapshot] keeps their shallow references.
//! * [World::serialize_world] captures a transportable [SerializedWorld].
//!   Load a full baseline before applying ordered [DeltaSerializer] packets.
//!
//! Numeric paths require a valid slot and matching descriptor. For untrusted
//! input, bound capacity explicitly and handle [Result] at the call site.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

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
