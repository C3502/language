//! C11 native backend for TSP.
//!
//! Consumes only [`tsp_ir::CoreProgram`] and emits clean, human-readable C11
//! paired with a modular C11 runtime compiled by the host C compiler (`cc`/`clang`).
