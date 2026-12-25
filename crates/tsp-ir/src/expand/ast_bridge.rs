//! AST node <-> [`RuntimeValue`] bridging and macro result rendering.
//!
//! Input: parsed/analyzed syntax nodes, the consumed annotation, and macro
//! return values from the unified evaluator.
//! Output: `std/ast`-shaped runtime objects carrying source text metadata and
//! replacement source fragments rendered under TSP's four macro conventions.

use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{
    Annotation, BindingPattern, ClassDeclaration, ClassMember, Declaration, EnumDeclaration,
    ExportModifier, FunctionDeclaration, Ident, InterfaceDeclaration, Statement, StmtKind,
};

use crate::RuntimeValue;

/// One annotatable AST target and the annotations attached to it.
pub(crate) struct TargetNode<'a> {
    pub annotations: &'a [Annotation],
    pub kind: &'static str,
    pub name: Option<&'a Ident>,
    pub is_export: bool,
    pub is_async: bool,
    pub is_static: bool,
    pub span: Span,
}

/// Summarizes a statement (declaration, variable statement, or other
/// statement) as a macro target.
pub(crate) fn statement_target(statement: &Statement) -> TargetNode<'_> {
    match &statement.kind {
        StmtKind::Decl(declaration) => declaration_target(declaration),
        StmtKind::Variable(variable) => {
            let name = match &variable.pattern {
                BindingPattern::Ident { name, .. } => Some(name),
                BindingPattern::Array { .. } => None,
            };
            TargetNode {
                annotations: &statement.annotations,
                kind: "VariableDeclaration",
                name,
                is_export: variable.is_export,
                is_async: variable.is_await,
                is_static: false,
                span: statement.span,
            }
        }
        _ => TargetNode {
            annotations: &statement.annotations,
            kind: statement_kind_name(&statement.kind),
            name: None,
            is_export: false,
            is_async: false,
            is_static: false,
            span: statement.span,
        },
    }
}

/// Summarizes a class member as a macro target, if it can carry annotations.
pub(crate) fn class_member_target(member: &ClassMember) -> Option<TargetNode<'_>> {
    match member {
        ClassMember::Field {
            annotations,
            is_static,
            name,
            span,
            ..
        } => Some(TargetNode {
            annotations,
            kind: "FieldDeclaration",
            name: Some(name),
            is_export: false,
            is_async: false,
            is_static: *is_static,
            span: *span,
        }),
        ClassMember::Method {
            annotations,
            is_static,
            is_async,
            name,
            span,
            ..
        } => Some(TargetNode {
            annotations,
            kind: "MethodDeclaration",
            name: Some(name),
            is_export: false,
            is_async: *is_async,
            is_static: *is_static,
            span: *span,
        }),
        ClassMember::Getter {
            annotations,
            is_static,
            name,
            span,
            ..
        } => Some(TargetNode {
            annotations,
            kind: "GetterDeclaration",
            name: Some(name),
            is_export: false,
            is_async: false,
            is_static: *is_static,
            span: *span,
        }),
        ClassMember::Setter {
            annotations,
            is_static,
            name,
            span,
            ..
        } => Some(TargetNode {
            annotations,
            kind: "SetterDeclaration",
            name: Some(name),
            is_export: false,
            is_async: false,
            is_static: *is_static,
            span: *span,
        }),
        ClassMember::Constructor {
            annotations, span, ..
        } => Some(TargetNode {
            annotations,
            kind: "ConstructorDeclaration",
            name: None,
            is_export: false,
            is_async: false,
            is_static: false,
            span: *span,
        }),
        ClassMember::StaticBlock { .. } => None,
    }
}

fn declaration_target(declaration: &Declaration) -> TargetNode<'_> {
    match declaration {
        Declaration::Function(FunctionDeclaration {
            annotations,
            export,
            is_async,
            name,
            span,
            ..
        }) => TargetNode {
            annotations,
            kind: "FunctionDeclaration",
            name: name.as_ref(),
            is_export: *export != ExportModifier::None,
            is_async: *is_async,
            is_static: false,
            span: *span,
        },
        Declaration::Class(ClassDeclaration {
            annotations,
            export,
            name,
            span,
            ..
        }) => TargetNode {
            annotations,
            kind: "ClassDeclaration",
            name: name.as_ref(),
            is_export: *export != ExportModifier::None,
            is_async: false,
            is_static: false,
            span: *span,
        },
        Declaration::Interface(InterfaceDeclaration {
            annotations,
            is_export,
            name,
            span,
            ..
        }) => TargetNode {
            annotations,
            kind: "InterfaceDeclaration",
            name: Some(name),
            is_export: *is_export,
            is_async: false,
            is_static: false,
            span: *span,
        },
        Declaration::Enum(EnumDeclaration {
            annotations,
            is_export,
            name,
            span,
            ..
        }) => TargetNode {
            annotations,
            kind: "EnumDeclaration",
            name: Some(name),
            is_export: *is_export,
            is_async: false,
            is_static: false,
            span: *span,
        },
        Declaration::TypeBlock(declaration) => TargetNode {
            annotations: &declaration.annotations,
            kind: "TypeDeclaration",
            name: Some(&declaration.name),
            is_export: declaration.is_export,
            is_async: false,
            is_static: false,
            span: declaration.span,
        },
        Declaration::Namespace(declaration) => TargetNode {
            annotations: &declaration.annotations,
            kind: "NamespaceDeclaration",
            name: None,
            is_export: declaration.is_export,
            is_async: false,
            is_static: false,
            span: declaration.span,
        },
        Declaration::Annotation(declaration) => TargetNode {
            annotations: &declaration.annotations,
            kind: "AnnotationDeclaration",
            name: Some(&declaration.name),
            is_export: declaration.is_export,
            is_async: false,
            is_static: false,
            span: declaration.span,
        },
        Declaration::Macro(declaration) => TargetNode {
            annotations: &declaration.annotations,
            kind: "MacroDeclaration",
            name: Some(&declaration.name),
            is_export: declaration.is_export,
            is_async: declaration.is_async,
            is_static: false,
            span: declaration.span,
        },
        Declaration::DeclareGlobal(declaration) => TargetNode {
            annotations: &[],
            kind: "DeclareGlobalDeclaration",
            name: None,
            is_export: false,
            is_async: false,
            is_static: false,
            span: declaration.span,
        },
    }
}

fn statement_kind_name(kind: &StmtKind) -> &'static str {
    match kind {
        StmtKind::Block(_) => "BlockStatement",
        StmtKind::Variable(_) => "VariableDeclaration",
        StmtKind::TypeAlias(_) => "TypeAliasDeclaration",
        StmtKind::If(_) => "IfStatement",
        StmtKind::While(_) => "WhileStatement",
        StmtKind::DoWhile(_) => "DoWhileStatement",
        StmtKind::For(_) => "ForStatement",
        StmtKind::ForIn(_) => "ForInStatement",
        StmtKind::ForOf(_) => "ForOfStatement",
        StmtKind::Return(_) => "ReturnStatement",
        StmtKind::Break(_) => "BreakStatement",
        StmtKind::Continue(_) => "ContinueStatement",
        StmtKind::Try(_) => "TryStatement",
        StmtKind::Expr { .. } => "ExpressionStatement",
        StmtKind::Decl(_) => "Declaration",
    }
}

/// Builds the bridged runtime value for one annotated AST target.
///
/// `text_start` is the byte offset immediately after the consumed annotation,
/// and `text_end` is the end of the rewritten source range.
pub(crate) fn build_target_value(
    source_id: SourceId,
    source_text: &str,
    target: &TargetNode<'_>,
    text_start: u32,
    text_end: u32,
) -> RuntimeValue {
    let start = (text_start as usize).min(source_text.len());
    let end = (text_end as usize).min(source_text.len()).max(start);
    let text = source_text.get(start..end).unwrap_or("").to_string();

    let value = RuntimeValue::object(None);
    value.set_field(
        "__tsp_ast_kind",
        RuntimeValue::String(target.kind.to_string()),
    );
    value.set_field("kind", RuntimeValue::String(target.kind.to_string()));
    value.set_field("text", RuntimeValue::String(text));
    value.set_field("__span_source", RuntimeValue::Int(i64::from(source_id.0)));
    value.set_field(
        "__span_start",
        RuntimeValue::Int(i64::from(target.span.start)),
    );
    value.set_field("__span_end", RuntimeValue::Int(i64::from(target.span.end)));
    value.set_field("isExport", RuntimeValue::Bool(target.is_export));
    value.set_field("isAsync", RuntimeValue::Bool(target.is_async));
    value.set_field("isStatic", RuntimeValue::Bool(target.is_static));

    if let Some(name) = target.name {
        let rel_start = name.span.start.saturating_sub(text_start);
        let rel_end = name.span.end.saturating_sub(text_start).max(rel_start);
        value.set_field("name", identifier_value(&name.name));
        value.set_field("__orig_name", RuntimeValue::String(name.name.clone()));
        value.set_field("__name_rel_start", RuntimeValue::Int(i64::from(rel_start)));
        value.set_field("__name_rel_end", RuntimeValue::Int(i64::from(rel_end)));
    }
    value
}

/// Creates a standard `std/ast` `Identifier` runtime object.
pub(crate) fn identifier_value(text: &str) -> RuntimeValue {
    let value = RuntimeValue::object(None);
    value.set_field("__builtin", RuntimeValue::String("Identifier".to_string()));
    value.set_field(
        "__builtin_module",
        RuntimeValue::String("std/ast".to_string()),
    );
    value.set_field(
        "__tsp_ast_kind",
        RuntimeValue::String("Identifier".to_string()),
    );
    value.set_field("text", RuntimeValue::String(text.to_string()));
    value.set_field("name", RuntimeValue::String(text.to_string()));
    value
}

/// Renders a macro return value according to TSP's four return conventions.
pub fn render_macro_result(
    target_val: &RuntimeValue,
    result: &RuntimeValue,
) -> Result<String, String> {
    match result {
        RuntimeValue::Undefined => Ok(render_ast_value(target_val)),
        RuntimeValue::String(text) => Ok(text.clone()),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            if items.is_empty() {
                return Ok(String::new());
            }
            Ok(items
                .iter()
                .map(render_ast_value)
                .collect::<Vec<_>>()
                .join("\n"))
        }
        RuntimeValue::Object(_) => Ok(render_ast_value(result)),
        other => Err(format!(
            "macro returned unsupported {} value",
            other.type_name()
        )),
    }
}

/// Renders one bridged AST node (or plain string) as source text.
pub(crate) fn render_ast_value(value: &RuntimeValue) -> String {
    if value
        .get_field("__tsp_quote_spread")
        .is_some_and(|flag| flag.is_truthy())
    {
        let inner = value.get_field("value").unwrap_or(RuntimeValue::Undefined);
        return match inner {
            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => items
                .iter()
                .map(render_ast_value)
                .collect::<Vec<_>>()
                .join("\n"),
            other => render_ast_value(&other),
        };
    }
    match value {
        RuntimeValue::String(text) => text.clone(),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => items
            .iter()
            .map(render_ast_value)
            .collect::<Vec<_>>()
            .join("\n"),
        _ => match value.get_field("text") {
            Some(RuntimeValue::String(text)) => apply_name_mutation(value, &text),
            Some(other) => other.stringify(),
            None => value.stringify(),
        },
    }
}

fn apply_name_mutation(value: &RuntimeValue, text: &str) -> String {
    let Some(RuntimeValue::String(original)) = value.get_field("__orig_name") else {
        return text.to_string();
    };
    let (Some(RuntimeValue::Int(rel_start)), Some(RuntimeValue::Int(rel_end))) = (
        value.get_field("__name_rel_start"),
        value.get_field("__name_rel_end"),
    ) else {
        return text.to_string();
    };
    let current = mutated_identifier_name(value.get_field("name"), &original);
    if current == original {
        return text.to_string();
    }
    let (Ok(start), Ok(end)) = (usize::try_from(rel_start), usize::try_from(rel_end)) else {
        return text.to_string();
    };
    if start > end
        || end > text.len()
        || !text.is_char_boundary(start)
        || !text.is_char_boundary(end)
    {
        return text.to_string();
    }
    let mut rendered = String::with_capacity(text.len() - (end - start) + current.len());
    rendered.push_str(&text[..start]);
    rendered.push_str(&current);
    rendered.push_str(&text[end..]);
    rendered
}

fn mutated_identifier_name(name: Option<RuntimeValue>, original: &str) -> String {
    let Some(value) = name else {
        return original.to_string();
    };
    let text = match value.get_field("text") {
        Some(RuntimeValue::String(text)) => Some(text),
        _ => None,
    };
    let field_name = match value.get_field("name") {
        Some(RuntimeValue::String(name)) => Some(name),
        _ => None,
    };
    match (text, field_name) {
        (Some(text), Some(name)) => {
            if text == original && name != original {
                name
            } else {
                text
            }
        }
        (Some(text), None) => text,
        (None, Some(name)) => name,
        (None, None) => match value {
            RuntimeValue::String(text) => text,
            other => other.stringify(),
        },
    }
}
