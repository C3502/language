//! Concrete semantic `Type` subtype backed by `SemanticModel`.

use super::super::NodeOperations;
use super::semantic_type;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = semantic_type::SUBTYPE_OPERATIONS;
