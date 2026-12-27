//! `ExportSpecifier`: local name, optional exported alias and type-only flag.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::core::{AstHandle, NodeState};
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::identifier::IdentifierChild;
use super::statement::optional_identifier;
use super::type_node::required_bool;
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ExportSpecifierData {
    local: IdentifierChild,
    exported: Option<IdentifierChild>,
    is_type_only: bool,
}

impl ExportSpecifierData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::ExportSpecifier,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            local: source_bridge::identifier(&syntax.name, source, module),
            exported: syntax
                .alias
                .as_ref()
                .map(|exported| source_bridge::identifier(exported, source, module)),
            is_type_only: syntax.is_type_only,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        if self.is_type_only {
            rendered.push_str("type ");
        }
        rendered.push_str(&self.local.render());
        if let Some(exported) = &self.exported {
            rendered.push_str(" as ");
            rendered.push_str(&exported.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.local.detach();
        if let Some(exported) = &mut self.exported {
            exported.detach();
        }
    }
}

/// A validated export specifier child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ExportSpecifierChild(AstHandle);

impl ExportSpecifierChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected ExportSpecifier"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::ExportSpecifier);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected ExportSpecifier"))
    }

    pub(in crate::macro_ast) fn value(&self) -> RuntimeValue {
        RuntimeValue::from_ast_handle(Rc::clone(&self.0))
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        self.0.borrow().render()
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        let cloned = self.0.borrow().clone_node();
        self.0 = Rc::new(RefCell::new(cloned));
    }
}

pub(in crate::macro_ast) fn export_specifier_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<ExportSpecifierChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| ExportSpecifierChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected ExportSpecifier[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn export_specifier_list_value(
    specifiers: &[ExportSpecifierChild],
) -> RuntimeValue {
    RuntimeValue::array(specifiers.iter().map(ExportSpecifierChild::value).collect())
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ExportSpecifier.create";
    check_arity(OPERATION, args, 1, 3)?;
    let local = IdentifierChild::parse(OPERATION, &args[0])?;
    let exported = optional_identifier(OPERATION, args.get(1))?;
    let is_type_only = match args.get(2) {
        None | Some(RuntimeValue::Undefined) => false,
        Some(value) => required_bool(OPERATION, "isTypeOnly", value)?,
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ExportSpecifier,
        NodeState::ExportSpecifier(ExportSpecifierData {
            local,
            exported,
            is_type_only,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ExportSpecifier(data) = &node.state else {
        return Err(node.invalid(member, "not an export specifier"));
    };
    match member {
        "isTypeOnly" => Ok(RuntimeValue::Bool(data.is_type_only)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ExportSpecifier(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an export specifier"));
    };
    if member == "isTypeOnly" {
        data.is_type_only = required_bool(&operation, member, &value)?;
        Ok(())
    } else {
        Err(AstError::unsupported(operation))
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getLocal" | "getExported" => (0, 0),
        "setLocal" => (1, 1),
        "setExported" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ExportSpecifier(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an export specifier"));
    };
    match member {
        "getLocal" => Ok(data.local.value()),
        "setLocal" => {
            data.local = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getExported" => Ok(data
            .exported
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setExported" => {
            data.exported = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
