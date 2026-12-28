//! Integration tests for bidirectional type checking.
//!
//! The target is split by semantic capability so failures identify whether
//! they belong to operators, literals, classes, calls, protocols, contextual
//! inference, initializers, flow narrowing, or type-level/macro behavior.

#[path = "type_check/calls.rs"]
mod calls;
#[path = "type_check/classes.rs"]
mod classes;
#[path = "type_check/common.rs"]
mod common;
#[path = "type_check/contextual.rs"]
mod contextual;
#[path = "type_check/flow.rs"]
mod flow;
#[path = "type_check/initializers.rs"]
mod initializers;
#[path = "type_check/literals.rs"]
mod literals;
#[path = "type_check/operators.rs"]
mod operators;
#[path = "type_check/protocols.rs"]
mod protocols;
#[path = "type_check/stdlib_and_tail.rs"]
mod stdlib_and_tail;
#[path = "type_check/typeof_and_macros.rs"]
mod typeof_and_macros;
