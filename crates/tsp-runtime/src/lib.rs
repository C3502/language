//! Pure-Rust runtime shared by TSP's native backend and reusable compiler
//! tooling.
//!
//! The crate deliberately has no third-party dependencies.  Its [`core`]
//! modules contain deterministic, testable implementations of runtime
//! operations; [`ffi`] exposes a small C ABI backed by those functions for
//! `tsp-backend-c`'s generated C runtime.

pub mod abi;
pub mod core;
pub mod ffi;
pub mod vm;
