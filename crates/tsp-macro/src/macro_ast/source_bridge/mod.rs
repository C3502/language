//! Converts parsed declaration targets into the typed AST runtime.
//!
//! Source-backed nodes retain their exact spelling and source position, but
//! their children are materialized into the same concrete runtime states as
//! nodes built through the factories. This keeps every operation declared by
//! the returned interface usable instead of trapping at an opaque boundary.

use std::cell::RefCell;
use std::rc::Rc;

use tsp_diagnostics::{SourceFile, Span};
use tsp_sema::ModuleId;
use tsp_syntax::ast::{self as syntax};

use super::core::NodeState;
use super::nodes::annotation::{AnnotationChild, AnnotationData};
use super::nodes::array_literal::ArrayLiteralData;
use super::nodes::arrow_function_expression::ArrowFunctionData;
use super::nodes::await_expression::AwaitExpressionData;
use super::nodes::class_member::{ClassMemberChild, ClassMemberData};
use super::nodes::effect_catch_pattern::EffectCatchChild;
use super::nodes::effect_declaration::EffectDeclarationData;
use super::nodes::effect_operation::EffectOperationChild;
use super::nodes::export_specifier::{ExportSpecifierChild, ExportSpecifierData};
use super::nodes::expression::{
    AssignmentOperatorValue, BinaryOperatorValue, ExpressionData, SourceBinaryOperator,
    UnaryOperatorValue, UpdateOperatorValue,
};
use super::nodes::generator_function_expression::GeneratorFunctionData;
use super::nodes::identifier::{identifier as identifier_node, IdentifierChild};
use super::nodes::import_expression::ImportExpressionData;
use super::nodes::import_specifier::{ImportSpecifierChild, ImportSpecifierData};
use super::nodes::interface_member::{InterfaceMemberChild, InterfaceMemberData};
use super::nodes::interpolation::{InterpolationChild, InterpolationData};
use super::nodes::keyword_type::KeywordTypeValue;
use super::nodes::literal::{LiteralChild, LiteralData};
use super::nodes::literal_type::LiteralTypeValue;
use super::nodes::match_arm::{MatchArmChild, MatchArmData};
use super::nodes::match_expression::MatchExpressionData;
use super::nodes::parameter::{AccessModifierValue, ParameterChild, ParameterData};
use super::nodes::pattern::{PatternChild, PatternData};
use super::nodes::qualified_name::{NameChild, QualifiedNameData};
use super::nodes::quote_expression::{QuoteData, QuotePartData};
use super::nodes::statement::{
    BindingChild, BlockChild, CatchChild, ExpressionOrBlockChild, ExpressionOrTypeChild,
    LoopBinding, StatementChild, StatementData, StatementOrExpressionChild, TypeParameterChild,
    VariableKindValue,
};
use super::nodes::template_literal::TemplateLiteralData;
use super::nodes::try_expression::TryExpressionData;
use super::nodes::tuple_element::{TupleElementChild, TupleElementData};
use super::nodes::type_match_arm::{TypeMatchArmChild, TypeMatchArmData};
use super::nodes::type_node::{ExpressionChild, SpecialLiteralTypeValue, TypeChild, TypeNodeData};
use super::nodes::type_parameter::TypeParameterData;
use super::nodes::yield_expression::YieldExpressionData;
use super::{AstNode, AstNodeKind, RuntimeValue};

const BRIDGE: &str = "source bridge";

pub(crate) fn statement_kind(kind: &syntax::StmtKind) -> AstNodeKind {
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
        syntax::StmtKind::Throw(_) => AstNodeKind::ThrowStatement,
        syntax::StmtKind::Expr { .. } => AstNodeKind::ExpressionStatement,
        syntax::StmtKind::Decl(_) => AstNodeKind::Declaration,
    }
}

pub(crate) fn declaration_kind(declaration: &syntax::Declaration) -> AstNodeKind {
    match declaration {
        syntax::Declaration::Class(_) => AstNodeKind::ClassDeclaration,
        syntax::Declaration::Interface(_) => AstNodeKind::InterfaceDeclaration,
        syntax::Declaration::Effect(_) => AstNodeKind::EffectDeclaration,
        syntax::Declaration::Enum(_) => AstNodeKind::EnumDeclaration,
        syntax::Declaration::TypeBlock(_) => AstNodeKind::TypeDeclaration,
        syntax::Declaration::Function(_) => AstNodeKind::FunctionDeclaration,
        syntax::Declaration::Namespace(_) => AstNodeKind::NamespaceDeclaration,
        syntax::Declaration::Annotation(_) => AstNodeKind::AnnotationDeclaration,
        syntax::Declaration::Macro(_) => AstNodeKind::MacroDeclaration,
        syntax::Declaration::DeclareGlobal(_) => AstNodeKind::DeclareGlobalDeclaration,
    }
}

pub(crate) fn class_member_kind(member: &syntax::ClassMember) -> Option<AstNodeKind> {
    Some(match member {
        syntax::ClassMember::Field { .. } => AstNodeKind::ClassFieldDeclaration,
        syntax::ClassMember::Method { .. } => AstNodeKind::ClassMethodDeclaration,
        syntax::ClassMember::Getter { .. } => AstNodeKind::ClassGetterDeclaration,
        syntax::ClassMember::Setter { .. } => AstNodeKind::ClassSetterDeclaration,
        syntax::ClassMember::Constructor { .. } => AstNodeKind::ClassConstructorDeclaration,
        syntax::ClassMember::StaticBlock { .. } => return None,
    })
}

pub(crate) fn interface_member_kind(member: &syntax::InterfaceMember) -> AstNodeKind {
    match member {
        syntax::InterfaceMember::Field { .. } => AstNodeKind::InterfaceFieldDeclaration,
        syntax::InterfaceMember::Method { .. } => AstNodeKind::InterfaceMethodDeclaration,
        syntax::InterfaceMember::Getter { .. } => AstNodeKind::InterfaceGetterDeclaration,
        syntax::InterfaceMember::Setter { .. } => AstNodeKind::InterfaceSetterDeclaration,
        syntax::InterfaceMember::CallSignature { .. } => AstNodeKind::InterfaceCallSignature,
        syntax::InterfaceMember::ConstructSignature { .. } => {
            AstNodeKind::InterfaceConstructSignature
        }
    }
}

/// Materializes every top-level module item into the typed macro AST runtime.
///
/// This is intentionally small and source-map based so integration tests can
/// exercise the same bridge used by macro expansion without constructing a
/// semantic model. `render_canonical_deep` on each returned node bypasses the
/// exact-source optimization recursively.
#[doc(hidden)]
pub fn bridge_module_items(file: &syntax::SourceFile, source: &SourceFile) -> Vec<AstNode> {
    file.items
        .iter()
        .map(|item| match item {
            syntax::ModuleItem::Import(declaration) => import(
                declaration,
                source.slice(declaration.span).to_owned(),
                source,
                None,
                0,
            ),
            syntax::ModuleItem::Export(declaration) => export(
                declaration,
                source.slice(declaration.span).to_owned(),
                source,
                None,
                0,
            ),
            syntax::ModuleItem::ExportDefault(declaration) => export_default(
                declaration,
                source.slice(declaration.span).to_owned(),
                source,
                None,
                0,
            ),
            syntax::ModuleItem::Statement(statement) => statement_target_node(
                statement,
                source.slice(statement.span).to_owned(),
                source,
                None,
                0,
            ),
        })
        .collect()
}

fn node_with_state(
    kind: AstNodeKind,
    state: NodeState,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    data_node(
        kind,
        state,
        source.slice(span).to_owned(),
        span,
        source,
        module,
    )
}

pub(in crate::macro_ast) fn identifier(
    value: &syntax::Ident,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> IdentifierChild {
    IdentifierChild::from_handle(Rc::new(RefCell::new(identifier_syntax_node(
        value, source, module,
    ))))
}

fn identifier_syntax_node(
    value: &syntax::Ident,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let mut node = identifier_node(value.name.clone());
    node.position = Some(super::nodes::source_position::SourcePositionData::new(
        value.span, source,
    ));
    node.source_module = module;
    node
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
        let node = data_node(
            AstNodeKind::QualifiedName,
            NodeState::QualifiedName(QualifiedNameData::new(left, right)),
            source.slice(span).to_owned(),
            span,
            source,
            module,
        );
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
        .map(|annotation| annotation_child(annotation_node(annotation, source, module)))
        .collect()
}

fn annotation_node(
    value: &syntax::Annotation,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let expression = expression_from_qualified_name(&value.name, source, module);
    let arguments = value.arguments.as_ref().map(|arguments| {
        arguments
            .iter()
            .filter_map(|argument| match argument {
                syntax::AnnotationArg::Expr(expression) => Some(expression_child(
                    expression_syntax_node(expression, source, module),
                )),
                syntax::AnnotationArg::Spread(expression) => {
                    let inner = expression_syntax_node(expression, source, module);
                    let span = Span::new(
                        expression.span.source,
                        expression.span.start.saturating_sub(3),
                        expression.span.end,
                    );
                    Some(expression_child(spread_node(span, inner, source, module)))
                }
                // Generic type arguments are only used by built-in effect and
                // capability macros; the macro-visible `arguments` list stays
                // an expression array for contract compatibility.
                syntax::AnnotationArg::Type(_) => None,
            })
            .collect()
    });
    node_with_state(
        AstNodeKind::Annotation,
        NodeState::Annotation(AnnotationData {
            expression,
            arguments,
        }),
        value.span,
        source,
        module,
    )
}

fn annotation_child(node: AstNode) -> AnnotationChild {
    AnnotationChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed annotation")
}

pub(in crate::macro_ast) fn parameters(
    values: &[syntax::Parameter],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<ParameterChild> {
    values
        .iter()
        .map(|parameter| parameter_child(parameter_node(parameter, source, module)))
        .collect()
}

fn parameter_node(
    value: &syntax::Parameter,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let annotations = value
        .annotations
        .iter()
        .map(|annotation| annotation_child(annotation_node(annotation, source, module)))
        .collect();
    let pattern = binding_child(binding_pattern_node(&value.pattern, source, module));
    node_with_state(
        AstNodeKind::Parameter,
        NodeState::Parameter(ParameterData {
            annotations,
            pattern,
            type_node: value
                .ty
                .as_ref()
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
            default_value: value.default.as_ref().map(|expression| {
                expression_child(expression_syntax_node(expression, source, module))
            }),
            access_modifier: value.access.map(access_modifier),
            is_optional: value.is_optional,
            is_rest: value.is_rest,
            is_readonly: value.is_readonly,
        }),
        value.span,
        source,
        module,
    )
}

fn parameter_child(node: AstNode) -> ParameterChild {
    ParameterChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed parameter")
}

pub(in crate::macro_ast) fn parameter_value(
    value: &syntax::Parameter,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(parameter_node(value, source, module))
}

fn access_modifier(value: syntax::AccessModifier) -> AccessModifierValue {
    match value {
        syntax::AccessModifier::Public => AccessModifierValue::Public,
        syntax::AccessModifier::Protected => AccessModifierValue::Protected,
        syntax::AccessModifier::Private => AccessModifierValue::Private,
    }
}

pub(in crate::macro_ast) fn type_parameters(
    values: &[syntax::TypeParameter],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<TypeParameterChild> {
    values
        .iter()
        .map(|parameter| type_parameter_child(type_parameter_node(parameter, source, module)))
        .collect()
}

fn type_parameter_node(
    value: &syntax::TypeParameter,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::TypeParameter,
        NodeState::TypeParameter(TypeParameterData {
            identifier: identifier(&value.name, source, module),
            constraint: value
                .constraint
                .as_ref()
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
            default_type: value
                .default
                .as_ref()
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
            is_effect_row: value.is_effect_row,
        }),
        value.span,
        source,
        module,
    )
}

fn type_parameter_child(node: AstNode) -> TypeParameterChild {
    TypeParameterChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed type parameter")
}

mod decl;
mod expr;
mod pattern;
mod stmt;
mod types;

use decl::*;
use expr::*;
use pattern::*;
use stmt::*;
use types::*;

pub(in crate::macro_ast) use types::{type_node, type_nodes, type_reference};

pub(crate) use decl::{
    class_member_target_node, declaration, export, export_default, import,
    interface_member_target_node,
};
pub(crate) use stmt::statement_target_node;

pub(in crate::macro_ast) use decl::{
    block, class_member_value, class_members, effect_operations, interface_member_value,
    interface_members, namespace_items, statement_value, statements, type_block_node,
};

pub(in crate::macro_ast) fn expression(
    value: &syntax::Expr,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> ExpressionChild {
    expression_child(expression_syntax_node(value, source, module))
}

fn expression_child(node: AstNode) -> ExpressionChild {
    ExpressionChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed expression")
}

fn argument_expression(
    value: &syntax::Argument,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> ExpressionChild {
    let expression = expression_syntax_node(&value.expr, source, module);
    if value.is_spread {
        expression_child(spread_node(value.span, expression, source, module))
    } else {
        expression_child(expression)
    }
}

fn spread_node(
    span: Span,
    expression: AstNode,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::SpreadExpression,
        NodeState::Expression(ExpressionData::Spread {
            expression: expression_child(expression),
        }),
        span,
        source,
        module,
    )
}

fn source_binary_node(
    operator: SourceBinaryOperator,
    left: ExpressionChild,
    right: ExpressionChild,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::BinaryExpression,
        NodeState::Expression(ExpressionData::SourceBinary {
            left,
            operator,
            right,
        }),
        span,
        source,
        module,
    )
}

fn literal_expression_node(
    value: &syntax::Literal,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let (kind, data) = match &value.kind {
        syntax::LiteralKind::Int(raw) => (
            AstNodeKind::IntLiteral,
            super::parse_int_literal(raw)
                .map_or_else(|| LiteralData::RawInt(raw.clone()), LiteralData::Int),
        ),
        syntax::LiteralKind::Float(raw) => (
            AstNodeKind::FloatLiteral,
            super::parse_float_literal(raw)
                .map_or_else(|| LiteralData::RawFloat(raw.clone()), LiteralData::Float),
        ),
        syntax::LiteralKind::String(raw) => (
            AstNodeKind::StringLiteral,
            LiteralData::String(tsp_syntax::decode_string_literal(raw)),
        ),
        syntax::LiteralKind::Boolean(value) => {
            (AstNodeKind::BooleanLiteral, LiteralData::Boolean(*value))
        }
        syntax::LiteralKind::RegExp { pattern, flags } => (
            AstNodeKind::RegExpLiteral,
            LiteralData::RegExp {
                pattern: pattern.clone(),
                flags: flags.clone(),
            },
        ),
        syntax::LiteralKind::Null => (AstNodeKind::NullLiteral, LiteralData::Null),
        syntax::LiteralKind::Undefined => (AstNodeKind::UndefinedLiteral, LiteralData::Undefined),
    };
    let exact = source.slice(value.span).to_owned();
    let mut node = node_with_state(kind, NodeState::Literal(data), value.span, source, module);
    node.set_literal_source(exact.clone());
    node.preserve_source(exact, node.canonical_render());
    node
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

pub(in crate::macro_ast) use stmt::{
    export_specifiers, import_specifiers, initializer, statement_node,
};

pub(super) fn assignment_operator(value: syntax::AssignOp) -> AssignmentOperatorValue {
    match value {
        syntax::AssignOp::Assign => AssignmentOperatorValue::Assign,
        syntax::AssignOp::AddAssign => AssignmentOperatorValue::AddAssign,
        syntax::AssignOp::SubtractAssign => AssignmentOperatorValue::SubtractAssign,
        syntax::AssignOp::MultiplyAssign => AssignmentOperatorValue::MultiplyAssign,
        syntax::AssignOp::DivideAssign => AssignmentOperatorValue::DivideAssign,
        syntax::AssignOp::RemainderAssign => AssignmentOperatorValue::RemainderAssign,
        syntax::AssignOp::ExponentAssign => AssignmentOperatorValue::ExponentiateAssign,
        syntax::AssignOp::ShiftLeftAssign => AssignmentOperatorValue::ShiftLeftAssign,
        syntax::AssignOp::ShiftRightAssign => AssignmentOperatorValue::ShiftRightAssign,
        syntax::AssignOp::ShiftRightUnsignedAssign => {
            AssignmentOperatorValue::UnsignedShiftRightAssign
        }
        syntax::AssignOp::BitwiseAndAssign => AssignmentOperatorValue::BitwiseAndAssign,
        syntax::AssignOp::BitwiseOrAssign => AssignmentOperatorValue::BitwiseOrAssign,
        syntax::AssignOp::BitwiseXorAssign => AssignmentOperatorValue::BitwiseXorAssign,
        syntax::AssignOp::LogicalAndAssign => AssignmentOperatorValue::LogicalAndAssign,
        syntax::AssignOp::LogicalOrAssign => AssignmentOperatorValue::LogicalOrAssign,
        syntax::AssignOp::NullishAssign => AssignmentOperatorValue::NullishAssign,
    }
}
