//! Source-backed AST bridge.

use super::*;

pub(super) fn binding_pattern_node(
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

pub(super) fn binding_child(node: AstNode) -> BindingChild {
    BindingChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed binding pattern")
}

pub(super) fn pattern_syntax_node(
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
                    super::super::nodes::float_constant_pattern::FloatConstantKindValue(kind_value),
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

pub(super) fn pattern_child(node: AstNode) -> PatternChild {
    PatternChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed pattern")
}

pub(super) fn tuple_element_node(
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

pub(super) fn tuple_element_child(node: AstNode) -> TupleElementChild {
    TupleElementChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed tuple element")
}
