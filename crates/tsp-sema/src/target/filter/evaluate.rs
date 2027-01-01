//! Conditional annotation evaluation and built-in alias collection.

use std::collections::HashSet;

use tsp_diagnostics::{Diagnostic, DiagnosticBag};
use tsp_syntax::ast::{
    Annotation, BindingPattern, Declaration, Expr, ExprKind, ImportDeclaration, LiteralKind,
    ModuleItem, NamespaceItem, SourceFile, Statement, StmtKind,
};

use super::{ArchitectureTarget, ConditionSet, EvaluationPhase, PlatformTarget};

use super::{AliasMap, Dimension};

pub(super) fn collect_aliases(ast: &SourceFile) -> AliasMap {
    let mut aliases = AliasMap::default();
    // Local declarations take precedence over imported built-in names:
    // built-ins are matched by declaration identity, so a same-named user
    // `function Platform` or `enum PlatformTarget` must never be mistaken for
    // the standard library conditional macros.
    for item in &ast.items {
        if let ModuleItem::Statement(statement) = item {
            collect_shadowed_names(statement, &mut aliases.shadowed);
        }
    }
    for item in &ast.items {
        match item {
            ModuleItem::Import(declaration) => record_import_aliases(declaration, &mut aliases),
            ModuleItem::Statement(statement) => collect_statement_aliases(statement, &mut aliases),
            _ => {}
        }
    }
    aliases
}

pub(super) fn collect_shadowed_names(statement: &Statement, shadowed: &mut HashSet<String>) {
    match &statement.kind {
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            Declaration::Class(class) => {
                if let Some(name) = &class.name {
                    shadowed.insert(name.name.clone());
                }
            }
            Declaration::Interface(interface) => {
                shadowed.insert(interface.name.name.clone());
            }
            Declaration::Enum(enum_decl) => {
                shadowed.insert(enum_decl.name.name.clone());
            }
            Declaration::Effect(effect_decl) => {
                shadowed.insert(effect_decl.name.name.clone());
            }
            Declaration::TypeBlock(type_decl) => {
                shadowed.insert(type_decl.name.name.clone());
            }
            Declaration::Function(function) => {
                if let Some(name) = &function.name {
                    shadowed.insert(name.name.clone());
                }
            }
            Declaration::Namespace(namespace) => {
                if let Some(first) = namespace.name.parts.first() {
                    shadowed.insert(first.name.clone());
                }
            }
            Declaration::Annotation(annotation) => {
                shadowed.insert(annotation.name.name.clone());
            }
            Declaration::Macro(macro_decl) => {
                shadowed.insert(macro_decl.name.name.clone());
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    collect_shadowed_names(statement, shadowed);
                }
            }
        },
        StmtKind::TypeAlias(alias) => {
            shadowed.insert(alias.name.name.clone());
        }
        StmtKind::Variable(variable) => collect_shadowed_binding(&variable.pattern, shadowed),
        _ => {}
    }
}

pub(super) fn collect_shadowed_binding(pattern: &BindingPattern, shadowed: &mut HashSet<String>) {
    match pattern {
        BindingPattern::Ident { name, .. } => {
            shadowed.insert(name.name.clone());
        }
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                collect_shadowed_binding(element, shadowed);
            }
            if let Some(rest) = rest {
                collect_shadowed_binding(rest, shadowed);
            }
        }
    }
}

pub(super) fn collect_statement_aliases(statement: &Statement, aliases: &mut AliasMap) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    match declaration.as_ref() {
        Declaration::Namespace(namespace) => {
            for item in &namespace.items {
                match item {
                    NamespaceItem::Import(declaration) => {
                        record_import_aliases(declaration, aliases)
                    }
                    NamespaceItem::Statement(statement) => {
                        collect_statement_aliases(statement, aliases)
                    }
                    NamespaceItem::Export(_) => {}
                }
            }
        }
        Declaration::DeclareGlobal(global) => {
            for statement in &global.statements {
                collect_statement_aliases(statement, aliases);
            }
        }
        _ => {}
    }
}

pub(super) fn record_import_aliases(declaration: &ImportDeclaration, aliases: &mut AliasMap) {
    if crate::module_graph::specifier_text(&declaration.source) != "std" {
        // Imports from user modules are ordinary local bindings; they must not
        // be mistaken for the standard library conditional macros.
        record_non_std_import_shadowed(declaration, &mut aliases.shadowed);
        return;
    }
    let Some(clause) = &declaration.clause else {
        return;
    };
    if let Some(namespace) = &clause.namespace {
        if !aliases.shadowed.contains(&namespace.name) {
            aliases
                .namespace
                .get_or_insert_with(|| namespace.name.clone());
        }
    }
    let Some(named) = &clause.named else {
        return;
    };
    for specifier in named {
        let local = specifier
            .alias
            .as_ref()
            .map_or_else(|| specifier.name.name.clone(), |alias| alias.name.clone());
        if aliases.shadowed.contains(&local) {
            continue;
        }
        match specifier.name.name.as_str() {
            "Platform" => {
                aliases.macros.insert(local, Dimension::Platform);
            }
            "Architecture" => {
                aliases.macros.insert(local, Dimension::Architecture);
            }
            "Evaluation" => {
                aliases.macros.insert(local, Dimension::Evaluation);
            }
            "PlatformTarget" => {
                aliases.enums.insert(local, Dimension::Platform);
            }
            "ArchitectureTarget" => {
                aliases.enums.insert(local, Dimension::Architecture);
            }
            "EvaluationTarget" => {
                aliases.enums.insert(local, Dimension::Evaluation);
            }
            _ => {}
        }
    }
}

pub(super) fn record_non_std_import_shadowed(
    declaration: &ImportDeclaration,
    shadowed: &mut HashSet<String>,
) {
    let Some(clause) = &declaration.clause else {
        return;
    };
    if let Some(default) = &clause.default {
        shadowed.insert(default.name.clone());
    }
    if let Some(namespace) = &clause.namespace {
        shadowed.insert(namespace.name.clone());
    }
    if let Some(named) = &clause.named {
        for specifier in named {
            let local = specifier
                .alias
                .as_ref()
                .map_or_else(|| specifier.name.name.clone(), |alias| alias.name.clone());
            shadowed.insert(local);
        }
    }
}

pub(super) fn annotation_dimension(
    annotation: &Annotation,
    aliases: &AliasMap,
) -> Option<Dimension> {
    match annotation.name.parts.as_slice() {
        [single] if !aliases.shadowed.contains(&single.name) => {
            aliases.macros.get(&single.name).copied()
        }
        [first, second]
            if !aliases.shadowed.contains(&first.name)
                && aliases.namespace.as_deref() == Some(first.name.as_str()) =>
        {
            dimension_from_macro_name(&second.name)
        }
        _ => None,
    }
}

pub(super) fn dimension_from_macro_name(name: &str) -> Option<Dimension> {
    match name {
        "Platform" => Some(Dimension::Platform),
        "Architecture" => Some(Dimension::Architecture),
        "Evaluation" => Some(Dimension::Evaluation),
        _ => None,
    }
}

pub(super) fn dimension_name(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Platform => "Platform",
        Dimension::Architecture => "Architecture",
        Dimension::Evaluation => "Evaluation",
    }
}

pub(super) fn enum_name(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Platform => "PlatformTarget",
        Dimension::Architecture => "ArchitectureTarget",
        Dimension::Evaluation => "EvaluationTarget",
    }
}

pub(super) fn evaluate_annotations(
    annotations: &[Annotation],
    aliases: &AliasMap,
    all_phases: bool,
    diagnostics: &mut DiagnosticBag,
) -> (ConditionSet, bool) {
    let mut platforms: Option<u32> = None;
    let mut architectures: Option<u32> = None;
    let mut evaluations: Option<u32> = None;
    let mut conditional = false;

    for annotation in annotations {
        let Some(dimension) = annotation_dimension(annotation, aliases) else {
            continue;
        };
        conditional = true;
        let macro_name = dimension_name(dimension);
        let Some(arguments) = annotation
            .arguments
            .as_ref()
            .filter(|arguments| !arguments.is_empty())
        else {
            diagnostics.push(
                Diagnostic::error(format!("`@{macro_name}` requires at least one argument"))
                    .with_code("E1002")
                    .with_primary(annotation.span, "missing conditional target"),
            );
            continue;
        };
        let mut mask = 0u32;
        for argument in arguments {
            let bit = if argument.is_spread() {
                None
            } else {
                argument
                    .as_expr()
                    .and_then(|expr| argument_value_bit(expr, dimension, aliases))
            };
            match bit {
                Some(bit) => mask |= bit,
                None => diagnostics.push(
                    Diagnostic::error(format!(
                        "unrecognized argument to `@{macro_name}`: expected a member of `{}`",
                        enum_name(dimension)
                    ))
                    .with_code("E1002")
                    .with_primary(argument.span(), "not a valid conditional target"),
                ),
            }
        }
        if mask == 0 {
            // Invalid arguments never constrain the condition: silently
            // treating them as an empty mask would prune the declaration with
            // no further explanation. The E1002 diagnostics above already make
            // the error explicit.
            continue;
        }
        match dimension {
            Dimension::Platform => {
                platforms = Some(platforms.unwrap_or(0) | mask);
            }
            Dimension::Architecture => {
                architectures = Some(architectures.unwrap_or(0) | mask);
            }
            Dimension::Evaluation => {
                evaluations = Some(evaluations.unwrap_or(0) | mask);
            }
        }
    }

    let default_evaluation = if all_phases {
        3
    } else {
        ConditionSet::EVALUATION_RUNTIME
    };
    let condition = ConditionSet {
        platforms: platforms.unwrap_or(ConditionSet::PLATFORM_ALL),
        architectures: architectures.unwrap_or(ConditionSet::ARCHITECTURE_ALL),
        evaluations: evaluations.unwrap_or(default_evaluation),
    };
    (condition, conditional)
}

pub(super) fn argument_value_bit(
    expr: &Expr,
    dimension: Dimension,
    aliases: &AliasMap,
) -> Option<u32> {
    let expr = strip_parens(expr);
    if let ExprKind::Literal(literal) = &expr.kind {
        let LiteralKind::String(raw) = &literal.kind else {
            return None;
        };
        let text = raw
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
            .or_else(|| {
                raw.strip_prefix('\'')
                    .and_then(|text| text.strip_suffix('\''))
            })
            .unwrap_or(raw);
        return member_bit(dimension, text);
    }

    let path = expr_path(expr)?;
    if path.is_empty() {
        return None;
    }
    if path.len() == 1 {
        if aliases.shadowed.contains(path[0]) {
            return None;
        }
        return member_bit(dimension, path[0]);
    }
    let qualifier = path[path.len() - 2];
    let qualifier_matches = !aliases.shadowed.contains(qualifier)
        && (aliases
            .enums
            .get(qualifier)
            .is_some_and(|enum_dimension| *enum_dimension == dimension)
            || canonical_enum_matches(dimension, qualifier));
    if !qualifier_matches {
        return None;
    }
    member_bit(dimension, path[path.len() - 1])
}

pub(super) fn strip_parens(mut expr: &Expr) -> &Expr {
    while let ExprKind::Paren(inner) = &expr.kind {
        expr = inner;
    }
    expr
}

pub(super) fn expr_path(expr: &Expr) -> Option<Vec<&str>> {
    match &expr.kind {
        ExprKind::Ident(identifier) => Some(vec![identifier.name.as_str()]),
        ExprKind::Member {
            object, property, ..
        } => {
            let mut path = expr_path(object)?;
            path.push(property.name.as_str());
            Some(path)
        }
        _ => None,
    }
}

pub(super) fn canonical_enum_matches(dimension: Dimension, qualifier: &str) -> bool {
    match dimension {
        Dimension::Platform => qualifier == "PlatformTarget",
        Dimension::Architecture => qualifier == "ArchitectureTarget",
        Dimension::Evaluation => qualifier == "EvaluationTarget",
    }
}

pub(super) fn member_bit(dimension: Dimension, name: &str) -> Option<u32> {
    match dimension {
        Dimension::Platform => PlatformTarget::parse(name).map(|value| 1 << (value as u32)),
        Dimension::Architecture => ArchitectureTarget::parse(name).map(|value| 1 << (value as u32)),
        Dimension::Evaluation => EvaluationPhase::parse(name).map(|value| match value {
            EvaluationPhase::CompileTime => 1,
            EvaluationPhase::Runtime => 2,
        }),
    }
}
