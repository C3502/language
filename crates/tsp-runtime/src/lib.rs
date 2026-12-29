//! Pure-Rust runtime shared by TSP's native backend and reusable compiler
//! tooling.
//!
//! The crate deliberately has no third-party dependencies. [`core`] holds
//! pure deterministic runtime primitives, while [`vm`] holds the Safe Rust
//! Handle-GC VM and its `c_abi` C11 entrypoints, linked directly by
//! `tsp-backend-c`.

pub mod core;
pub mod vm;
