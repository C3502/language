//! AST name helpers shared by declaration, member, and import emission.

use std::collections::HashSet;

use tsp_syntax::ast::{
    Annotation, BindingPattern, Declaration, ExportDeclaration, ExportKind, ExportModifier,
    ModuleItem, SourceFile,
};

use tsp_sema::SemanticModel;

/// Whether a declaration head spells out an explicit `@Inject(...)` contract.
pub(super) fn has_inject_annotation(model: &SemanticModel, annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| is_inject_annotation(model, annotation))
}

/// Whether a declaration head spells out an explicit `@Throws(...)` contract.
pub(super) fn has_throws_annotation(model: &SemanticModel, annotations: &[Annotation]) -> bool {
    annotations
        .iter()
        .any(|annotation| is_throws_annotation(model, annotation))
}

pub(super) fn is_throws_annotation(model: &SemanticModel, annotation: &Annotation) -> bool {
    model.is_std_macro_annotation(annotation, "Throws")
}

pub(super) fn is_inject_annotation(model: &SemanticModel, annotation: &Annotation) -> bool {
    model.is_std_macro_annotation(annotation, "Inject")
}

pub(super) fn declaration_is_exported(declaration: &Declaration) -> bool {
    match declaration {
        Declaration::Class(class) => class.export != ExportModifier::None,
        Declaration::Function(function) => function.export != ExportModifier::None,
        Declaration::Interface(interface) => interface.is_export,
        Declaration::Effect(effect) => effect.is_export,
        Declaration::Enum(enumeration) => enumeration.is_export,
        Declaration::TypeBlock(type_block) => type_block.is_export,
        Declaration::Namespace(namespace) => namespace.is_export,
        Declaration::Annotation(annotation) => annotation.is_export,
        Declaration::Macro(macro_declaration) => macro_declaration.is_export,
        Declaration::DeclareGlobal(_) => false,
    }
}

/// Supporting type declarations may be reachable from an exported signature
/// even when they are not exported themselves. They contain no runtime code,
/// so keeping them in the declaration file preserves a self-contained contract.
pub(super) fn is_supporting_type_declaration(declaration: &Declaration) -> bool {
    matches!(
        declaration,
        Declaration::Class(_)
            | Declaration::Interface(_)
            | Declaration::Effect(_)
            | Declaration::Enum(_)
            | Declaration::TypeBlock(_)
            | Declaration::Annotation(_)
    )
}

pub(super) fn declaration_name(declaration: &Declaration) -> Option<&str> {
    match declaration {
        Declaration::Class(class) => class.name.as_ref().map(|name| name.name.as_str()),
        Declaration::Function(function) => function.name.as_ref().map(|name| name.name.as_str()),
        Declaration::Interface(interface) => Some(interface.name.name.as_str()),
        Declaration::Effect(effect) => Some(effect.name.name.as_str()),
        Declaration::Enum(enumeration) => Some(enumeration.name.name.as_str()),
        Declaration::TypeBlock(type_block) => Some(type_block.name.name.as_str()),
        Declaration::Namespace(namespace) => {
            namespace.name.parts.first().map(|part| part.name.as_str())
        }
        Declaration::Annotation(annotation) => Some(annotation.name.name.as_str()),
        Declaration::Macro(macro_declaration) => Some(macro_declaration.name.name.as_str()),
        Declaration::DeclareGlobal(_) => None,
    }
}

pub(super) fn collect_local_export_names(ast: &SourceFile) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in &ast.items {
        match item {
            ModuleItem::Export(ExportDeclaration {
                kind: ExportKind::Named(specifiers, None),
                ..
            }) => {
                names.extend(
                    specifiers
                        .iter()
                        .map(|specifier| specifier.name.name.clone()),
                );
            }
            ModuleItem::ExportDefault(default) => {
                let expression = match &default.expr.kind {
                    tsp_syntax::ast::ExprKind::Paren(inner) => inner,
                    _ => &default.expr,
                };
                if let tsp_syntax::ast::ExprKind::Ident(ident) = &expression.kind {
                    names.insert(ident.name.clone());
                }
            }
            _ => {}
        }
    }
    names
}

pub(super) fn binding_names(pattern: &BindingPattern) -> Vec<&str> {
    match pattern {
        BindingPattern::Ident { name, .. } => vec![name.name.as_str()],
        BindingPattern::Array { elements, rest, .. } => {
            let mut names = Vec::new();
            for element in elements.iter().flatten() {
                names.extend(binding_names(element));
            }
            if let Some(rest) = rest {
                names.extend(binding_names(rest));
            }
            names
        }
    }
}
