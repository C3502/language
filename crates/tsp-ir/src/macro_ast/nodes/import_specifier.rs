//! `ImportSpecifier`: imported name, optional local alias and type-only flag.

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
pub(in crate::macro_ast) struct ImportSpecifierData {
    imported: IdentifierChild,
    local: Option<IdentifierChild>,
    is_type_only: bool,
}

impl ImportSpecifierData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::ImportSpecifier,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            imported: source_bridge::identifier(&syntax.name, source, module),
            local: syntax
                .alias
                .as_ref()
                .map(|local| source_bridge::identifier(local, source, module)),
            is_type_only: syntax.is_type_only,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        if self.is_type_only {
            rendered.push_str("type ");
        }
        rendered.push_str(&self.imported.render());
        if let Some(local) = &self.local {
            rendered.push_str(" as ");
            rendered.push_str(&local.render());
        }
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.imported.detach();
        if let Some(local) = &mut self.local {
            local.detach();
        }
    }
}

/// A validated import specifier child.
#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ImportSpecifierChild(AstHandle);

impl ImportSpecifierChild {
    pub(in crate::macro_ast) fn parse(
        operation: &str,
        value: &RuntimeValue,
    ) -> Result<Self, AstError> {
        let Some(handle) = value.ast_handle() else {
            return Err(AstError::invalid(operation, "expected ImportSpecifier"));
        };
        let valid = handle
            .try_borrow()
            .is_ok_and(|node| node.kind() == AstNodeKind::ImportSpecifier);
        valid
            .then_some(Self(handle))
            .ok_or_else(|| AstError::invalid(operation, "expected ImportSpecifier"))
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

pub(in crate::macro_ast) fn import_specifier_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<ImportSpecifierChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| ImportSpecifierChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected ImportSpecifier[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn import_specifier_list_value(
    specifiers: &[ImportSpecifierChild],
) -> RuntimeValue {
    RuntimeValue::array(specifiers.iter().map(ImportSpecifierChild::value).collect())
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ImportSpecifier.create";
    check_arity(OPERATION, args, 1, 3)?;
    let imported = IdentifierChild::parse(OPERATION, &args[0])?;
    let local = optional_identifier(OPERATION, args.get(1))?;
    let is_type_only = match args.get(2) {
        None | Some(RuntimeValue::Undefined) => false,
        Some(value) => required_bool(OPERATION, "isTypeOnly", value)?,
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ImportSpecifier,
        NodeState::ImportSpecifier(ImportSpecifierData {
            imported,
            local,
            is_type_only,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ImportSpecifier(data) = &node.state else {
        return Err(node.invalid(member, "not an import specifier"));
    };
    match member {
        "isTypeOnly" => Ok(RuntimeValue::Bool(data.is_type_only)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ImportSpecifier(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an import specifier"));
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
        "getImported" | "getLocal" => (0, 0),
        "setImported" => (1, 1),
        "setLocal" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ImportSpecifier(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an import specifier"));
    };
    match member {
        "getImported" => Ok(data.imported.value()),
        "setImported" => {
            data.imported = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getLocal" => Ok(data
            .local
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setLocal" => {
            data.local = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
