//! `ImportDeclaration`: module source and optional default, namespace and named clause.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::declaration::DeclarationFlags;
use super::identifier::IdentifierChild;
use super::import_specifier::{
    import_specifier_list, import_specifier_list_value, ImportSpecifierChild,
};
use super::literal::render_string;
use super::statement::optional_identifier;
use super::type_node::required_bool;
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ImportDeclarationData {
    from: String,
    specifiers: Vec<ImportSpecifierChild>,
    has_named_clause: bool,
    default_import: Option<IdentifierChild>,
    namespace_import: Option<IdentifierChild>,
    is_type_only: bool,
    annotations: Vec<AnnotationChild>,
    flags: DeclarationFlags,
}

impl ImportDeclarationData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::ImportDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        let clause = syntax.clause.as_ref();
        let named = clause.and_then(|clause| clause.named.as_deref());
        Self {
            from: tsp_syntax::decode_string_literal(&syntax.source),
            specifiers: named.map_or_else(Vec::new, |specifiers| {
                source_bridge::import_specifiers(specifiers, source, module)
            }),
            has_named_clause: named.is_some(),
            default_import: clause
                .and_then(|clause| clause.default.as_ref())
                .map(|name| source_bridge::identifier(name, source, module)),
            namespace_import: clause
                .and_then(|clause| clause.namespace.as_ref())
                .map(|name| source_bridge::identifier(name, source, module)),
            is_type_only: syntax.is_type_only,
            annotations: source_bridge::annotations(
                &syntax.annotations,
                visible_from,
                source,
                module,
            ),
            flags: DeclarationFlags::default(),
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str(&self.flags.render_prefix());
        rendered.push_str("import ");
        if self.is_type_only {
            rendered.push_str("type ");
        }

        let has_named = self.has_named_clause || !self.specifiers.is_empty();
        let mut has_clause = false;
        if let Some(default_import) = &self.default_import {
            rendered.push_str(&default_import.render());
            has_clause = true;
        }
        if let Some(namespace_import) = &self.namespace_import {
            if has_clause {
                rendered.push_str(", ");
            }
            rendered.push_str("* as ");
            rendered.push_str(&namespace_import.render());
            has_clause = true;
        }
        if has_named && self.namespace_import.is_none() {
            if has_clause {
                rendered.push_str(", ");
            }
            rendered.push('{');
            if !self.specifiers.is_empty() {
                rendered.push(' ');
                rendered.push_str(
                    &self
                        .specifiers
                        .iter()
                        .map(ImportSpecifierChild::render)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                rendered.push(' ');
            }
            rendered.push('}');
            has_clause = true;
        }
        if has_clause {
            rendered.push_str(" from ");
        }
        rendered.push_str(&render_string(&self.from));
        rendered.push(';');
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for specifier in &mut self.specifiers {
            specifier.detach();
        }
        if let Some(identifier) = &mut self.default_import {
            identifier.detach();
        }
        if let Some(identifier) = &mut self.namespace_import {
            identifier.detach();
        }
        for annotation in &mut self.annotations {
            annotation.detach();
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
    const OPERATION: &str = "ImportDeclaration.create";
    check_arity(OPERATION, args, 1, 4)?;
    let RuntimeValue::String(from) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected String from"));
    };
    let has_named_clause = args
        .get(1)
        .is_some_and(|value| !matches!(value, RuntimeValue::Undefined));
    let specifiers = import_specifier_list(OPERATION, args.get(1))?;
    let default_import = optional_identifier(OPERATION, args.get(2))?;
    let namespace_import = optional_identifier(OPERATION, args.get(3))?;
    if namespace_import.is_some() && !specifiers.is_empty() {
        return Err(AstError::invalid(
            OPERATION,
            "a namespace import cannot be combined with named specifiers",
        ));
    }
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ImportDeclaration,
        NodeState::ImportDeclaration(ImportDeclarationData {
            from: from.clone(),
            specifiers,
            has_named_clause,
            default_import,
            namespace_import,
            is_type_only: false,
            annotations: Vec::new(),
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ImportDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an import declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "isTypeOnly" => Ok(RuntimeValue::Bool(data.is_type_only)),
        "specifiers" => Ok(import_specifier_list_value(&data.specifiers)),
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ImportDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an import declaration"));
    };
    let flag = required_bool(&operation, member, &value)?;
    if data.flags.write(member, flag) {
        return Ok(());
    }
    if member == "isTypeOnly" {
        data.is_type_only = flag;
        return Ok(());
    }
    Err(AstError::unsupported(operation))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getFrom" | "getDefaultImport" | "getNamespaceImport" => (0, 0),
        "setFrom" => (1, 1),
        "setDefaultImport" | "setNamespaceImport" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ImportDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not an import declaration"));
    };
    match member {
        "getFrom" => Ok(RuntimeValue::String(data.from.clone())),
        "setFrom" => {
            let RuntimeValue::String(from) = &args[0] else {
                return Err(AstError::invalid(operation, "expected String from"));
            };
            data.from.clone_from(from);
            Ok(receiver.clone())
        }
        "getDefaultImport" => Ok(data
            .default_import
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setDefaultImport" => {
            data.default_import = optional_identifier(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getNamespaceImport" => Ok(data
            .namespace_import
            .as_ref()
            .map_or(RuntimeValue::Undefined, IdentifierChild::value)),
        "setNamespaceImport" => {
            let namespace = optional_identifier(&operation, args.first())?;
            if namespace.is_some() && !data.specifiers.is_empty() {
                return Err(AstError::invalid(
                    operation,
                    "a namespace import cannot be combined with named specifiers",
                ));
            }
            data.namespace_import = namespace;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
