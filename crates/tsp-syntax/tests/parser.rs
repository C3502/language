//! Integration tests for the recursive-descent + Pratt parser.
//!
//! The target is split by grammar capability so failures identify whether they
//! belong to declarations, statements, expressions, types, patterns, recovery,
//! loop targets, or parser-wide validation.

#[path = "parser/common.rs"]
mod common;
#[path = "parser/declaration_forms.rs"]
mod declaration_forms;
#[path = "parser/declarations.rs"]
mod declarations;
#[path = "parser/effect_rows.rs"]
mod effect_rows;
#[path = "parser/effects.rs"]
mod effects;
#[path = "parser/errors.rs"]
mod errors;
#[path = "parser/expressions.rs"]
mod expressions;
#[path = "parser/literal_expressions.rs"]
mod literal_expressions;
#[path = "parser/loop_targets.rs"]
mod loop_targets;
#[path = "parser/lvalue_validation.rs"]
mod lvalue_validation;
#[path = "parser/patterns.rs"]
mod patterns;
#[path = "parser/statements.rs"]
mod statements;
#[path = "parser/throws_annotations.rs"]
mod throws_annotations;
#[path = "parser/types.rs"]
mod types;
#[path = "parser/validation.rs"]
mod validation;
