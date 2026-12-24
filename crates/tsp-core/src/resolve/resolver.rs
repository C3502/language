//! Stateful AST resolver implementation.

use super::*;

mod assignment_resolution;
mod assignments;
mod bindings;
mod callable_resolution;
mod calls;
mod checks;
mod compatibility;
mod declarations;
mod expressions;
mod heritage;
mod imports;
mod inference;
mod lifecycle;
mod members;
mod namespaces;
mod operators;
mod promises;
mod statements;
mod types;
