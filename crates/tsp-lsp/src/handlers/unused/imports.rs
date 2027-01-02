use tsp_diagnostics::Span;
use tsp_sema::SemanticModel;
use tsp_syntax::ast::{
    Declaration, ImportDeclaration, ModuleItem, NamespaceItem, SourceFile, StmtKind,
};

use super::exemptions::ExemptionInfo;
use super::{raw_symbol_target, Candidate};

pub(super) fn collect_import_candidates(
    model: &SemanticModel,
    raw_text: &str,
    ast: &SourceFile,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    collect_imports_from_module_items(model, raw_text, &ast.items, "", exemptions, out);
    collect_imports_from_namespaces(model, raw_text, &ast.items, "", exemptions, out);
}

fn collect_imports_from_namespaces(
    model: &SemanticModel,
    raw_text: &str,
    items: &[ModuleItem],
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for item in items {
        if let ModuleItem::Statement(statement) = item {
            if let StmtKind::Decl(declaration) = &statement.kind {
                if let Declaration::Namespace(declaration) = declaration.as_ref() {
                    let namespace = joined_namespace(namespace, &declaration.name);
                    collect_imports_from_namespace_items(
                        model,
                        raw_text,
                        &declaration.items,
                        &namespace,
                        exemptions,
                        out,
                    );
                }
            }
        }
    }
}

fn collect_imports_from_namespace_items(
    model: &SemanticModel,
    raw_text: &str,
    items: &[NamespaceItem],
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for item in items {
        match item {
            NamespaceItem::Import(declaration) => {
                collect_import_declaration(model, raw_text, declaration, namespace, exemptions, out)
            }
            NamespaceItem::Statement(statement) => {
                if let StmtKind::Decl(declaration) = &statement.kind {
                    if let Declaration::Namespace(declaration) = declaration.as_ref() {
                        let child = joined_namespace(namespace, &declaration.name);
                        collect_imports_from_namespace_items(
                            model,
                            raw_text,
                            &declaration.items,
                            &child,
                            exemptions,
                            out,
                        );
                    }
                }
            }
            NamespaceItem::Export(_) => {}
        }
    }
}

fn collect_imports_from_module_items(
    model: &SemanticModel,
    raw_text: &str,
    items: &[ModuleItem],
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    for item in items {
        if let ModuleItem::Import(declaration) = item {
            collect_import_declaration(model, raw_text, declaration, namespace, exemptions, out);
        }
    }
}

pub(super) fn joined_namespace(prefix: &str, name: &tsp_syntax::ast::QualifiedName) -> String {
    let name = name
        .parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".");
    if prefix.is_empty() {
        name
    } else if name.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}.{name}")
    }
}

fn collect_import_declaration(
    model: &SemanticModel,
    raw_text: &str,
    declaration: &ImportDeclaration,
    namespace: &str,
    exemptions: &ExemptionInfo,
    out: &mut Vec<Candidate>,
) {
    let Some(clause) = &declaration.clause else {
        return;
    };
    let is_reexported = |name: &str| {
        exemptions
            .local_export_names
            .get(namespace)
            .is_some_and(|names| names.contains(name))
    };
    let mut add_binding = |span: Span| {
        let Some(name) = raw_text.get(span.start as usize..span.end as usize) else {
            return;
        };
        if name.is_empty() || is_reexported(name) {
            return;
        }
        let Some(symbol) = model.symbol_at_exact_span(span) else {
            return;
        };
        let Some(target) = raw_symbol_target(model, symbol) else {
            return;
        };
        out.push(Candidate {
            code: "unused-import",
            name: name.to_string(),
            name_span: span,
            message: format!("`{name}` is imported but never used"),
            full_span: declaration.span,
            symbol,
            target,
            group: None,
            self_filter: false,
        });
    };
    if let Some(default) = &clause.default {
        add_binding(default.span);
    }
    if let Some(namespace) = &clause.namespace {
        add_binding(namespace.span);
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            let local = specifier.alias.as_ref().unwrap_or(&specifier.name);
            add_binding(local.span);
        }
    }
}
