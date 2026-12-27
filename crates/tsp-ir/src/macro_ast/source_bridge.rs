//! Converts parsed declaration targets into the typed AST runtime.
//!
//! Parsed children that have no declaration-specific state remain
//! source-backed opaque nodes. Identifiers are always materialized because
//! callers can mutate them through a parent declaration's getter.

use std::cell::RefCell;
use std::rc::Rc;

use tsp_diagnostics::{SourceFile, Span};
use tsp_sema::ModuleId;
use tsp_syntax::ast::{self as syntax};

use super::core::{AstHandle, NodeState};
use super::nodes::annotation::AnnotationChild;
use super::nodes::class_member::ClassMemberChild;
use super::nodes::export_specifier::{ExportSpecifierChild, ExportSpecifierData};
use super::nodes::identifier::{identifier as identifier_node, IdentifierChild};
use super::nodes::import_specifier::{ImportSpecifierChild, ImportSpecifierData};
use super::nodes::interface_member::InterfaceMemberChild;
use super::nodes::parameter::ParameterChild;
use super::nodes::qualified_name::{NameChild, QualifiedNameData};
use super::nodes::statement::{BlockChild, StatementChild, TypeParameterChild};
use super::nodes::type_node::{ExpressionChild, TypeChild, TypeNodeData};
use super::{AstNode, AstNodeKind, RuntimeValue};

const BRIDGE: &str = "source bridge";

fn bridged(
    kind: AstNodeKind,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(AstNode::bridged_in_module(
        kind,
        source.slice(span).to_owned(),
        span,
        source,
        module,
    ))
}

fn bridged_handle(
    kind: AstNodeKind,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstHandle {
    Rc::new(RefCell::new(AstNode::bridged_in_module(
        kind,
        source.slice(span).to_owned(),
        span,
        source,
        module,
    )))
}

pub(in crate::macro_ast) fn identifier(
    value: &syntax::Ident,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> IdentifierChild {
    let mut node = identifier_node(value.name.clone());
    node.position = Some(super::nodes::source_position::SourcePositionData::new(
        value.span, source,
    ));
    node.source_module = module;
    IdentifierChild::from_handle(Rc::new(RefCell::new(node)))
}

pub(in crate::macro_ast) fn qualified_identifier(
    value: &syntax::QualifiedName,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> IdentifierChild {
    let mut node = identifier_node(
        value
            .parts
            .iter()
            .map(|part| part.name.as_str())
            .collect::<Vec<_>>()
            .join("."),
    );
    node.position = Some(super::nodes::source_position::SourcePositionData::new(
        value.span, source,
    ));
    node.source_module = module;
    IdentifierChild::from_handle(Rc::new(RefCell::new(node)))
}

fn qualified_name(
    value: &syntax::QualifiedName,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> NameChild {
    let Some(first) = value.parts.first() else {
        return NameChild::Identifier(identifier(
            &syntax::Ident {
                name: String::new(),
                span: value.span,
            },
            source,
            module,
        ));
    };
    if value.parts.len() == 1 {
        return NameChild::Identifier(identifier(first, source, module));
    }
    let start = first.span.start;
    let mut left = NameChild::Identifier(identifier(first, source, module));
    for (index, part) in value.parts.iter().enumerate().skip(1) {
        let right = identifier(part, source, module);
        let span = if index + 1 == value.parts.len() {
            value.span
        } else {
            Span::new(value.span.source, start, part.span.end)
        };
        let mut node = AstNode::bridged_in_module(
            AstNodeKind::QualifiedName,
            source.slice(span).to_owned(),
            span,
            source,
            module,
        );
        node.state = NodeState::QualifiedName(QualifiedNameData::new(left, right));
        left = NameChild::QualifiedName(Rc::new(RefCell::new(node)));
    }
    left
}

pub(in crate::macro_ast) fn annotations(
    values: &[syntax::Annotation],
    visible_from: usize,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<AnnotationChild> {
    values
        .iter()
        .filter(|annotation| annotation.span.start as usize >= visible_from)
        .map(|annotation| {
            let value = bridged(AstNodeKind::Annotation, annotation.span, source, module);
            AnnotationChild::parse(BRIDGE, &value).expect("parsed annotation")
        })
        .collect()
}

pub(in crate::macro_ast) fn parameters(
    values: &[syntax::Parameter],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ParameterChild> {
    values
        .iter()
        .map(|parameter| {
            let value = bridged(AstNodeKind::Parameter, parameter.span, source, module);
            ParameterChild::parse(BRIDGE, &value).expect("parsed parameter")
        })
        .collect()
}

pub(in crate::macro_ast) fn type_parameters(
    values: &[syntax::TypeParameter],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<TypeParameterChild> {
    values
        .iter()
        .map(|parameter| {
            let value = bridged(AstNodeKind::TypeParameter, parameter.span, source, module);
            TypeParameterChild::parse(BRIDGE, &value).expect("parsed type parameter")
        })
        .collect()
}

pub(in crate::macro_ast) fn type_node(
    value: &syntax::TypeNode,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> TypeChild {
    match &value.kind {
        syntax::TypeKind::Reference(reference) => type_reference(reference, source, module),
        _ => TypeChild::from_handle(
            BRIDGE,
            bridged_handle(AstNodeKind::TypeNode, value.span, source, module),
        )
        .expect("parsed type"),
    }
}

pub(in crate::macro_ast) fn type_reference(
    value: &syntax::TypeReference,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> TypeChild {
    let state = NodeState::TypeNode(TypeNodeData::Reference {
        target: qualified_name(&value.name, source, module),
        type_arguments: type_nodes(&value.type_args, source, module),
    });
    let node = data_node(
        AstNodeKind::TypeReference,
        state,
        source.slice(value.span).to_owned(),
        value.span,
        source,
        module,
    );
    TypeChild::from_handle(BRIDGE, Rc::new(RefCell::new(node))).expect("parsed type reference")
}

pub(in crate::macro_ast) fn type_nodes(
    values: &[syntax::TypeNode],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<TypeChild> {
    values
        .iter()
        .map(|value| type_node(value, source, module))
        .collect()
}

pub(in crate::macro_ast) fn expression(
    value: &syntax::Expr,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> ExpressionChild {
    let value = bridged(AstNodeKind::Expression, value.span, source, module);
    ExpressionChild::parse(BRIDGE, &value).expect("parsed expression")
}

pub(in crate::macro_ast) fn block(
    value: &syntax::BlockStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> BlockChild {
    let value = bridged(AstNodeKind::BlockStatement, value.span, source, module);
    BlockChild::parse(BRIDGE, &value).expect("parsed block")
}

pub(in crate::macro_ast) fn block_span(
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> BlockChild {
    let value = bridged(AstNodeKind::BlockStatement, span, source, module);
    BlockChild::parse(BRIDGE, &value).expect("parsed block")
}

pub(in crate::macro_ast) fn statements(
    values: &[syntax::Statement],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<StatementChild> {
    values
        .iter()
        .map(|statement| {
            let value = bridged(
                statement_kind(&statement.kind),
                statement.span,
                source,
                module,
            );
            StatementChild::parse(BRIDGE, &value).expect("parsed statement")
        })
        .collect()
}

pub(in crate::macro_ast) fn namespace_items(
    values: &[syntax::NamespaceItem],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<StatementChild> {
    values
        .iter()
        .map(|item| {
            let (kind, span) = match item {
                syntax::NamespaceItem::Import(declaration) => {
                    (AstNodeKind::ImportDeclaration, declaration.span)
                }
                syntax::NamespaceItem::Export(declaration) => {
                    (AstNodeKind::ExportDeclaration, declaration.span)
                }
                syntax::NamespaceItem::Statement(statement) => {
                    (statement_kind(&statement.kind), statement.span)
                }
            };
            let value = bridged(kind, span, source, module);
            StatementChild::parse(BRIDGE, &value).expect("parsed namespace item")
        })
        .collect()
}

pub(in crate::macro_ast) fn class_members(
    values: &[syntax::ClassMember],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ClassMemberChild> {
    values
        .iter()
        .map(|member| {
            let (kind, span) = match member {
                syntax::ClassMember::Field { span, .. } => {
                    (AstNodeKind::ClassFieldDeclaration, *span)
                }
                syntax::ClassMember::Method { span, .. } => {
                    (AstNodeKind::ClassMethodDeclaration, *span)
                }
                syntax::ClassMember::Getter { span, .. } => {
                    (AstNodeKind::ClassGetterDeclaration, *span)
                }
                syntax::ClassMember::Setter { span, .. } => {
                    (AstNodeKind::ClassSetterDeclaration, *span)
                }
                syntax::ClassMember::Constructor { span, .. } => {
                    (AstNodeKind::ClassConstructorDeclaration, *span)
                }
                syntax::ClassMember::StaticBlock { span, .. } => {
                    (AstNodeKind::StaticBlockDeclaration, *span)
                }
            };
            let value = bridged(kind, span, source, module);
            ClassMemberChild::parse(BRIDGE, &value).expect("parsed class member")
        })
        .collect()
}

pub(in crate::macro_ast) fn interface_members(
    values: &[syntax::InterfaceMember],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<InterfaceMemberChild> {
    values
        .iter()
        .map(|member| {
            let (kind, span) = match member {
                syntax::InterfaceMember::Field { span, .. } => {
                    (AstNodeKind::InterfaceFieldDeclaration, *span)
                }
                syntax::InterfaceMember::Method { span, .. } => {
                    (AstNodeKind::InterfaceMethodDeclaration, *span)
                }
                syntax::InterfaceMember::Getter { span, .. } => {
                    (AstNodeKind::InterfaceGetterDeclaration, *span)
                }
                syntax::InterfaceMember::Setter { span, .. } => {
                    (AstNodeKind::InterfaceSetterDeclaration, *span)
                }
                syntax::InterfaceMember::CallSignature { span, .. } => {
                    (AstNodeKind::InterfaceCallSignature, *span)
                }
                syntax::InterfaceMember::ConstructSignature { span, .. } => {
                    (AstNodeKind::InterfaceConstructSignature, *span)
                }
            };
            let value = bridged(kind, span, source, module);
            InterfaceMemberChild::parse(BRIDGE, &value).expect("parsed interface member")
        })
        .collect()
}

pub(in crate::macro_ast) fn import_specifiers(
    values: &[syntax::ImportSpecifier],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ImportSpecifierChild> {
    values
        .iter()
        .map(|specifier| {
            let node = data_node(
                AstNodeKind::ImportSpecifier,
                NodeState::ImportSpecifier(ImportSpecifierData::from_syntax(
                    specifier, source, module,
                )),
                source.slice(specifier.span).to_owned(),
                specifier.span,
                source,
                module,
            );
            ImportSpecifierChild::parse(BRIDGE, &RuntimeValue::ast(node))
                .expect("parsed import specifier")
        })
        .collect()
}

pub(in crate::macro_ast) fn export_specifiers(
    values: &[syntax::ExportSpecifier],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ExportSpecifierChild> {
    values
        .iter()
        .map(|specifier| {
            let node = data_node(
                AstNodeKind::ExportSpecifier,
                NodeState::ExportSpecifier(ExportSpecifierData::from_syntax(
                    specifier, source, module,
                )),
                source.slice(specifier.span).to_owned(),
                specifier.span,
                source,
                module,
            );
            ExportSpecifierChild::parse(BRIDGE, &RuntimeValue::ast(node))
                .expect("parsed export specifier")
        })
        .collect()
}

pub(in crate::macro_ast) fn initializer(
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Option<ExpressionChild> {
    let text = source.slice(span);
    let (_, value) = text.split_once('=')?;
    let value = value.trim_end_matches(',').trim_start().trim_end();
    if value.is_empty() {
        return None;
    }
    let after_equals = text.find('=')? + 1;
    let trailing = text[after_equals..].trim_start();
    let leading = text[after_equals..].len() - trailing.len();
    let start = (span.start as usize + after_equals + leading) as u32;
    let end = start + value.len() as u32;
    let expression_span = Span::new(span.source, start, end);
    let value = bridged(AstNodeKind::Expression, expression_span, source, module);
    Some(ExpressionChild::parse(BRIDGE, &value).expect("parsed initializer"))
}

fn statement_kind(kind: &syntax::StmtKind) -> AstNodeKind {
    match kind {
        syntax::StmtKind::Block(_) => AstNodeKind::BlockStatement,
        syntax::StmtKind::Variable(_) => AstNodeKind::VariableStatement,
        syntax::StmtKind::TypeAlias(_) => AstNodeKind::TypeStatement,
        syntax::StmtKind::If(_) => AstNodeKind::IfStatement,
        syntax::StmtKind::While(_) => AstNodeKind::WhileStatement,
        syntax::StmtKind::DoWhile(_) => AstNodeKind::DoWhileStatement,
        syntax::StmtKind::For(_) => AstNodeKind::ForStatement,
        syntax::StmtKind::ForIn(_) => AstNodeKind::ForInStatement,
        syntax::StmtKind::ForOf(_) => AstNodeKind::ForOfStatement,
        syntax::StmtKind::Return(_) => AstNodeKind::ReturnStatement,
        syntax::StmtKind::Break(_) => AstNodeKind::BreakStatement,
        syntax::StmtKind::Continue(_) => AstNodeKind::ContinueStatement,
        syntax::StmtKind::Try(_) => AstNodeKind::TryStatement,
        syntax::StmtKind::Expr { .. } => AstNodeKind::ExpressionStatement,
        syntax::StmtKind::Decl(declaration) => match declaration.as_ref() {
            syntax::Declaration::Class(_) => AstNodeKind::ClassDeclaration,
            syntax::Declaration::Interface(_) => AstNodeKind::InterfaceDeclaration,
            syntax::Declaration::Enum(_) => AstNodeKind::EnumDeclaration,
            syntax::Declaration::TypeBlock(_) => AstNodeKind::TypeDeclaration,
            syntax::Declaration::Function(_) => AstNodeKind::FunctionDeclaration,
            syntax::Declaration::Namespace(_) => AstNodeKind::NamespaceDeclaration,
            syntax::Declaration::Annotation(_) => AstNodeKind::AnnotationDeclaration,
            syntax::Declaration::Macro(_) => AstNodeKind::MacroDeclaration,
            syntax::Declaration::DeclareGlobal(_) => AstNodeKind::DeclareGlobalDeclaration,
        },
    }
}

pub(in crate::macro_ast) fn data_node(
    kind: AstNodeKind,
    state: NodeState,
    exact: String,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let mut node = AstNode::bridged_in_module(kind, exact.clone(), span, source, module);
    node.state = state;
    let canonical = node.canonical_render();
    node.preserve_source(exact, canonical);
    node
}

pub(crate) fn declaration(
    syntax: &syntax::Declaration,
    exact: String,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> Option<AstNode> {
    let state = match syntax {
        syntax::Declaration::Class(declaration) => NodeState::ClassDeclaration(
            super::nodes::class_declaration::ClassDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            )?,
        ),
        syntax::Declaration::Interface(declaration) => NodeState::InterfaceDeclaration(
            super::nodes::interface_declaration::InterfaceDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Enum(declaration) => NodeState::EnumDeclaration(
            super::nodes::enum_declaration::EnumDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::TypeBlock(declaration) => NodeState::TypeDeclaration(
            super::nodes::type_declaration::TypeDeclarationData::from_syntax(
                declaration,
                source,
                module,
            ),
        ),
        syntax::Declaration::Function(declaration) => {
            let mut node = AstNode::bridged_in_module(
                AstNodeKind::FunctionDeclaration,
                exact,
                span,
                source,
                module,
            );
            node.state = NodeState::FunctionDeclaration(
                super::nodes::function_declaration::FunctionDeclarationData::from_syntax(
                    declaration,
                    source,
                    module,
                    visible_from,
                ),
            );
            return Some(node);
        }
        syntax::Declaration::Namespace(declaration) => NodeState::NamespaceDeclaration(
            super::nodes::namespace_declaration::NamespaceDeclarationData::from_syntax(
                declaration,
                source,
                module,
            ),
        ),
        syntax::Declaration::Annotation(declaration) => NodeState::AnnotationDeclaration(
            super::nodes::annotation_declaration::AnnotationDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
        ),
        syntax::Declaration::Macro(declaration) => NodeState::MacroDeclaration(
            super::nodes::macro_declaration::MacroDeclarationData::from_syntax(
                declaration,
                source,
                module,
            ),
        ),
        syntax::Declaration::DeclareGlobal(declaration) => NodeState::DeclareGlobalDeclaration(
            super::nodes::declare_global_declaration::DeclareGlobalDeclarationData::from_syntax(
                declaration,
                source,
                module,
            ),
        ),
    };
    Some(data_node(
        node_state_kind(&state),
        state,
        exact,
        span,
        source,
        module,
    ))
}

pub(crate) fn import(
    syntax: &syntax::ImportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let state = NodeState::ImportDeclaration(
        super::nodes::import_declaration::ImportDeclarationData::from_syntax(
            syntax,
            source,
            module,
            visible_from,
        ),
    );
    data_node(
        AstNodeKind::ImportDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    )
}

pub(crate) fn export(
    syntax: &syntax::ExportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let state = NodeState::ExportDeclaration(
        super::nodes::export_declaration::ExportDeclarationData::from_syntax(
            syntax, source, module,
        ),
    );
    data_node(
        AstNodeKind::ExportDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    )
}

pub(crate) fn export_default(
    syntax: &syntax::ExportDefaultDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let state = NodeState::ExportDefaultDeclaration(
        super::nodes::export_default_declaration::ExportDefaultDeclarationData::from_syntax(
            syntax, source, module,
        ),
    );
    data_node(
        AstNodeKind::ExportDefaultDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    )
}

fn node_state_kind(state: &NodeState) -> AstNodeKind {
    match state {
        NodeState::ClassDeclaration(_) => AstNodeKind::ClassDeclaration,
        NodeState::InterfaceDeclaration(_) => AstNodeKind::InterfaceDeclaration,
        NodeState::EnumDeclaration(_) => AstNodeKind::EnumDeclaration,
        NodeState::TypeDeclaration(_) => AstNodeKind::TypeDeclaration,
        NodeState::FunctionDeclaration(_) => AstNodeKind::FunctionDeclaration,
        NodeState::NamespaceDeclaration(_) => AstNodeKind::NamespaceDeclaration,
        NodeState::AnnotationDeclaration(_) => AstNodeKind::AnnotationDeclaration,
        NodeState::MacroDeclaration(_) => AstNodeKind::MacroDeclaration,
        NodeState::DeclareGlobalDeclaration(_) => AstNodeKind::DeclareGlobalDeclaration,
        NodeState::ImportDeclaration(_) => AstNodeKind::ImportDeclaration,
        NodeState::ExportDeclaration(_) => AstNodeKind::ExportDeclaration,
        NodeState::ExportDefaultDeclaration(_) => AstNodeKind::ExportDefaultDeclaration,
        _ => unreachable!("declaration bridge state"),
    }
}
