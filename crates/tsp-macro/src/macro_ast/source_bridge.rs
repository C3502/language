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
        syntax::StmtKind::Expr { .. } => AstNodeKind::ExpressionStatement,
        syntax::StmtKind::Decl(_) => AstNodeKind::Declaration,
    }
}

pub(crate) fn declaration_kind(declaration: &syntax::Declaration) -> AstNodeKind {
    match declaration {
        syntax::Declaration::Class(_) => AstNodeKind::ClassDeclaration,
        syntax::Declaration::Interface(_) => AstNodeKind::InterfaceDeclaration,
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
            .map(|argument| argument_expression(argument, source, module))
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
        }),
        value.span,
        source,
        module,
    )
}

fn type_parameter_child(node: AstNode) -> TypeParameterChild {
    TypeParameterChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed type parameter")
}

pub(in crate::macro_ast) fn type_node(
    value: &syntax::TypeNode,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> TypeChild {
    type_child(type_syntax_node(value, source, module))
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

fn type_reference_node(
    value: &syntax::TypeReference,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::TypeReference,
        NodeState::TypeNode(TypeNodeData::Reference {
            target: qualified_name(&value.name, source, module),
            type_arguments: value
                .type_args
                .iter()
                .map(|ty| type_child(type_syntax_node(ty, source, module)))
                .collect(),
        }),
        value.span,
        source,
        module,
    )
}

fn type_syntax_node(
    value: &syntax::TypeNode,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    match &value.kind {
        syntax::TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => node_with_state(
            AstNodeKind::ConditionalType,
            NodeState::TypeNode(TypeNodeData::Conditional {
                check_type: type_child(type_syntax_node(check, source, module)),
                extends_type: type_child(type_syntax_node(extends, source, module)),
                then_type: type_child(type_syntax_node(true_type, source, module)),
                else_type: type_child(type_syntax_node(false_type, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::Union(types) => node_with_state(
            AstNodeKind::UnionType,
            NodeState::TypeNode(TypeNodeData::Union {
                types: types
                    .iter()
                    .map(|ty| type_child(type_syntax_node(ty, source, module)))
                    .collect(),
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::Intersection(types) => node_with_state(
            AstNodeKind::IntersectionType,
            NodeState::TypeNode(TypeNodeData::Intersection {
                types: types
                    .iter()
                    .map(|ty| type_child(type_syntax_node(ty, source, module)))
                    .collect(),
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::Readonly(inner) => match &inner.kind {
            syntax::TypeKind::Array(element) => node_with_state(
                AstNodeKind::ArrayType,
                NodeState::TypeNode(TypeNodeData::Array {
                    element_type: type_child(type_syntax_node(element, source, module)),
                    is_readonly: true,
                }),
                value.span,
                source,
                module,
            ),
            syntax::TypeKind::Tuple(elements) => node_with_state(
                AstNodeKind::TupleType,
                NodeState::TypeNode(TypeNodeData::Tuple {
                    elements: elements
                        .iter()
                        .map(|element| {
                            tuple_element_child(tuple_element_node(element, source, module))
                        })
                        .collect(),
                    is_readonly: true,
                }),
                value.span,
                source,
                module,
            ),
            // The parser currently accepts `readonly` only on arrays and
            // tuples. Every other variant remains named explicitly below so a
            // future parser expansion cannot silently become an opaque raw
            // node.
            syntax::TypeKind::Conditional {
                check: _,
                extends: _,
                true_type: _,
                false_type: _,
            } => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Union(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Intersection(_) => {
                readonly_type_node(inner, value.span, source, module)
            }
            syntax::TypeKind::Readonly(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::IndexedAccess {
                object: _,
                index: _,
            } => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Reference(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Literal(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Keyword(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::TypeQuery(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Infer {
                name: _,
                constraint: _,
            } => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Match(_) => readonly_type_node(inner, value.span, source, module),
            syntax::TypeKind::Paren(_) => readonly_type_node(inner, value.span, source, module),
        },
        syntax::TypeKind::Array(element) => node_with_state(
            AstNodeKind::ArrayType,
            NodeState::TypeNode(TypeNodeData::Array {
                element_type: type_child(type_syntax_node(element, source, module)),
                is_readonly: false,
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::IndexedAccess { object, index } => node_with_state(
            AstNodeKind::IndexedAccessType,
            NodeState::TypeNode(TypeNodeData::IndexedAccess {
                object_type: type_child(type_syntax_node(object, source, module)),
                index_type: type_child(type_syntax_node(index, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::Reference(reference) => type_reference_node(reference, source, module),
        syntax::TypeKind::Tuple(elements) => node_with_state(
            AstNodeKind::TupleType,
            NodeState::TypeNode(TypeNodeData::Tuple {
                elements: elements
                    .iter()
                    .map(|element| tuple_element_child(tuple_element_node(element, source, module)))
                    .collect(),
                is_readonly: false,
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::Literal(literal) => {
            literal_type_node(literal, value.span, source, module)
        }
        syntax::TypeKind::Keyword(keyword) => node_with_state(
            AstNodeKind::KeywordType,
            NodeState::TypeNode(TypeNodeData::Keyword(match keyword {
                syntax::KeywordType::Unknown => KeywordTypeValue::unknown(),
                syntax::KeywordType::Never => KeywordTypeValue(1),
                syntax::KeywordType::Void => KeywordTypeValue(2),
                syntax::KeywordType::This => KeywordTypeValue(3),
            })),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::TypeQuery(query) => {
            let expression = match query {
                syntax::TypeQuery::QualifiedName(name) => {
                    expression_from_qualified_name(name, source, module)
                }
                syntax::TypeQuery::Import(from) => expression_child(node_with_state(
                    AstNodeKind::ImportExpression,
                    NodeState::Expression(ExpressionData::Import(ImportExpressionData {
                        from: tsp_syntax::decode_string_literal(from),
                    })),
                    value.span,
                    source,
                    module,
                )),
            };
            node_with_state(
                AstNodeKind::TypeQuery,
                NodeState::TypeNode(TypeNodeData::Query { expression }),
                value.span,
                source,
                module,
            )
        }
        syntax::TypeKind::Infer { name, constraint } => node_with_state(
            AstNodeKind::InferType,
            NodeState::TypeNode(TypeNodeData::Infer {
                identifier: identifier(name, source, module),
                constraint: constraint
                    .as_ref()
                    .map(|ty| type_child(type_syntax_node(ty, source, module))),
            }),
            value.span,
            source,
            module,
        ),
        syntax::TypeKind::Match(match_type) => type_match_node(match_type, source, module),
        syntax::TypeKind::Paren(inner) => node_with_state(
            AstNodeKind::ParenthesizedType,
            NodeState::TypeNode(TypeNodeData::Parenthesized {
                type_node: type_child(type_syntax_node(inner, source, module)),
            }),
            value.span,
            source,
            module,
        ),
    }
}

fn readonly_type_node(
    inner: &syntax::TypeNode,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::TypeNode,
        NodeState::TypeNode(TypeNodeData::Readonly {
            type_node: type_child(type_syntax_node(inner, source, module)),
        }),
        span,
        source,
        module,
    )
}

fn literal_type_node(
    value: &syntax::LiteralType,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let literal = match value {
        syntax::LiteralType::Int {
            negative,
            raw,
            span: _,
        } => super::parse_signed_int_literal(raw, *negative).map_or_else(
            || {
                let raw = if *negative {
                    format!("-{raw}")
                } else {
                    raw.clone()
                };
                LiteralTypeValue::RawInt(raw)
            },
            LiteralTypeValue::Int,
        ),
        syntax::LiteralType::Float {
            negative,
            raw,
            span: _,
        } => {
            let raw = if *negative {
                format!("-{raw}")
            } else {
                raw.clone()
            };
            super::parse_float_literal(&raw).map_or(
                LiteralTypeValue::RawFloat(raw.clone()),
                LiteralTypeValue::Float,
            )
        }
        syntax::LiteralType::String { raw, span: _ } => {
            LiteralTypeValue::String(tsp_syntax::decode_string_literal(raw))
        }
        syntax::LiteralType::Boolean { value, span: _ } => LiteralTypeValue::Boolean(*value),
        syntax::LiteralType::Null(_) => {
            return node_with_state(
                AstNodeKind::TypeNode,
                NodeState::TypeNode(TypeNodeData::SpecialLiteral(SpecialLiteralTypeValue::Null)),
                span,
                source,
                module,
            );
        }
        syntax::LiteralType::Undefined(_) => {
            return node_with_state(
                AstNodeKind::TypeNode,
                NodeState::TypeNode(TypeNodeData::SpecialLiteral(
                    SpecialLiteralTypeValue::Undefined,
                )),
                span,
                source,
                module,
            );
        }
    };
    let mut node = node_with_state(
        AstNodeKind::LiteralType,
        NodeState::TypeNode(TypeNodeData::Literal(literal)),
        span,
        source,
        module,
    );
    node.set_literal_source(source.slice(span).to_owned());
    node.preserve_source(source.slice(span).to_owned(), node.canonical_render());
    node
}

fn type_match_node(
    value: &syntax::TypeMatch,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let arms = value
        .arms
        .iter()
        .map(|arm| type_match_arm_node(arm, source, module))
        .collect();
    node_with_state(
        AstNodeKind::TypeMatch,
        NodeState::TypeNode(TypeNodeData::Match {
            subject: type_child(type_syntax_node(&value.scrutinee, source, module)),
            arms,
        }),
        value.span,
        source,
        module,
    )
}

fn type_match_arm_node(
    value: &syntax::TypeMatchArm,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> TypeMatchArmChild {
    let pattern = match &value.pattern {
        syntax::TypeMatchPattern::Type(ty) => type_child(type_syntax_node(ty, source, module)),
        syntax::TypeMatchPattern::Wildcard(span) => type_child(node_with_state(
            AstNodeKind::TypeNode,
            NodeState::TypeNode(TypeNodeData::Wildcard),
            *span,
            source,
            module,
        )),
    };
    let body = match &value.body {
        syntax::TypeMatchArmBody::Type(ty) => {
            type_child(type_syntax_node(ty, source, module)).value()
        }
        syntax::TypeMatchArmBody::Block(block) => {
            let block = type_match_block_node(block, source, module);
            RuntimeValue::ast(block)
        }
    };
    TypeMatchArmChild::parse(
        BRIDGE,
        &RuntimeValue::ast(node_with_state(
            AstNodeKind::TypeMatchArm,
            NodeState::TypeMatchArm(
                TypeMatchArmData::from_parts(pattern, body, None)
                    .expect("parsed type match arm body"),
            ),
            value.span,
            source,
            module,
        )),
    )
    .expect("typed type match arm")
}

fn type_match_block_node(
    value: &syntax::TypeMatchBlock,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let mut statements = value
        .items
        .iter()
        .map(|item| match item {
            syntax::TypeMatchBlockItem::TypeAlias(statement) => {
                statement_child(type_alias_statement_node(statement, source, module))
            }
            syntax::TypeMatchBlockItem::Return(statement) => {
                statement_child(return_statement_node(statement, source, module))
            }
            syntax::TypeMatchBlockItem::Match(match_type) => statement_child(node_with_state(
                AstNodeKind::Statement,
                NodeState::Statement(StatementData::TypeMatch {
                    type_match: type_child(type_match_node(match_type, source, module)),
                }),
                match_type.span,
                source,
                module,
            )),
            syntax::TypeMatchBlockItem::Yield { ty, span } => statement_child(node_with_state(
                AstNodeKind::Statement,
                NodeState::Statement(StatementData::TypeYield {
                    type_node: type_child(type_syntax_node(ty, source, module)),
                }),
                *span,
                source,
                module,
            )),
        })
        .collect::<Vec<_>>();
    if let Some(tail) = &value.tail {
        statements.push(statement_child(node_with_state(
            AstNodeKind::Statement,
            NodeState::Statement(StatementData::TypeTail {
                type_node: type_child(type_syntax_node(tail, source, module)),
            }),
            tail.span,
            source,
            module,
        )));
    }
    node_with_state(
        AstNodeKind::BlockStatement,
        NodeState::Statement(StatementData::Block { statements }),
        value.span,
        source,
        module,
    )
}

fn type_child(node: AstNode) -> TypeChild {
    TypeChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed type node")
}

pub(in crate::macro_ast) fn type_nodes(
    values: &[syntax::TypeNode],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<TypeChild> {
    values
        .iter()
        .map(|value| type_child(type_syntax_node(value, source, module)))
        .collect()
}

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

fn expression_from_qualified_name(
    value: &syntax::QualifiedName,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> ExpressionChild {
    expression_child(qualified_expression_node(value, source, module))
}

fn qualified_expression_node(
    value: &syntax::QualifiedName,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let Some(first) = value.parts.first() else {
        return identifier_syntax_node(
            &syntax::Ident {
                name: String::new(),
                span: value.span,
            },
            source,
            module,
        );
    };
    let start = first.span.start;
    let mut current = identifier_syntax_node(first, source, module);
    for (index, part) in value.parts.iter().enumerate().skip(1) {
        let span = if index + 1 == value.parts.len() {
            value.span
        } else {
            Span::new(value.span.source, start, part.span.end)
        };
        current = node_with_state(
            AstNodeKind::MemberExpression,
            NodeState::Expression(ExpressionData::Member {
                object: expression_child(current),
                identifier: identifier(part, source, module),
                is_optional: false,
            }),
            span,
            source,
            module,
        );
    }
    current
}

fn expression_syntax_node(
    value: &syntax::Expr,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let span = value.span;
    match &value.kind {
        syntax::ExprKind::Literal(literal) => literal_expression_node(literal, source, module),
        syntax::ExprKind::Ident(name) => identifier_syntax_node(name, source, module),
        syntax::ExprKind::This => node_with_state(
            AstNodeKind::ThisExpression,
            NodeState::Expression(ExpressionData::This),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Super => node_with_state(
            AstNodeKind::SuperExpression,
            NodeState::Expression(ExpressionData::Super),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Paren(inner) => node_with_state(
            AstNodeKind::ParenthesizedExpression,
            NodeState::Expression(ExpressionData::Parenthesized {
                expression: expression_child(expression_syntax_node(inner, source, module)),
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Array(elements) => node_with_state(
            AstNodeKind::ArrayLiteral,
            NodeState::Expression(ExpressionData::ArrayLiteral(ArrayLiteralData {
                elements: elements
                    .iter()
                    .map(|element| {
                        element.as_ref().map(|element| {
                            let expression = expression_syntax_node(&element.expr, source, module);
                            expression_child(if element.is_spread {
                                spread_node(element.span, expression, source, module)
                            } else {
                                expression
                            })
                        })
                    })
                    .collect(),
            })),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Template(template) => template_node(template, value.span, source, module),
        syntax::ExprKind::Unary { op, operand } => node_with_state(
            AstNodeKind::UnaryExpression,
            NodeState::Expression(ExpressionData::Unary {
                operator: match op {
                    syntax::UnaryOp::Plus => UnaryOperatorValue::Positive,
                    syntax::UnaryOp::Minus => UnaryOperatorValue::Negation,
                    syntax::UnaryOp::Not => UnaryOperatorValue::LogicalNot,
                    syntax::UnaryOp::BitwiseNot => UnaryOperatorValue::BitwiseNot,
                },
                expression: expression_child(expression_syntax_node(operand, source, module)),
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Update {
            op,
            prefix,
            operand,
        } => node_with_state(
            AstNodeKind::UpdateExpression,
            NodeState::Expression(ExpressionData::Update {
                operator: match op {
                    syntax::UpdateOp::Increment => UpdateOperatorValue::Increment,
                    syntax::UpdateOp::Decrement => UpdateOperatorValue::Decrement,
                },
                expression: expression_child(expression_syntax_node(operand, source, module)),
                is_prefix: *prefix,
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Binary { op, left, right } => {
            let left = expression_child(expression_syntax_node(left, source, module));
            let right = expression_child(expression_syntax_node(right, source, module));
            match op {
                syntax::BinaryOp::Equal => node_with_state(
                    AstNodeKind::BinaryExpression,
                    NodeState::Expression(ExpressionData::Binary {
                        left,
                        operator: BinaryOperatorValue::Equal,
                        right,
                        is_strict: false,
                    }),
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::NotEqual => node_with_state(
                    AstNodeKind::BinaryExpression,
                    NodeState::Expression(ExpressionData::Binary {
                        left,
                        operator: BinaryOperatorValue::NotEqual,
                        right,
                        is_strict: false,
                    }),
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::StrictEqual => node_with_state(
                    AstNodeKind::BinaryExpression,
                    NodeState::Expression(ExpressionData::Binary {
                        left,
                        operator: BinaryOperatorValue::Equal,
                        right,
                        is_strict: true,
                    }),
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::StrictNotEqual => node_with_state(
                    AstNodeKind::BinaryExpression,
                    NodeState::Expression(ExpressionData::Binary {
                        left,
                        operator: BinaryOperatorValue::NotEqual,
                        right,
                        is_strict: true,
                    }),
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::LessThan => source_binary_node(
                    SourceBinaryOperator::LessThan,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::LessThanOrEqual => source_binary_node(
                    SourceBinaryOperator::LessThanOrEqual,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::GreaterThan => source_binary_node(
                    SourceBinaryOperator::GreaterThan,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::GreaterThanOrEqual => source_binary_node(
                    SourceBinaryOperator::GreaterThanOrEqual,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::ShiftLeft => source_binary_node(
                    SourceBinaryOperator::ShiftLeft,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::ShiftRight => source_binary_node(
                    SourceBinaryOperator::ShiftRight,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::ShiftRightUnsigned => source_binary_node(
                    SourceBinaryOperator::ShiftRightUnsigned,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::Add => {
                    source_binary_node(SourceBinaryOperator::Add, left, right, span, source, module)
                }
                syntax::BinaryOp::Subtract => source_binary_node(
                    SourceBinaryOperator::Subtract,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::Multiply => source_binary_node(
                    SourceBinaryOperator::Multiply,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::Divide => source_binary_node(
                    SourceBinaryOperator::Divide,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::Remainder => source_binary_node(
                    SourceBinaryOperator::Remainder,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::Exponent => source_binary_node(
                    SourceBinaryOperator::Exponent,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::BitwiseAnd => source_binary_node(
                    SourceBinaryOperator::BitwiseAnd,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::BitwiseOr => source_binary_node(
                    SourceBinaryOperator::BitwiseOr,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::BitwiseXor => source_binary_node(
                    SourceBinaryOperator::BitwiseXor,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::LogicalAnd => source_binary_node(
                    SourceBinaryOperator::LogicalAnd,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::LogicalOr => source_binary_node(
                    SourceBinaryOperator::LogicalOr,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
                syntax::BinaryOp::NullishCoalescing => source_binary_node(
                    SourceBinaryOperator::NullishCoalescing,
                    left,
                    right,
                    span,
                    source,
                    module,
                ),
            }
        }
        syntax::ExprKind::Assign { op, left, right } => node_with_state(
            AstNodeKind::AssignmentExpression,
            NodeState::Expression(ExpressionData::Assignment {
                target: expression_child(expression_syntax_node(left, source, module)),
                operator: assignment_operator(*op),
                value: expression_child(expression_syntax_node(right, source, module)),
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Conditional {
            condition,
            then_branch,
            else_branch,
        } => node_with_state(
            AstNodeKind::ConditionalExpression,
            NodeState::Expression(ExpressionData::Conditional {
                condition: expression_child(expression_syntax_node(condition, source, module)),
                then_expression: expression_child(expression_syntax_node(
                    then_branch,
                    source,
                    module,
                )),
                else_expression: expression_child(expression_syntax_node(
                    else_branch,
                    source,
                    module,
                )),
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::InstanceOf { expr, ty } => node_with_state(
            AstNodeKind::InstanceOfExpression,
            NodeState::Expression(ExpressionData::InstanceOf {
                expression: expression_child(expression_syntax_node(expr, source, module)),
                type_node: type_child(type_syntax_node(ty, source, module)),
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::As { expr, ty } => node_with_state(
            AstNodeKind::AsExpression,
            NodeState::Expression(ExpressionData::As {
                expression: expression_child(expression_syntax_node(expr, source, module)),
                type_node: type_child(type_syntax_node(ty, source, module)),
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Await(expression) => node_with_state(
            AstNodeKind::AwaitExpression,
            NodeState::Expression(ExpressionData::Await(AwaitExpressionData {
                expression: expression_child(expression_syntax_node(expression, source, module)),
            })),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Yield { delegate, value } => node_with_state(
            AstNodeKind::YieldExpression,
            NodeState::Expression(ExpressionData::Yield(YieldExpressionData {
                value: value.as_ref().map(|value| match value {
                    syntax::YieldValue::Expr(expression) => ExpressionOrTypeChild::Expression(
                        expression_child(expression_syntax_node(expression, source, module)),
                    ),
                    syntax::YieldValue::Type(ty) => ExpressionOrTypeChild::Type(type_child(
                        type_syntax_node(ty, source, module),
                    )),
                }),
                is_delegate: *delegate,
            })),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Member {
            object,
            property,
            optional,
        } => node_with_state(
            AstNodeKind::MemberExpression,
            NodeState::Expression(ExpressionData::Member {
                object: expression_child(expression_syntax_node(object, source, module)),
                identifier: identifier(property, source, module),
                is_optional: *optional,
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Index {
            object,
            index,
            optional,
        } => node_with_state(
            AstNodeKind::IndexExpression,
            NodeState::Expression(ExpressionData::Index {
                object: expression_child(expression_syntax_node(object, source, module)),
                index: expression_child(expression_syntax_node(index, source, module)),
                is_optional: *optional,
            }),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Call {
            callee,
            is_new,
            is_optional,
            type_args,
            args,
            trailing_closure,
        } => data_node(
            AstNodeKind::CallExpression,
            NodeState::Expression(ExpressionData::Call {
                callee: expression_child(expression_syntax_node(callee, source, module)),
                arguments: args
                    .iter()
                    .map(|argument| argument_expression(argument, source, module))
                    .collect(),
                type_arguments: type_args
                    .iter()
                    .map(|ty| type_child(type_syntax_node(ty, source, module)))
                    .collect(),
                is_optional: *is_optional,
                is_new: *is_new,
                trailing_closure: trailing_closure
                    .as_ref()
                    .map(|body| block_child(block_node(body, source, module))),
            }),
            source.slice(span).to_owned(),
            span,
            source,
            module,
        ),
        syntax::ExprKind::ArrowFunction(function) => {
            arrow_function_node(function, span, source, module)
        }
        syntax::ExprKind::GeneratorFunction(function) => node_with_state(
            AstNodeKind::GeneratorFunctionExpression,
            NodeState::Expression(ExpressionData::GeneratorFunction(GeneratorFunctionData {
                parameters: parameters(&function.params, source, module),
                body: block_child(block_node(&function.body, source, module)),
                type_parameters: type_parameters(&function.type_params, source, module),
                return_type: function
                    .return_type
                    .as_ref()
                    .map(|ty| type_child(type_syntax_node(ty, source, module))),
                is_async: function.is_async,
            })),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Match(match_expression) => node_with_state(
            AstNodeKind::MatchExpression,
            NodeState::Expression(ExpressionData::MatchExpression(MatchExpressionData {
                subject: expression_child(expression_syntax_node(
                    &match_expression.scrutinee,
                    source,
                    module,
                )),
                arms: match_expression
                    .arms
                    .iter()
                    .map(|arm| match_arm_child(match_arm_node(arm, source, module)))
                    .collect(),
            })),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Import(from) => node_with_state(
            AstNodeKind::ImportExpression,
            NodeState::Expression(ExpressionData::Import(ImportExpressionData {
                from: tsp_syntax::decode_string_literal(from),
            })),
            span,
            source,
            module,
        ),
        syntax::ExprKind::Quote(quote) => {
            let parts = quote
                .parts
                .iter()
                .map(|part| match part {
                    syntax::QuotePart::Raw(raw) => {
                        QuotePartData::Raw(super::RenderedText::from(source.slice(*raw).to_owned()))
                    }
                    syntax::QuotePart::Interpolation(interpolation) => {
                        QuotePartData::Interpolation(InterpolationData {
                            expression: expression_child(expression_syntax_node(
                                &interpolation.expr,
                                source,
                                module,
                            )),
                            is_spread: interpolation.is_spread,
                        })
                    }
                })
                .collect();
            node_with_state(
                AstNodeKind::QuoteExpression,
                NodeState::Quote(QuoteData::Source { parts }),
                quote.span,
                source,
                module,
            )
        }
    }
}

fn assignment_operator(value: syntax::AssignOp) -> AssignmentOperatorValue {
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

fn template_node(
    value: &syntax::TemplateExpr,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let mut quasis = vec![String::new()];
    let mut raw_quasis = vec![String::new()];
    let mut interpolations = Vec::new();
    for part in &value.parts {
        match part {
            syntax::TemplatePart::Raw(raw) => {
                let raw_text = source.slice(*raw);
                let decoded = tsp_syntax::decode_template_text(raw_text);
                quasis
                    .last_mut()
                    .expect("template has an initial quasi")
                    .push_str(&decoded);
                raw_quasis
                    .last_mut()
                    .expect("template has an initial raw quasi")
                    .push_str(raw_text);
            }
            syntax::TemplatePart::Interpolation(interpolation) => {
                interpolations.push(interpolation_child(interpolation_node(
                    interpolation,
                    source,
                    module,
                )));
                quasis.push(String::new());
                raw_quasis.push(String::new());
            }
        }
    }
    data_node(
        AstNodeKind::TemplateLiteral,
        NodeState::Expression(ExpressionData::TemplateLiteral(TemplateLiteralData {
            quasis,
            raw_quasis: Some(raw_quasis),
            interpolations,
            tag: value
                .tag
                .as_ref()
                .map(|tag| expression_child(expression_syntax_node(tag, source, module))),
            type_args: type_nodes(&value.type_args, source, module),
        })),
        source.slice(span).to_owned(),
        span,
        source,
        module,
    )
}

fn interpolation_node(
    value: &syntax::Interpolation,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::Interpolation,
        NodeState::Interpolation(InterpolationData {
            expression: expression_child(expression_syntax_node(&value.expr, source, module)),
            is_spread: value.is_spread,
        }),
        value.span,
        source,
        module,
    )
}

fn interpolation_child(node: AstNode) -> InterpolationChild {
    InterpolationChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed interpolation")
}

fn arrow_function_node(
    value: &syntax::ArrowFnExpr,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let (parameters, type_parameters_value, is_single_identifier) = match &value.params {
        syntax::ArrowFnParams::Ident(name) => {
            let pattern = binding_pattern_node(
                &syntax::BindingPattern::Ident {
                    is_mutable: false,
                    name: name.clone(),
                    span: name.span,
                },
                source,
                module,
            );
            let parameter = node_with_state(
                AstNodeKind::Parameter,
                NodeState::Parameter(ParameterData {
                    annotations: Vec::new(),
                    pattern: binding_child(pattern),
                    type_node: None,
                    default_value: None,
                    access_modifier: None,
                    is_optional: false,
                    is_rest: false,
                    is_readonly: false,
                }),
                name.span,
                source,
                module,
            );
            (vec![parameter_child(parameter)], Vec::new(), true)
        }
        syntax::ArrowFnParams::List {
            type_params,
            params,
        } => (
            parameters(params, source, module),
            type_parameters(type_params, source, module),
            false,
        ),
    };
    let body = match &value.body {
        syntax::ArrowBody::Block(block) => {
            ExpressionOrBlockChild::Block(block_child(block_node(block, source, module)))
        }
        syntax::ArrowBody::Expr(expression) => ExpressionOrBlockChild::Expression(
            expression_child(expression_syntax_node(expression, source, module)),
        ),
    };
    node_with_state(
        AstNodeKind::ArrowFunctionExpression,
        NodeState::Expression(ExpressionData::ArrowFunction(ArrowFunctionData {
            parameters,
            body,
            type_parameters: type_parameters_value,
            return_type: value
                .return_type
                .as_ref()
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
            is_async: value.is_async,
            is_single_identifier,
        })),
        span,
        source,
        module,
    )
}

fn match_arm_node(
    value: &syntax::MatchArm,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    let body = match &value.body {
        syntax::MatchArmBody::Block(block) => {
            ExpressionOrBlockChild::Block(block_child(block_node(block, source, module)))
        }
        syntax::MatchArmBody::Expr(expression) => ExpressionOrBlockChild::Expression(
            expression_child(expression_syntax_node(expression, source, module)),
        ),
    };
    node_with_state(
        AstNodeKind::MatchArm,
        NodeState::MatchArm(MatchArmData {
            pattern: pattern_child(pattern_syntax_node(&value.pattern, source, module)),
            body,
            guard: value
                .guard
                .as_ref()
                .map(|guard| expression_child(expression_syntax_node(guard, source, module))),
        }),
        value.span,
        source,
        module,
    )
}

fn match_arm_child(node: AstNode) -> MatchArmChild {
    MatchArmChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed match arm")
}

fn binding_pattern_node(
    value: &syntax::BindingPattern,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    match value {
        syntax::BindingPattern::Ident {
            is_mutable,
            name,
            span,
        } => node_with_state(
            AstNodeKind::IdentifierPattern,
            NodeState::Pattern(PatternData::Identifier {
                identifier: identifier(name, source, module),
                is_mutable: *is_mutable,
            }),
            *span,
            source,
            module,
        ),
        syntax::BindingPattern::Array {
            elements,
            rest,
            span,
        } => node_with_state(
            AstNodeKind::ArrayPattern,
            NodeState::Pattern(PatternData::Array {
                elements: elements
                    .iter()
                    .map(|element| {
                        element.as_ref().map(|element| {
                            pattern_child(binding_pattern_node(element, source, module))
                        })
                    })
                    .collect(),
                rest: rest
                    .as_ref()
                    .map(|rest| pattern_child(binding_pattern_node(rest, source, module))),
            }),
            *span,
            source,
            module,
        ),
    }
}

fn binding_child(node: AstNode) -> BindingChild {
    BindingChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed binding pattern")
}

fn pattern_syntax_node(
    value: &syntax::Pattern,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    match &value.kind {
        syntax::PatternKind::Or(patterns) => node_with_state(
            AstNodeKind::OrPattern,
            NodeState::Pattern(PatternData::Or {
                patterns: patterns
                    .iter()
                    .map(|pattern| pattern_child(pattern_syntax_node(pattern, source, module)))
                    .collect(),
                source_syntax: true,
            }),
            value.span,
            source,
            module,
        ),
        syntax::PatternKind::Ident { is_mutable, name } => node_with_state(
            AstNodeKind::IdentifierPattern,
            NodeState::Pattern(PatternData::Identifier {
                identifier: identifier(name, source, module),
                is_mutable: *is_mutable,
            }),
            value.span,
            source,
            module,
        ),
        syntax::PatternKind::Wildcard => node_with_state(
            AstNodeKind::WildcardPattern,
            NodeState::Pattern(PatternData::Wildcard),
            value.span,
            source,
            module,
        ),
        syntax::PatternKind::Literal(literal) => {
            let literal = literal_expression_node(literal, source, module);
            let literal = LiteralChild::parse(BRIDGE, &RuntimeValue::ast(literal))
                .expect("typed literal pattern");
            node_with_state(
                AstNodeKind::LiteralPattern,
                NodeState::Pattern(PatternData::Literal(literal)),
                value.span,
                source,
                module,
            )
        }
        syntax::PatternKind::FloatConstant(kind) => {
            let kind_value = match kind {
                syntax::FloatConstant::NaN => 0,
                syntax::FloatConstant::Infinity => 1,
                syntax::FloatConstant::NegInfinity => 2,
            };
            node_with_state(
                AstNodeKind::FloatConstantPattern,
                NodeState::Pattern(PatternData::FloatConstant(
                    super::nodes::float_constant_pattern::FloatConstantKindValue(kind_value),
                )),
                value.span,
                source,
                module,
            )
        }
        syntax::PatternKind::Type {
            is_mutable,
            name,
            ty,
        } => node_with_state(
            AstNodeKind::TypePattern,
            NodeState::Pattern(PatternData::Type {
                type_node: type_child(type_syntax_node(ty, source, module)),
                identifier: Some(identifier(name, source, module)),
                is_mutable: *is_mutable,
            }),
            value.span,
            source,
            module,
        ),
        syntax::PatternKind::Array { elements, rest } => node_with_state(
            AstNodeKind::ArrayPattern,
            NodeState::Pattern(PatternData::Array {
                elements: elements
                    .iter()
                    .map(|element| {
                        element.as_ref().map(|element| {
                            pattern_child(pattern_syntax_node(element, source, module))
                        })
                    })
                    .collect(),
                rest: rest
                    .as_ref()
                    .map(|rest| pattern_child(pattern_syntax_node(rest, source, module))),
            }),
            value.span,
            source,
            module,
        ),
        syntax::PatternKind::Enum { path, args } => node_with_state(
            AstNodeKind::EnumPattern,
            NodeState::Pattern(PatternData::Enum {
                enum_expression: expression_from_qualified_name(path, source, module),
                arguments: args
                    .as_ref()
                    .map(|arguments| {
                        arguments
                            .iter()
                            .map(|argument| {
                                pattern_child(pattern_syntax_node(argument, source, module))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                is_tagged: args.is_some(),
            }),
            value.span,
            source,
            module,
        ),
    }
}

fn pattern_child(node: AstNode) -> PatternChild {
    PatternChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed pattern")
}

fn tuple_element_node(
    value: &syntax::TupleElement,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::TupleElement,
        NodeState::TupleElement(TupleElementData::from_syntax(value, source, module)),
        value.span,
        source,
        module,
    )
}

fn tuple_element_child(node: AstNode) -> TupleElementChild {
    TupleElementChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed tuple element")
}

fn statement_child(node: AstNode) -> StatementChild {
    StatementChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed statement")
}

fn statement_syntax_node(
    value: &syntax::Statement,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = match &value.kind {
        syntax::StmtKind::Block(block) => node_with_state(
            AstNodeKind::BlockStatement,
            NodeState::Statement(StatementData::Block {
                statements: block
                    .statements
                    .iter()
                    .map(|statement| {
                        statement_child(statement_syntax_node(statement, source, module, 0))
                    })
                    .collect(),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Variable(variable) => variable_statement_node(
            VariableSyntax {
                pattern: &variable.pattern,
                kind: variable.kind,
                type_node: variable.ty.as_deref(),
                default: variable.default.as_deref(),
                is_await: variable.is_await,
                is_exported: variable.is_export,
                span: value.span,
            },
            source,
            module,
        ),
        syntax::StmtKind::TypeAlias(declaration) => {
            type_alias_statement_node_at(declaration, value.span, source, module)
        }
        syntax::StmtKind::If(statement) => node_with_state(
            AstNodeKind::IfStatement,
            NodeState::Statement(StatementData::If {
                condition: expression_child(expression_syntax_node(
                    &statement.condition,
                    source,
                    module,
                )),
                then_branch: statement_child(statement_syntax_node(
                    &statement.then_branch,
                    source,
                    module,
                    0,
                )),
                else_branch: statement.else_branch.as_ref().map(|branch| {
                    statement_child(statement_syntax_node(branch, source, module, 0))
                }),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::While(statement) => node_with_state(
            AstNodeKind::WhileStatement,
            NodeState::Statement(StatementData::While {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                condition: expression_child(expression_syntax_node(
                    &statement.condition,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::DoWhile(statement) => node_with_state(
            AstNodeKind::DoWhileStatement,
            NodeState::Statement(StatementData::DoWhile {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                condition: expression_child(expression_syntax_node(
                    &statement.condition,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::For(statement) => node_with_state(
            AstNodeKind::ForStatement,
            NodeState::Statement(StatementData::For {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                initializer: statement
                    .init
                    .as_ref()
                    .map(|target| for_target_value(target, source, module)),
                condition: statement.condition.as_ref().map(|condition| {
                    expression_child(expression_syntax_node(condition, source, module))
                }),
                update: statement
                    .update
                    .as_ref()
                    .map(|update| expression_child(expression_syntax_node(update, source, module))),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::ForIn(statement) => node_with_state(
            AstNodeKind::ForInStatement,
            NodeState::Statement(StatementData::ForIn {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                binding: loop_binding(&statement.target, source, module),
                expression: expression_child(expression_syntax_node(
                    &statement.iterable,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::ForOf(statement) => node_with_state(
            AstNodeKind::ForOfStatement,
            NodeState::Statement(StatementData::ForOf {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
                binding: loop_binding(&statement.target, source, module),
                expression: expression_child(expression_syntax_node(
                    &statement.iterable,
                    source,
                    module,
                )),
                body: statement_child(statement_syntax_node(&statement.body, source, module, 0)),
                is_await: statement.is_await,
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Return(statement) => {
            return_statement_node_at(statement, value.span, source, module)
        }
        syntax::StmtKind::Break(statement) => node_with_state(
            AstNodeKind::BreakStatement,
            NodeState::Statement(StatementData::Break {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Continue(statement) => node_with_state(
            AstNodeKind::ContinueStatement,
            NodeState::Statement(StatementData::Continue {
                label: statement
                    .label
                    .as_ref()
                    .map(|label| identifier(label, source, module)),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Try(statement) => node_with_state(
            AstNodeKind::TryStatement,
            NodeState::Statement(StatementData::Try {
                body: block_child(block_node(&statement.body, source, module)),
                catches: statement
                    .catches
                    .iter()
                    .map(|catch| catch_clause_node(catch, source, module))
                    .collect(),
                finally_block: statement
                    .finally
                    .as_ref()
                    .map(|block| block_child(block_node(block, source, module))),
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Expr {
            expr,
            has_semicolon,
        } => node_with_state(
            AstNodeKind::ExpressionStatement,
            NodeState::Statement(StatementData::Expression {
                expression: expression_child(expression_syntax_node(expr, source, module)),
                has_semicolon: *has_semicolon,
            }),
            value.span,
            source,
            module,
        ),
        syntax::StmtKind::Decl(declaration_value) => declaration(
            declaration_value,
            source.slice(value.span).to_owned(),
            value.span,
            source,
            module,
            visible_from,
        ),
    };
    if matches!(node.state, NodeState::Statement(_)) {
        node.set_leading_annotations(annotations(
            &value.annotations,
            visible_from,
            source,
            module,
        ));
    }
    node
}

struct VariableSyntax<'a> {
    pattern: &'a syntax::BindingPattern,
    kind: syntax::VariableKind,
    type_node: Option<&'a syntax::TypeNode>,
    default: Option<&'a syntax::Expr>,
    is_await: bool,
    is_exported: bool,
    span: Span,
}

fn variable_statement_node(
    variable: VariableSyntax<'_>,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::VariableStatement,
        NodeState::Statement(StatementData::Variable {
            variable_kind: match variable.kind {
                syntax::VariableKind::Let => VariableKindValue::Let,
                syntax::VariableKind::Const => VariableKindValue::Const,
                syntax::VariableKind::Using => VariableKindValue::Using,
            },
            pattern: binding_child(binding_pattern_node(variable.pattern, source, module)),
            type_node: variable
                .type_node
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
            initializer: variable
                .default
                .map(|value| expression_child(expression_syntax_node(value, source, module))),
            is_await: variable.is_await,
            is_exported: variable.is_exported,
        }),
        variable.span,
        source,
        module,
    )
}

fn for_target_value(
    target: &syntax::ForTarget,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> StatementOrExpressionChild {
    match target {
        syntax::ForTarget::Variable(variable) => {
            StatementOrExpressionChild::Statement(statement_child(variable_statement_node(
                VariableSyntax {
                    pattern: &variable.pattern,
                    kind: variable.kind,
                    type_node: variable.ty.as_deref(),
                    default: variable.default.as_deref(),
                    is_await: variable.is_await,
                    is_exported: false,
                    span: variable.span,
                },
                source,
                module,
            )))
        }
        syntax::ForTarget::Expr(expression) => StatementOrExpressionChild::Expression(
            expression_child(expression_syntax_node(expression, source, module)),
        ),
    }
}

fn loop_binding(
    target: &syntax::ForTarget,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> LoopBinding {
    match target {
        syntax::ForTarget::Variable(variable) => LoopBinding::declaration(
            binding_child(binding_pattern_node(&variable.pattern, source, module)),
            match variable.kind {
                syntax::VariableKind::Let => VariableKindValue::Let,
                syntax::VariableKind::Const => VariableKindValue::Const,
                syntax::VariableKind::Using => VariableKindValue::Using,
            },
            variable.is_await,
            variable
                .ty
                .as_deref()
                .map(|ty| type_child(type_syntax_node(ty, source, module))),
        ),
        syntax::ForTarget::Expr(expression) => match &expression.kind {
            syntax::ExprKind::Ident(name) => {
                LoopBinding::plain(binding_child(binding_pattern_node(
                    &syntax::BindingPattern::Ident {
                        is_mutable: false,
                        name: name.clone(),
                        span: expression.span,
                    },
                    source,
                    module,
                )))
            }
            syntax::ExprKind::Literal(_)
            | syntax::ExprKind::This
            | syntax::ExprKind::Super
            | syntax::ExprKind::Paren(_)
            | syntax::ExprKind::Array(_)
            | syntax::ExprKind::Template(_)
            | syntax::ExprKind::Unary { op: _, operand: _ }
            | syntax::ExprKind::Update {
                op: _,
                prefix: _,
                operand: _,
            }
            | syntax::ExprKind::Binary {
                op: _,
                left: _,
                right: _,
            }
            | syntax::ExprKind::Assign {
                op: _,
                left: _,
                right: _,
            }
            | syntax::ExprKind::Conditional {
                condition: _,
                then_branch: _,
                else_branch: _,
            }
            | syntax::ExprKind::InstanceOf { expr: _, ty: _ }
            | syntax::ExprKind::As { expr: _, ty: _ }
            | syntax::ExprKind::Await(_)
            | syntax::ExprKind::Yield {
                delegate: _,
                value: _,
            }
            | syntax::ExprKind::Member {
                object: _,
                property: _,
                optional: _,
            }
            | syntax::ExprKind::Index {
                object: _,
                index: _,
                optional: _,
            }
            | syntax::ExprKind::Call {
                callee: _,
                is_new: _,
                is_optional: _,
                type_args: _,
                args: _,
                trailing_closure: _,
            }
            | syntax::ExprKind::ArrowFunction(_)
            | syntax::ExprKind::GeneratorFunction(_)
            | syntax::ExprKind::Match(_)
            | syntax::ExprKind::Import(_)
            | syntax::ExprKind::Quote(_) => LoopBinding::expression(expression_child(
                expression_syntax_node(expression, source, module),
            )),
        },
    }
}

fn type_alias_statement_node(
    value: &syntax::TypeAliasStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    type_alias_statement_node_at(value, value.span, source, module)
}

fn type_alias_statement_node_at(
    value: &syntax::TypeAliasStmt,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::TypeStatement,
        NodeState::Statement(StatementData::Type {
            identifier: identifier(&value.name, source, module),
            type_parameters: type_parameters(&value.type_params, source, module),
            type_node: type_child(type_syntax_node(&value.ty, source, module)),
            is_exported: value.is_export,
        }),
        span,
        source,
        module,
    )
}

fn return_statement_node(
    value: &syntax::ReturnStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    return_statement_node_at(value, value.span, source, module)
}

fn return_statement_node_at(
    value: &syntax::ReturnStmt,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    node_with_state(
        AstNodeKind::ReturnStatement,
        NodeState::Statement(StatementData::Return {
            value: value.value.as_ref().map(|value| match value {
                syntax::ReturnValue::Expr(expression) => ExpressionOrTypeChild::Expression(
                    expression_child(expression_syntax_node(expression, source, module)),
                ),
                syntax::ReturnValue::Type(ty) => {
                    ExpressionOrTypeChild::Type(type_child(type_syntax_node(ty, source, module)))
                }
            }),
        }),
        span,
        source,
        module,
    )
}

fn catch_clause_node(
    value: &syntax::CatchClause,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> CatchChild {
    CatchChild::parse(
        BRIDGE,
        &RuntimeValue::ast(node_with_state(
            AstNodeKind::CatchClause,
            NodeState::Statement(StatementData::Catch {
                pattern: value
                    .pattern
                    .as_ref()
                    .map(|pattern| pattern_child(pattern_syntax_node(pattern, source, module))),
                guard: value
                    .guard
                    .as_ref()
                    .map(|guard| expression_child(expression_syntax_node(guard, source, module))),
                body: block_child(block_node(&value.body, source, module)),
            }),
            value.span,
            source,
            module,
        )),
    )
    .expect("typed catch clause")
}

fn import_syntax_node(
    value: &syntax::ImportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    import(value, exact, source, module, visible_from)
}

fn export_syntax_node(
    value: &syntax::ExportDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    export(value, exact, source, module, visible_from)
}

pub(in crate::macro_ast) fn block(
    value: &syntax::BlockStmt,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> BlockChild {
    block_child(block_node(value, source, module))
}

pub(in crate::macro_ast) fn statement_value(
    value: &syntax::Statement,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(statement_node(value, source, module))
}

pub(in crate::macro_ast) fn statement_node(
    value: &syntax::Statement,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> AstNode {
    statement_syntax_node(value, source, module, 0)
}

pub(crate) fn statement_target_node(
    value: &syntax::Statement,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = statement_syntax_node(value, source, module, visible_from);
    node.replace_exact_source(exact);
    node
}

fn block_node(value: &syntax::BlockStmt, source: &SourceFile, module: Option<ModuleId>) -> AstNode {
    node_with_state(
        AstNodeKind::BlockStatement,
        NodeState::Statement(StatementData::Block {
            statements: value
                .statements
                .iter()
                .map(|statement| {
                    statement_child(statement_syntax_node(statement, source, module, 0))
                })
                .collect(),
        }),
        value.span,
        source,
        module,
    )
}

fn block_child(node: AstNode) -> BlockChild {
    BlockChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed block")
}

pub(in crate::macro_ast) fn type_block_node(
    value: &syntax::TypeBlock,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> BlockChild {
    let statements = value
        .items
        .iter()
        .map(|item| {
            statement_child(match item {
                syntax::TypeBlockItem::TypeAlias(statement) => {
                    type_alias_statement_node(statement, source, module)
                }
                syntax::TypeBlockItem::Return(statement) => {
                    return_statement_node(statement, source, module)
                }
                syntax::TypeBlockItem::Match(match_type) => node_with_state(
                    AstNodeKind::Statement,
                    NodeState::Statement(StatementData::TypeMatch {
                        type_match: type_child(type_match_node(match_type, source, module)),
                    }),
                    match_type.span,
                    source,
                    module,
                ),
            })
        })
        .collect();
    block_child(node_with_state(
        AstNodeKind::BlockStatement,
        NodeState::Statement(StatementData::Block { statements }),
        value.span,
        source,
        module,
    ))
}

pub(in crate::macro_ast) fn statements(
    values: &[syntax::Statement],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<StatementChild> {
    values
        .iter()
        .map(|statement| statement_child(statement_syntax_node(statement, source, module, 0)))
        .collect()
}

pub(in crate::macro_ast) fn namespace_items(
    values: &[syntax::NamespaceItem],
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> Vec<StatementChild> {
    values
        .iter()
        .map(|item| {
            statement_child(match item {
                syntax::NamespaceItem::Import(declaration) => import_syntax_node(
                    declaration,
                    source.slice(declaration.span).to_owned(),
                    source,
                    module,
                    visible_from,
                ),
                syntax::NamespaceItem::Export(declaration) => export_syntax_node(
                    declaration,
                    source.slice(declaration.span).to_owned(),
                    source,
                    module,
                    visible_from,
                ),
                syntax::NamespaceItem::Statement(statement) => {
                    statement_syntax_node(statement, source, module, visible_from)
                }
            })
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
        .map(|member| class_member_child(class_member_node(member, source, module, 0)))
        .collect()
}

pub(in crate::macro_ast) fn class_member_value(
    value: &syntax::ClassMember,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(class_member_node(value, source, module, 0))
}

pub(crate) fn class_member_target_node(
    value: &syntax::ClassMember,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = class_member_node(value, source, module, visible_from);
    node.replace_exact_source(exact);
    node
}

fn class_member_node(
    value: &syntax::ClassMember,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    match value {
        syntax::ClassMember::Field {
            annotations,
            access,
            is_static,
            is_abstract,
            is_readonly,
            name,
            is_optional,
            ty,
            default,
            span,
        } => node_with_state(
            AstNodeKind::ClassFieldDeclaration,
            NodeState::ClassMember(ClassMemberData::Field(
                super::nodes::class_field_declaration::ClassFieldData {
                    identifier: identifier(name, source, module),
                    type_node: ty
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    initializer: default.as_ref().map(|value| {
                        expression_child(expression_syntax_node(value, source, module))
                    }),
                    access_modifier: access.map(access_modifier),
                    is_optional: *is_optional,
                    is_readonly: *is_readonly,
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    is_override: false,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Method {
            annotations,
            access,
            is_static,
            is_abstract,
            is_async,
            is_generator,
            name,
            is_optional,
            type_params,
            params,
            return_type,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassMethodDeclaration,
            NodeState::ClassMember(ClassMemberData::Method(
                super::nodes::class_method_declaration::ClassMethodData {
                    identifier: identifier(name, source, module),
                    is_optional: *is_optional,
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    is_override: false,
                    is_async: *is_async,
                    is_generator: *is_generator,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Getter {
            annotations,
            access,
            is_static,
            is_abstract,
            name,
            return_type,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassGetterDeclaration,
            NodeState::ClassMember(ClassMemberData::Getter(
                super::nodes::class_getter_declaration::ClassGetterData {
                    identifier: identifier(name, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    is_async: false,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Setter {
            annotations,
            access,
            is_static,
            is_abstract,
            name,
            param,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassSetterDeclaration,
            NodeState::ClassMember(ClassMemberData::Setter(
                super::nodes::class_setter_declaration::ClassSetterData {
                    identifier: identifier(name, source, module),
                    parameters: vec![parameter_child(parameter_node(param, source, module))],
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    is_static: *is_static,
                    is_abstract: *is_abstract,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::Constructor {
            annotations,
            access,
            type_params,
            params,
            body,
            span,
        } => node_with_state(
            AstNodeKind::ClassConstructorDeclaration,
            NodeState::ClassMember(ClassMemberData::Constructor(
                super::nodes::class_constructor_declaration::ClassConstructorData {
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    access_modifier: access.map(access_modifier),
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::ClassMember::StaticBlock { body, span } => node_with_state(
            AstNodeKind::StaticBlockDeclaration,
            NodeState::ClassMember(ClassMemberData::StaticBlock(
                super::nodes::static_block_declaration::StaticBlockData {
                    body: block_child(block_node(body, source, module)),
                    annotations: Vec::new(),
                },
            )),
            *span,
            source,
            module,
        ),
    }
}

fn class_member_child(node: AstNode) -> ClassMemberChild {
    ClassMemberChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed class member")
}

pub(in crate::macro_ast) fn interface_members(
    values: &[syntax::InterfaceMember],
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Vec<InterfaceMemberChild> {
    values
        .iter()
        .map(|member| interface_member_child(interface_member_node(member, source, module, 0)))
        .collect()
}

pub(in crate::macro_ast) fn interface_member_value(
    value: &syntax::InterfaceMember,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> RuntimeValue {
    RuntimeValue::ast(interface_member_node(value, source, module, 0))
}

pub(crate) fn interface_member_target_node(
    value: &syntax::InterfaceMember,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let mut node = interface_member_node(value, source, module, visible_from);
    node.replace_exact_source(exact);
    node
}

fn interface_member_node(
    value: &syntax::InterfaceMember,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    match value {
        syntax::InterfaceMember::Field {
            annotations,
            is_readonly,
            name,
            is_optional,
            ty,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceFieldDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Field(
                super::nodes::interface_field_declaration::InterfaceFieldData {
                    identifier: identifier(name, source, module),
                    type_node: type_child(type_syntax_node(ty, source, module)),
                    is_optional: *is_optional,
                    is_readonly: *is_readonly,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::Method {
            annotations,
            is_default,
            name,
            is_optional,
            type_params,
            params,
            return_type,
            body,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceMethodDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Method(
                super::nodes::interface_method_declaration::InterfaceMethodData {
                    identifier: identifier(name, source, module),
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    is_optional: *is_optional,
                    is_async: false,
                    is_generator: false,
                    is_default: *is_default,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::Getter {
            annotations,
            is_default,
            name,
            return_type,
            body,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceGetterDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Getter(
                super::nodes::interface_getter_declaration::InterfaceGetterData {
                    identifier: identifier(name, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    is_default: *is_default,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::Setter {
            annotations,
            is_default,
            name,
            param,
            body,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceSetterDeclaration,
            NodeState::InterfaceMember(InterfaceMemberData::Setter(
                super::nodes::interface_setter_declaration::InterfaceSetterData {
                    identifier: identifier(name, source, module),
                    parameters: vec![parameter_child(parameter_node(param, source, module))],
                    body: body
                        .as_ref()
                        .map(|body| block_child(block_node(body, source, module))),
                    is_default: *is_default,
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::CallSignature {
            annotations,
            type_params,
            params,
            return_type,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceCallSignature,
            NodeState::InterfaceMember(InterfaceMemberData::CallSignature(
                super::nodes::interface_call_signature::InterfaceCallSignatureData {
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
        syntax::InterfaceMember::ConstructSignature {
            annotations,
            type_params,
            params,
            return_type,
            span,
        } => node_with_state(
            AstNodeKind::InterfaceConstructSignature,
            NodeState::InterfaceMember(InterfaceMemberData::ConstructSignature(
                super::nodes::interface_construct_signature::InterfaceConstructSignatureData {
                    type_parameters: type_parameters(type_params, source, module),
                    parameters: parameters(params, source, module),
                    return_type: return_type
                        .as_ref()
                        .map(|ty| type_child(type_syntax_node(ty, source, module))),
                    annotations: self::annotations(annotations, visible_from, source, module),
                },
            )),
            *span,
            source,
            module,
        ),
    }
}

fn interface_member_child(node: AstNode) -> InterfaceMemberChild {
    InterfaceMemberChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed interface member")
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
    value: &syntax::EnumConstantValue,
    span: Span,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> Option<ExpressionChild> {
    let text = source.slice(span);
    let (_, expression_text) = text.split_once('=')?;
    let expression_text = expression_text.trim().trim_end_matches(',').trim();
    if expression_text.trim().is_empty() {
        return None;
    }
    let after_equals = text.find('=')? + 1;
    let trailing = text[after_equals..].trim_start();
    let leading = text[after_equals..].len() - trailing.len();
    let start = (span.start as usize + after_equals + leading) as u32;
    let end = start + expression_text.len() as u32;
    let expression_span = Span::new(span.source, start, end);
    let (kind, literal) = match value {
        syntax::EnumConstantValue::Int { negative, raw } => (
            AstNodeKind::IntLiteral,
            super::parse_signed_int_literal(raw, *negative).map_or_else(
                || LiteralData::RawInt(expression_text.to_owned()),
                LiteralData::Int,
            ),
        ),
        syntax::EnumConstantValue::String(raw) => (
            AstNodeKind::StringLiteral,
            LiteralData::String(tsp_syntax::decode_string_literal(raw)),
        ),
    };
    let exact = source.slice(expression_span).to_owned();
    let mut node = node_with_state(
        kind,
        NodeState::Literal(literal),
        expression_span,
        source,
        module,
    );
    node.set_literal_source(exact.clone());
    node.preserve_source(exact, node.canonical_render());
    Some(expression_child(node))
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
) -> AstNode {
    let state = match syntax {
        syntax::Declaration::Class(declaration) => NodeState::ClassDeclaration(
            super::nodes::class_declaration::ClassDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
            ),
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
                visible_from,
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
            return node;
        }
        syntax::Declaration::Namespace(declaration) => NodeState::NamespaceDeclaration(
            super::nodes::namespace_declaration::NamespaceDeclarationData::from_syntax(
                declaration,
                source,
                module,
                visible_from,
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
                visible_from,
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
    let kind = match syntax {
        syntax::Declaration::Class(_) => AstNodeKind::ClassDeclaration,
        syntax::Declaration::Interface(_) => AstNodeKind::InterfaceDeclaration,
        syntax::Declaration::Enum(_) => AstNodeKind::EnumDeclaration,
        syntax::Declaration::TypeBlock(_) => AstNodeKind::TypeDeclaration,
        syntax::Declaration::Function(_) => unreachable!("function declarations return above"),
        syntax::Declaration::Namespace(_) => AstNodeKind::NamespaceDeclaration,
        syntax::Declaration::Annotation(_) => AstNodeKind::AnnotationDeclaration,
        syntax::Declaration::Macro(_) => AstNodeKind::MacroDeclaration,
        syntax::Declaration::DeclareGlobal(_) => AstNodeKind::DeclareGlobalDeclaration,
    };
    let mut node = data_node(kind, state, exact, span, source, module);
    match syntax {
        syntax::Declaration::Class(_)
        | syntax::Declaration::Interface(_)
        | syntax::Declaration::Enum(_)
        | syntax::Declaration::Function(_)
        | syntax::Declaration::Annotation(_)
        | syntax::Declaration::DeclareGlobal(_) => {}
        syntax::Declaration::TypeBlock(declaration) => node.set_leading_annotations(annotations(
            &declaration.annotations,
            visible_from,
            source,
            module,
        )),
        syntax::Declaration::Namespace(declaration) => node.set_leading_annotations(annotations(
            &declaration.annotations,
            visible_from,
            source,
            module,
        )),
        syntax::Declaration::Macro(declaration) => node.set_leading_annotations(annotations(
            &declaration.annotations,
            visible_from,
            source,
            module,
        )),
    }
    node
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
    visible_from: usize,
) -> AstNode {
    let state = NodeState::ExportDeclaration(
        super::nodes::export_declaration::ExportDeclarationData::from_syntax(
            syntax, source, module,
        ),
    );
    let mut node = data_node(
        AstNodeKind::ExportDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    );
    node.set_leading_annotations(annotations(
        &syntax.annotations,
        visible_from,
        source,
        module,
    ));
    node
}

pub(crate) fn export_default(
    syntax: &syntax::ExportDefaultDeclaration,
    exact: String,
    source: &SourceFile,
    module: Option<ModuleId>,
    visible_from: usize,
) -> AstNode {
    let state = NodeState::ExportDefaultDeclaration(
        super::nodes::export_default_declaration::ExportDefaultDeclarationData::from_syntax(
            syntax, source, module,
        ),
    );
    let mut node = data_node(
        AstNodeKind::ExportDefaultDeclaration,
        state,
        exact,
        syntax.span,
        source,
        module,
    );
    node.set_leading_annotations(annotations(
        &syntax.annotations,
        visible_from,
        source,
        module,
    ));
    node
}
