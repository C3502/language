//! AST node <-> [`RuntimeValue`] bridging and macro result rendering.
//!
//! Input: parsed/analyzed syntax nodes, the consumed annotation, and macro
//! return values from the unified evaluator.
//! Output: `std/ast`-shaped runtime objects carrying source text metadata and
//! replacement source fragments rendered under TSP's four macro conventions.

use tsp_diagnostics::{SourceId, Span};
use tsp_syntax::ast::{
    Annotation, BindingPattern, ClassDeclaration, ClassMember, Declaration, EnumDeclaration,
    ExportDeclaration, ExportDefaultDeclaration, ExportKind, ExportModifier, FunctionDeclaration,
    Ident, ImportDeclaration, InterfaceDeclaration, InterfaceMember, Statement, StmtKind,
};

use crate::eval::value::{AstMeta, InternalState, RenderedOrigin};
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
    /// Bridged child nodes (interface members, import/export specifiers).
    pub children: Vec<TargetNode<'a>>,
    /// Module specifier for import/export declarations.
    pub source: Option<&'a str>,
    pub is_type_only: bool,
}

impl<'a> TargetNode<'a> {
    fn new(
        annotations: &'a [Annotation],
        kind: &'static str,
        name: Option<&'a Ident>,
        is_export: bool,
        is_async: bool,
        is_static: bool,
        span: Span,
    ) -> Self {
        Self {
            annotations,
            kind,
            name,
            is_export,
            is_async,
            is_static,
            span,
            children: Vec::new(),
            source: None,
            is_type_only: false,
        }
    }

    fn with_children(mut self, children: Vec<TargetNode<'a>>) -> Self {
        self.children = children;
        self
    }

    fn with_source(mut self, source: Option<&'a str>, is_type_only: bool) -> Self {
        self.source = source;
        self.is_type_only = is_type_only;
        self
    }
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
            TargetNode::new(
                &statement.annotations,
                "VariableDeclaration",
                name,
                variable.is_export,
                variable.is_await,
                false,
                statement.span,
            )
        }
        _ => TargetNode::new(
            &statement.annotations,
            statement_kind_name(&statement.kind),
            None,
            false,
            false,
            false,
            statement.span,
        ),
    }
}

/// Summarizes an import declaration as a macro target.
pub(crate) fn import_target(declaration: &ImportDeclaration) -> TargetNode<'_> {
    let specifiers = declaration
        .clause
        .as_ref()
        .and_then(|clause| clause.named.as_ref())
        .map(|specifiers| {
            specifiers
                .iter()
                .map(|specifier| {
                    let name = specifier.alias.as_ref().unwrap_or(&specifier.name);
                    TargetNode::new(
                        &[],
                        "ImportSpecifier",
                        Some(name),
                        false,
                        false,
                        false,
                        specifier.span,
                    )
                    .with_source(None, specifier.is_type_only)
                })
                .collect()
        })
        .unwrap_or_default();
    TargetNode::new(
        &declaration.annotations,
        "ImportDeclaration",
        None,
        false,
        false,
        false,
        declaration.span,
    )
    .with_children(specifiers)
    .with_source(Some(declaration.source.as_str()), declaration.is_type_only)
}

/// Summarizes an export declaration as a macro target.
pub(crate) fn export_target(declaration: &ExportDeclaration) -> TargetNode<'_> {
    let (source, specifiers) = match &declaration.kind {
        ExportKind::Named(specifiers, source) => (
            source.as_deref(),
            specifiers
                .iter()
                .map(|specifier| {
                    let name = specifier.alias.as_ref().unwrap_or(&specifier.name);
                    TargetNode::new(
                        &[],
                        "ExportSpecifier",
                        Some(name),
                        false,
                        false,
                        false,
                        specifier.span,
                    )
                    .with_source(None, specifier.is_type_only)
                })
                .collect(),
        ),
        ExportKind::All(_, source) => (Some(source.as_str()), Vec::new()),
    };
    TargetNode::new(
        &declaration.annotations,
        "ExportDeclaration",
        None,
        true,
        false,
        false,
        declaration.span,
    )
    .with_children(specifiers)
    .with_source(source, declaration.is_type_only)
}

/// Summarizes a default-export declaration as a macro target.
pub(crate) fn export_default_target(declaration: &ExportDefaultDeclaration) -> TargetNode<'_> {
    TargetNode::new(
        &declaration.annotations,
        "ExportDefaultDeclaration",
        None,
        true,
        false,
        false,
        declaration.span,
    )
    .with_source(None, declaration.is_type_only)
}

/// Summarizes an interface member as a macro target.
pub(crate) fn interface_member_target(member: &InterfaceMember) -> TargetNode<'_> {
    match member {
        InterfaceMember::Field {
            annotations,
            name,
            span,
            ..
        } => TargetNode::new(
            annotations,
            "InterfaceFieldDeclaration",
            Some(name),
            false,
            false,
            false,
            *span,
        ),
        InterfaceMember::Method {
            annotations,
            name,
            span,
            ..
        } => TargetNode::new(
            annotations,
            "InterfaceMethodDeclaration",
            Some(name),
            false,
            false,
            false,
            *span,
        ),
        InterfaceMember::Getter {
            annotations,
            name,
            span,
            ..
        } => TargetNode::new(
            annotations,
            "InterfaceGetterDeclaration",
            Some(name),
            false,
            false,
            false,
            *span,
        ),
        InterfaceMember::Setter {
            annotations,
            name,
            span,
            ..
        } => TargetNode::new(
            annotations,
            "InterfaceSetterDeclaration",
            Some(name),
            false,
            false,
            false,
            *span,
        ),
        InterfaceMember::CallSignature {
            annotations, span, ..
        } => TargetNode::new(
            annotations,
            "InterfaceCallSignature",
            None,
            false,
            false,
            false,
            *span,
        ),
        InterfaceMember::ConstructSignature {
            annotations, span, ..
        } => TargetNode::new(
            annotations,
            "InterfaceConstructSignature",
            None,
            false,
            false,
            false,
            *span,
        ),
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
        } => Some(TargetNode::new(
            annotations,
            "FieldDeclaration",
            Some(name),
            false,
            false,
            *is_static,
            *span,
        )),
        ClassMember::Method {
            annotations,
            is_static,
            is_async,
            name,
            span,
            ..
        } => Some(TargetNode::new(
            annotations,
            "MethodDeclaration",
            Some(name),
            false,
            *is_async,
            *is_static,
            *span,
        )),
        ClassMember::Getter {
            annotations,
            is_static,
            name,
            span,
            ..
        } => Some(TargetNode::new(
            annotations,
            "GetterDeclaration",
            Some(name),
            false,
            false,
            *is_static,
            *span,
        )),
        ClassMember::Setter {
            annotations,
            is_static,
            name,
            span,
            ..
        } => Some(TargetNode::new(
            annotations,
            "SetterDeclaration",
            Some(name),
            false,
            false,
            *is_static,
            *span,
        )),
        ClassMember::Constructor {
            annotations, span, ..
        } => Some(TargetNode::new(
            annotations,
            "ConstructorDeclaration",
            None,
            false,
            false,
            false,
            *span,
        )),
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
        }) => TargetNode::new(
            annotations,
            "FunctionDeclaration",
            name.as_ref(),
            *export != ExportModifier::None,
            *is_async,
            false,
            *span,
        ),
        Declaration::Class(ClassDeclaration {
            annotations,
            export,
            name,
            span,
            ..
        }) => TargetNode::new(
            annotations,
            "ClassDeclaration",
            name.as_ref(),
            *export != ExportModifier::None,
            false,
            false,
            *span,
        ),
        Declaration::Interface(InterfaceDeclaration {
            annotations,
            is_export,
            name,
            members,
            span,
            ..
        }) => TargetNode::new(
            annotations,
            "InterfaceDeclaration",
            Some(name),
            *is_export,
            false,
            false,
            *span,
        )
        .with_children(members.iter().map(interface_member_target).collect()),
        Declaration::Enum(EnumDeclaration {
            annotations,
            is_export,
            name,
            span,
            ..
        }) => TargetNode::new(
            annotations,
            "EnumDeclaration",
            Some(name),
            *is_export,
            false,
            false,
            *span,
        ),
        Declaration::TypeBlock(declaration) => TargetNode::new(
            &declaration.annotations,
            "TypeDeclaration",
            Some(&declaration.name),
            declaration.is_export,
            false,
            false,
            declaration.span,
        ),
        Declaration::Namespace(declaration) => TargetNode::new(
            &declaration.annotations,
            "NamespaceDeclaration",
            None,
            declaration.is_export,
            false,
            false,
            declaration.span,
        ),
        Declaration::Annotation(declaration) => TargetNode::new(
            &declaration.annotations,
            "AnnotationDeclaration",
            Some(&declaration.name),
            declaration.is_export,
            false,
            false,
            declaration.span,
        ),
        Declaration::Macro(declaration) => TargetNode::new(
            &declaration.annotations,
            "MacroDeclaration",
            Some(&declaration.name),
            declaration.is_export,
            declaration.is_async,
            false,
            declaration.span,
        ),
        Declaration::DeclareGlobal(declaration) => TargetNode::new(
            &[],
            "DeclareGlobalDeclaration",
            None,
            false,
            false,
            false,
            declaration.span,
        ),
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

    let value = RuntimeValue::with_internal(
        None,
        InternalState::Ast(AstMeta {
            kind: target.kind.to_string(),
            span_source: Some(source_id.0),
            span_start: Some(target.span.start),
            span_end: Some(target.span.end),
            ..AstMeta::default()
        }),
    );
    value.set_field("kind", RuntimeValue::String(target.kind.to_string()));
    value.set_field("text", RuntimeValue::String(text));
    value.set_field("isExport", RuntimeValue::Bool(target.is_export));
    value.set_field("isAsync", RuntimeValue::Bool(target.is_async));
    value.set_field("isStatic", RuntimeValue::Bool(target.is_static));
    value.set_field("isTypeOnly", RuntimeValue::Bool(target.is_type_only));
    if let Some(source) = target.source {
        value.set_field("from", RuntimeValue::String(source.to_string()));
    }
    if !target.children.is_empty() {
        let children: Vec<RuntimeValue> = target
            .children
            .iter()
            .map(|child| {
                build_target_value(
                    source_id,
                    source_text,
                    child,
                    child.span.start,
                    child.span.end,
                )
            })
            .collect();
        let children = RuntimeValue::array(children);
        value.set_field("children", children.clone());
        let field = match target.kind {
            "InterfaceDeclaration" => "members",
            "ImportDeclaration" | "ExportDeclaration" => "specifiers",
            _ => "children",
        };
        if field != "children" {
            value.set_field(field, children);
        }
    }

    if let Some(name) = target.name {
        let rel_start = name.span.start.saturating_sub(text_start);
        let rel_end = name.span.end.saturating_sub(text_start).max(rel_start);
        value.set_field("name", identifier_value(&name.name));
        if let RuntimeValue::Object(handle) = &value {
            if let InternalState::Ast(meta) = &mut handle.borrow_mut().internal {
                meta.original_name = Some(name.name.clone());
                meta.name_rel_start = Some(rel_start);
                meta.name_rel_end = Some(rel_end);
            }
        }
    }
    value
}

/// Creates a standard `std/ast` `Identifier` runtime object.
pub(crate) fn identifier_value(text: &str) -> RuntimeValue {
    let value = RuntimeValue::builtin_with_ast(
        "std/ast",
        "Identifier",
        Some(AstMeta {
            kind: "Identifier".to_string(),
            ..AstMeta::default()
        }),
    );
    value.set_field("text", RuntimeValue::String(text.to_string()));
    value.set_field("name", RuntimeValue::String(text.to_string()));
    value
}

/// Source text plus byte ranges that can be traced to authored quotes.
#[derive(Debug, Default)]
pub(crate) struct RenderedText {
    pub text: String,
    pub origins: Vec<RenderedOrigin>,
}

impl From<String> for RenderedText {
    fn from(text: String) -> Self {
        Self {
            text,
            origins: Vec::new(),
        }
    }
}

impl RenderedText {
    fn join(values: &[RuntimeValue]) -> Self {
        let mut joined = Self::default();
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                joined.text.push('\n');
            }
            let offset = joined.text.len() as u32;
            let rendered = render_ast_value(value);
            joined.text.push_str(&rendered.text);
            joined
                .origins
                .extend(rendered.origins.into_iter().map(|mut origin| {
                    origin.offset += offset;
                    origin
                }));
        }
        joined
    }
}

/// Rendered macro output plus the multi-node fact needed for macro pipelines.
pub(crate) struct RenderedMacroResult {
    pub rendered: RenderedText,
    pub multi_node: bool,
}

/// Renders a macro return value according to TSP's four return conventions.
pub fn render_macro_result(
    target_val: &RuntimeValue,
    result: &RuntimeValue,
) -> Result<String, String> {
    render_macro_result_info(target_val, result).map(|result| result.rendered.text)
}

pub(crate) fn render_macro_result_info(
    target_val: &RuntimeValue,
    result: &RuntimeValue,
) -> Result<RenderedMacroResult, String> {
    let (rendered, multi_node) = match result {
        RuntimeValue::Undefined => (render_ast_value(target_val), false),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            let items = items.borrow();
            (RenderedText::join(&items), items.len() > 1)
        }
        RuntimeValue::String(_) | RuntimeValue::Object(_) => (render_ast_value(result), false),
        other => {
            return Err(format!(
                "macro returned unsupported {} value",
                other.type_name()
            ))
        }
    };
    Ok(RenderedMacroResult {
        rendered,
        multi_node,
    })
}

fn render_ast_value(value: &RuntimeValue) -> RenderedText {
    if matches!(value.internal_state(), Some(InternalState::QuoteSpread)) {
        let inner = value.get_field("value").unwrap_or(RuntimeValue::Undefined);
        return render_ast_value(&inner);
    }
    match value {
        RuntimeValue::String(text) => text.clone().into(),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            RenderedText::join(&items.borrow())
        }
        _ => match value.get_field("text") {
            Some(RuntimeValue::String(text)) => {
                let rendered = apply_name_mutation(value, &text);
                let origins = if rendered == text {
                    value
                        .ast_meta()
                        .map_or_else(Vec::new, |meta| meta.rendered_origins)
                } else {
                    Vec::new()
                };
                RenderedText {
                    text: rendered,
                    origins,
                }
            }
            Some(other) => other.stringify().into(),
            None => value.stringify().into(),
        },
    }
}

fn apply_name_mutation(value: &RuntimeValue, text: &str) -> String {
    let Some(meta) = value.ast_meta() else {
        return text.to_string();
    };
    let Some(original) = meta.original_name.as_deref() else {
        return text.to_string();
    };
    let (Some(rel_start), Some(rel_end)) = (meta.name_rel_start, meta.name_rel_end) else {
        return text.to_string();
    };
    let current = mutated_identifier_name(value.get_field("name"), original);
    if current == original {
        return text.to_string();
    }
    let (start, end) = (rel_start as usize, rel_end as usize);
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
