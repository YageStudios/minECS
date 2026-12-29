//! Native minECS. See [Registry] for component and system definition and [World] for simulation.
#![forbid(unsafe_code)]

/// Errors use the reference runtime's messages where a JavaScript operation can fail.
pub type Result<T> = std::result::Result<T, String>;
