//! Macros: quote substitution.

use super::*;

#[derive(Debug, Clone)]
pub(super) struct MacroQuoteInterpolation {
    pub(super) span: Span,
    pub(super) is_spread: bool,
    pub(super) value: Option<MacroValue>,
}

pub(super) fn take_single_interpolation(
    interpolations: &mut [MacroQuoteInterpolation],
    span: Span,
) -> MacroResult<Option<MacroValue>> {
    let Some(interpolation) = interpolations.iter_mut().find(|item| item.span == span) else {
        return Ok(None);
    };
    if interpolation.is_spread {
        return Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            "a spread quote interpolation is only valid in a node list position",
        ));
    }
    interpolation.value.take().map(Some).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-quote-interpolation",
            "a quote interpolation cannot be used more than once",
        )
    })
}

pub(super) fn take_spread_interpolation(
    interpolations: &mut [MacroQuoteInterpolation],
    span: Span,
) -> MacroResult<Option<MacroValue>> {
    let Some(interpolation) = interpolations.iter_mut().find(|item| item.span == span) else {
        return Ok(None);
    };
    if !interpolation.is_spread {
        return Ok(None);
    }
    interpolation.value.take().map(Some).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-quote-interpolation",
            "a quote interpolation cannot be used more than once",
        )
    })
}

pub(super) fn ensure_interpolations_consumed(
    interpolations: &[MacroQuoteInterpolation],
) -> MacroResult<()> {
    if let Some(interpolation) = interpolations
        .iter()
        .find(|interpolation| interpolation.value.is_some())
    {
        return Err(MacroError::new(
            interpolation.span,
            "macro-quote-interpolation",
            "a quote interpolation was not inserted in a valid AST position",
        ));
    }
    Ok(())
}

pub(super) fn substitute_quote_node(
    node: QuoteNode,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<MacroNode> {
    let result = match node {
        QuoteNode::SourceFile(source_file) => {
            let source_file = *source_file;
            MacroNode::SourceFile(Box::new(SourceFile {
                span: source_file.span,
                statements: substitute_statement_list(source_file.statements, interpolations)?,
                kind: source_file.kind,
                ambient_spans: source_file.ambient_spans,
                quote_modules: source_file.quote_modules,
            }))
        }
        QuoteNode::Type(type_node) => {
            MacroNode::Type(Box::new(substitute_type_node(type_node, interpolations)?))
        }
        QuoteNode::Statement(statement) => {
            MacroNode::Statement(Box::new(substitute_statement(*statement, interpolations)?))
        }
        QuoteNode::Expression(expression) => MacroNode::Expression(Box::new(
            substitute_expression(*expression, interpolations)?,
        )),
        QuoteNode::Pattern(pattern) => {
            MacroNode::Pattern(substitute_pattern(pattern, interpolations)?)
        }
        QuoteNode::Identifier(identifier) => {
            MacroNode::Identifier(substitute_identifier(identifier, interpolations)?)
        }
        QuoteNode::Annotation(annotation) => {
            MacroNode::Annotation(substitute_annotation(annotation, interpolations)?)
        }
    };
    ensure_interpolations_consumed(interpolations)?;
    Ok(result)
}

pub(super) fn substitute_statement_list(
    statements: Vec<Statement>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<Statement>> {
    let mut result = Vec::with_capacity(statements.len());
    for statement in statements {
        if let Some(value) = take_spread_interpolation(interpolations, statement.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    statement.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of AST nodes",
                ));
            };
            for value in values {
                result.push(value_to_statement(value, statement.span)?);
            }
        } else {
            result.push(substitute_statement(statement, interpolations)?);
        }
    }
    Ok(result)
}

pub(super) fn substitute_class_member_list(
    members: Vec<ClassMember>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<ClassMember>> {
    let mut result = Vec::with_capacity(members.len());
    for member in members {
        if let Some(value) = take_spread_interpolation(interpolations, member.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    member.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of class members",
                ));
            };
            for value in values {
                result.push(value_to_class_member(value, member.span)?);
            }
        } else {
            result.push(substitute_class_member(member, interpolations)?);
        }
    }
    Ok(result)
}

pub(super) fn substitute_interface_body(
    interface: &mut InterfaceDeclaration,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<()> {
    let members = std::mem::take(&mut interface.members);
    let mut result = Vec::with_capacity(members.len());
    for member in members {
        let span = member.span;
        if let Some(value) = take_spread_interpolation(interpolations, span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of interface members",
                ));
            };
            let annotations = substitute_annotations(member.annotations, interpolations)?;
            for value in values {
                let mut member = value_to_interface_member(value, span)?;
                if !annotations.is_empty() {
                    let mut annotations = annotations.clone();
                    annotations.append(&mut member.annotations);
                    member.annotations = annotations;
                }
                result.push(member);
            }
        } else {
            result.push(substitute_interface_member(member, interpolations)?);
        }
    }
    interface.members = result;
    Ok(())
}

pub(super) fn substitute_parameter_list(
    parameters: Vec<Parameter>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<Parameter>> {
    let mut result = Vec::with_capacity(parameters.len());
    for parameter in parameters {
        if let Some(value) = take_spread_interpolation(interpolations, parameter.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    parameter.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of parameters",
                ));
            };
            for value in values {
                result.push(value_to_parameter(value, parameter.span)?);
            }
        } else {
            result.push(substitute_parameter(parameter, interpolations)?);
        }
    }
    Ok(result)
}

pub(super) fn substitute_type_list(
    types: Vec<TypeNode>,
    interpolations: &mut [MacroQuoteInterpolation],
) -> MacroResult<Vec<TypeNode>> {
    let mut result = Vec::with_capacity(types.len());
    for type_node in types {
        if let Some(value) = take_spread_interpolation(interpolations, type_node.span)? {
            let MacroValue::Array(values) = value else {
                return Err(MacroError::new(
                    type_node.span,
                    "macro-quote-interpolation",
                    "a spread quote interpolation requires an array of type nodes",
                ));
            };
            for value in values {
                result.push(value_to_type_node(value, type_node.span)?);
            }
        } else {
            result.push(substitute_type_node(type_node, interpolations)?);
        }
    }
    Ok(result)
}

pub(super) fn value_to_statement(value: MacroValue, span: Span) -> MacroResult<Statement> {
    match value {
        MacroValue::Node(MacroNode::Statement(statement)) => Ok(*statement),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a statement list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_class_member(value: MacroValue, span: Span) -> MacroResult<ClassMember> {
    match value {
        MacroValue::Node(MacroNode::ClassMember(member)) => Ok(member),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a class-member list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_interface_member(
    value: MacroValue,
    span: Span,
) -> MacroResult<InterfaceMember> {
    match value {
        MacroValue::Node(MacroNode::InterfaceMember(member)) => Ok(member),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an interface-member list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_parameter(value: MacroValue, span: Span) -> MacroResult<Parameter> {
    match value {
        MacroValue::Node(MacroNode::Parameter(parameter)) => Ok(parameter),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a parameter list interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_expression(value: MacroValue, span: Span) -> MacroResult<Expression> {
    match value {
        MacroValue::Node(MacroNode::Expression(expression)) => Ok(*expression),
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(Expression {
            span: identifier.span,
            kind: ExpressionKind::Identifier(identifier),
        }),
        MacroValue::Node(MacroNode::Type(type_node)) => {
            let TypeNodeKind::Literal(literal) = type_node.kind else {
                return Err(MacroError::new(
                    span,
                    "macro-quote-interpolation",
                    "an expression interpolation cannot contain a non-literal type node",
                ));
            };
            let kind = match literal {
                TypeLiteral::String(string) => ExpressionKind::StringLiteral(string),
                TypeLiteral::Int(number) => ExpressionKind::IntLiteral(number),
                TypeLiteral::Float(bigint) => ExpressionKind::FloatLiteral(bigint),
                TypeLiteral::Boolean(boolean) => ExpressionKind::BooleanLiteral(boolean),
                TypeLiteral::Null => ExpressionKind::NullLiteral,
                TypeLiteral::Undefined => ExpressionKind::UndefinedLiteral,
            };
            Ok(Expression {
                span: type_node.span,
                kind,
            })
        }
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an expression interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_identifier(value: MacroValue, span: Span) -> MacroResult<Identifier> {
    match value {
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(identifier),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an identifier interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_type_node(value: MacroValue, span: Span) -> MacroResult<TypeNode> {
    match value {
        MacroValue::Node(MacroNode::Type(type_node)) => Ok(*type_node),
        MacroValue::Node(MacroNode::Expression(expression)) => {
            let literal = match expression.kind {
                ExpressionKind::StringLiteral(string) => TypeLiteral::String(string),
                ExpressionKind::IntLiteral(number) => TypeLiteral::Int(number),
                ExpressionKind::FloatLiteral(bigint) => TypeLiteral::Float(bigint),
                ExpressionKind::BooleanLiteral(boolean) => TypeLiteral::Boolean(boolean),
                ExpressionKind::NullLiteral => TypeLiteral::Null,
                ExpressionKind::UndefinedLiteral => TypeLiteral::Undefined,
                _ => {
                    return Err(MacroError::new(
                        span,
                        "macro-quote-interpolation",
                        "a type interpolation cannot contain a non-literal expression",
                    ));
                }
            };
            Ok(TypeNode {
                span: expression.span,
                kind: TypeNodeKind::Literal(literal),
            })
        }
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a type interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_pattern(value: MacroValue, span: Span) -> MacroResult<Pattern> {
    match value {
        MacroValue::Node(MacroNode::Pattern(pattern)) => Ok(pattern),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "a pattern interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn value_to_annotation(value: MacroValue, span: Span) -> MacroResult<Annotation> {
    match value {
        MacroValue::Node(MacroNode::Annotation(annotation)) => Ok(annotation),
        other => Err(MacroError::new(
            span,
            "macro-quote-interpolation",
            format!(
                "an annotation interpolation cannot contain {}",
                other.type_description()
            ),
        )),
    }
}
