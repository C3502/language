//! Source-backed AST bridge.

use super::*;

pub(super) fn expression_from_qualified_name(
    value: &syntax::QualifiedName,
    source: &SourceFile,
    module: Option<ModuleId>,
) -> ExpressionChild {
    expression_child(qualified_expression_node(value, source, module))
}

pub(super) fn qualified_expression_node(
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

pub(super) fn expression_syntax_node(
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
            effect_args,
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
                effect_arguments: effect_args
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
        syntax::ExprKind::Try(try_expr) => node_with_state(
            AstNodeKind::TryExpression,
            NodeState::Expression(ExpressionData::TryExpression(TryExpressionData::new(
                block_child(block_node(&try_expr.body, source, module)),
                try_expr
                    .catches
                    .iter()
                    .map(|catch| catch_clause_node(catch, source, module))
                    .collect(),
                try_expr
                    .finally
                    .as_ref()
                    .map(|block| block_child(block_node(block, source, module))),
            ))),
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
                    syntax::QuotePart::Raw(raw) => QuotePartData::Raw(
                        super::super::RenderedText::from(source.slice(*raw).to_owned()),
                    ),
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

pub(super) fn template_node(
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

pub(super) fn interpolation_node(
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

pub(super) fn interpolation_child(node: AstNode) -> InterpolationChild {
    InterpolationChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed interpolation")
}

pub(super) fn arrow_function_node(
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
            with_effects: type_nodes(&value.with_effects, source, module),
            is_async: value.is_async,
            is_single_identifier,
        })),
        span,
        source,
        module,
    )
}

pub(super) fn match_arm_node(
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

pub(super) fn match_arm_child(node: AstNode) -> MatchArmChild {
    MatchArmChild::parse(BRIDGE, &RuntimeValue::ast(node)).expect("typed match arm")
}
