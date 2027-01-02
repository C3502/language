//! Source-backed AST bridge.

use super::*;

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
        effect_arguments: type_nodes(&value.effect_args, source, module),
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

pub(super) fn type_reference_node(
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
            effect_arguments: value
                .effect_args
                .iter()
                .map(|ty| type_child(type_syntax_node(ty, source, module)))
                .collect(),
        }),
        value.span,
        source,
        module,
    )
}

pub(super) fn type_syntax_node(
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

pub(super) fn readonly_type_node(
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

pub(super) fn literal_type_node(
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
        } => super::super::parse_signed_int_literal(raw, *negative).map_or_else(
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
            super::super::parse_float_literal(&raw).map_or(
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

pub(super) fn type_match_node(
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

pub(super) fn type_match_arm_node(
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

pub(super) fn type_match_block_node(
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

pub(super) fn type_child(node: AstNode) -> TypeChild {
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
