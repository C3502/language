//! Thin Language Server Protocol implementation for TSP.
//!
//! Consumes the read-only [`tsp_sema::SemanticModel`] directly without
//! duplicating parsing, name resolution, or type checking logic.
