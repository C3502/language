//! `ExportDeclaration`: named re-export or wildcard export clause.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::declaration::DeclarationFlags;
use super::export_specifier::{
    export_specifier_list, export_specifier_list_value, ExportSpecifierChild,
};
use super::identifier::IdentifierChild;
use super::literal::render_string;
use super::statement::optional_identifier;
use super::type_node::{optional_bool, required_bool};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ExportDeclarationData {
    specifiers: Vec<ExportSpecifierChild>,
    is_type_only: bool,
    is_all_export: bool,
    from: Option<String>,
    namespace_export: Option<IdentifierChild>,
    flags: DeclarationFlags,
}

impl ExportDeclarationData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::ExportDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        let (specifiers, is_all_export, from, namespace_export) = match &syntax.kind {
            syntax::ExportKind::Named(specifiers, from) => (
                source_bridge::export_specifiers(specifiers, source, module),
                false,
                from.as_deref().map(tsp_syntax::decode_string_literal),
                None,
            ),
            syntax::ExportKind::All(namespace, from) => (
                Vec::new(),
                true,
                Some(tsp_syntax::decode_string_literal(from)),
                namespace
                    .as_ref()
                    .map(|namespace| source_bridge::identifier(namespace, source, module)),
            ),
        };
        Self {
            specifiers,
            is_type_only: syntax.is_type_only,
            is_all_export,
            from,
            namespace_export,
            flags: DeclarationFlags {
                is_exported: true,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::from("export ");
        if self.is_type_only {
            rendered.push_str("type ");
        }
        if self.is_all_export {
            rendered.push('*');
            if let Some(namespace_export) = &self.namespace_export {
                rendered.push_str(" as ");
                rendered.push_str(&namespace_export.render());
            }
        } else {
            rendered.push('{');
            if !self.specifiers.is_empty() {
                rendered.push(' ');
                rendered.push_str(
                    &self
                        .specifiers
                        .iter()
                        .map(ExportSpecifierChild::render)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                rendered.push(' ');
            }
            rendered.push('}');
        }
        if let Some(from) = &self.from {
            rendered.push_str(" from ");
            rendered.push_str(&render_string(from));
        }
        rendered.push(';');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for specifier in &mut self.specifiers {
            specifier.detach();
        }
        if let Some(namespace_export) = &mut self.namespace_export {
            namespace_export.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ExportDeclaration.create";
    check_arity(OPERATION, args, 0, 5)?;
    let specifiers = export_specifier_list(OPERATION, args.first())?;
    let is_type_only = optional_bool(OPERATION, "isTypeOnly", args.get(1))?;
    let is_all_export = optional_bool(OPERATION, "isAllExport", args.get(2))?;
    let from = match args.get(3) {
        None | Some(RuntimeValue::Undefined) => None,
        Some(RuntimeValue::String(from)) => Some(from.clone()),
        Some(_) => return Err(AstError::invalid(OPERATION, "expected String from")),
    };
    let namespace_export = optional_identifier(OPERATION, args.get(4))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ExportDeclaration,
        NodeState::ExportDeclaration(ExportDeclarationData {
            specifiers,
            is_type_only,
            is_all_export,
            from,
            namespace_export,
            flags: DeclarationFlags {
                is_exported: true,
                is_default_export: false,
            },
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ExportDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an export declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "isTypeOnly" => Ok(RuntimeValue::Bool(data.is_type_only)),
        "isAllExport" => Ok(RuntimeValue::Bool(data.is_all_export)),
        "specifiers" => Ok(export_specifier_list_value(&data.specifiers)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ExportDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an export declaration"));
    };
    let flag = required_bool(&operation, member, &value)?;
    if data.flags.write(member, flag) {
        return Ok(());
    }
    match member {
        "isTypeOnly" => data.is_type_only = flag,
        "isAllExport" => data.is_all_export = flag,
        _ => return Err(AstError::unsupported(operation)),
    }
    Ok(())
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getFrom" | "getNamespaceExport" => (0, 0),
        "setFrom" | "setNamespaceExport" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ExportDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an export declaration"));
    };
    match member {
        "getFrom" => Ok(data.from.as_ref().map_or(RuntimeValue::Undefined, |from| {
            RuntimeValue::String(from.clone())
        })),
        "setFrom" => {
            data.from = match args.first() {
                None | Some(RuntimeValue::Undefined) => None,
                Some(RuntimeValue::String(from)) => Some(from.clone()),
                Some(_) => return Err(AstError::invalid(operation, "expected String from")),
            };
            Ok(receiver.clone())
        }
        "getNamespaceExport" => Ok(data
            .namespace_export
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setNamespaceExport" => {
            data.namespace_export = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
