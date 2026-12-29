//! Compile-time AST runtime for the public `std/ast` contract.
//!
//! `contract_manifest.json` inventories the declarations. Generated registry
//! tables resolve a runtime kind and its operations; `nodes/` owns one file
//! per non-readonly interface. Readonly views share storage with their peer,
//! but expose only the API permitted by static checking. See `docs/macro-ast.md`.

mod core;
mod dispatch;
mod error;
mod kind;
mod member_contract;
mod nodes;
mod source_bridge;
#[doc(hidden)]
pub use source_bridge::bridge_module_items;
pub(crate) use source_bridge::{
    class_member_target_node as bridge_class_member,
    interface_member_target_node as bridge_interface_member,
    statement_target_node as bridge_statement,
};
pub(crate) use source_bridge::{declaration as bridge_declaration, export as bridge_export};
pub(crate) use source_bridge::{export_default as bridge_export_default, import as bridge_import};

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

pub use core::{AstHandle, AstNode};
pub(crate) use core::{RenderedOrigin, RenderedText};
pub(crate) use dispatch::enum_member;
pub use error::AstError;
pub use kind::AstNodeKind;
pub(crate) use nodes::macro_context::invoke_host as invoke_macro_context;
pub(crate) use nodes::quote_expression::fragment as quote_fragment;

use crate::RuntimeValue;

/// Builds a semantic type view for hosts that already hold a semantic snapshot.
///
/// Normal macro authoring obtains the same value through `TypeChecker.typeOf`;
/// this entry point keeps semantic-view contract tests independent of source
/// syntax while using the exact runtime construction path.
#[doc(hidden)]
pub fn semantic_type_value(
    model: std::sync::Arc<tsp_sema::SemanticModel>,
    module: tsp_sema::ModuleId,
    ty: tsp_sema::ty::TypeId,
) -> RuntimeValue {
    nodes::semantic_type::value(
        std::sync::Arc::new(crate::eval::host::TypeCheckerSnapshot::new(model, module)),
        ty,
    )
}

/// Checked-in inventory of every declared `std/ast` operation and its status.
pub const CONTRACT_MANIFEST: &str = include_str!("contract_manifest.json");

// Tag a lowered raw quote argument, not the source text stored on the AST.
// The evaluator also checks the argument's constant form and span.
pub(crate) const RAW_START: char = '\u{E000}';
pub(crate) const RAW_END: char = '\u{E001}';

/// Per-evaluator identifier allocation. Expansion shares reservations between
/// invocations in a pass; independent evaluators do not affect one another.
#[derive(Default)]
pub struct AstFactoryContext {
    next_suffix: u64,
    reserved: Rc<RefCell<HashSet<String>>>,
}

impl AstFactoryContext {
    pub(crate) fn for_expansion(next_suffix: u64, reserved: Rc<RefCell<HashSet<String>>>) -> Self {
        Self {
            next_suffix,
            reserved,
        }
    }

    /// Invokes the factory declared on `owner` or returns a typed contract error.
    pub fn create(&mut self, owner: &str, args: &[RuntimeValue]) -> Result<RuntimeValue, AstError> {
        let Some(kind) = dispatch::factory_kind(owner) else {
            return Err(AstError::invalid(
                format!("{owner}.create"),
                "not a declared AST factory",
            ));
        };
        let Some(factory) = dispatch::operations(kind).factory else {
            return Err(AstError::unsupported(format!("{owner}.create")));
        };
        factory(self, args)
    }

    fn unique_name(&mut self, name: &str) -> String {
        loop {
            let candidate = format!("{name}__hyg{}", self.next_suffix);
            self.next_suffix = self.next_suffix.wrapping_add(1);
            if self.reserved.borrow_mut().insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

pub(crate) fn has_factory(owner: &str) -> bool {
    dispatch::factory_kind(owner).is_some()
}

pub(crate) fn has_context_method(member: &str) -> bool {
    member_contract::member_kind(AstNodeKind::MacroContext, member)
        == Some(member_contract::Member::Method)
}

type ValueResult = Result<RuntimeValue, AstError>;
type ReadMember = fn(&AstNode, &str) -> ValueResult;
type WriteMember = fn(&mut AstNode, &str, RuntimeValue) -> Result<(), AstError>;
type InvokeMember = fn(&mut AstNode, &RuntimeValue, &str, &[RuntimeValue]) -> ValueResult;
type Factory = fn(&mut AstFactoryContext, &[RuntimeValue]) -> ValueResult;

/// Supply only the operations a concrete node implements. There is no
/// fallback to dynamic object fields for omitted operations.
#[derive(Clone, Copy)]
struct NodeOperations {
    read: Option<ReadMember>,
    write: Option<WriteMember>,
    invoke: Option<InvokeMember>,
    factory: Option<Factory>,
}

impl NodeOperations {
    const UNSUPPORTED: Self = Self {
        read: None,
        write: None,
        invoke: None,
        factory: None,
    };
}

fn check_arity(
    operation: &str,
    args: &[RuntimeValue],
    min: usize,
    max: usize,
) -> Result<(), AstError> {
    if (min..=max).contains(&args.len()) {
        return Ok(());
    }
    let expected = if min == max {
        min.to_string()
    } else {
        format!("{min}–{max}")
    };
    Err(AstError::invalid(
        operation,
        format!("expected {expected} argument(s), got {}", args.len()),
    ))
}
