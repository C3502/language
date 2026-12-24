//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn rewrite_linked_type_computation_block(
        &self,
        block: &TypeComputationBlock,
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> TypeComputationBlock {
        TypeComputationBlock {
            span: block.span,
            statements: block
                .statements
                .iter()
                .map(|statement| {
                    self.rewrite_linked_type_computation_statement(
                        statement,
                        module,
                        type_parameters,
                    )
                })
                .collect(),
        }
    }

    pub(in crate::resolve) fn rewrite_linked_type_computation_statement(
        &self,
        statement: &TypeComputationStatement,
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> TypeComputationStatement {
        match statement {
            TypeComputationStatement::TypeAlias(alias) => {
                let mut parameters = type_parameters.clone();
                for parameter in &alias.type_parameters {
                    parameters.insert(parameter.name.name.clone());
                }
                let body = alias.alias_type().cloned().unwrap_or_else(|| TypeNode {
                    span: alias.span,
                    kind: TypeNodeKind::Named {
                        name: Identifier::new(alias.span, "unknown"),
                        arguments: Vec::new(),
                    },
                });
                TypeComputationStatement::TypeAlias(TypeAliasDeclaration {
                    span: alias.span,
                    annotations: alias.annotations.clone(),
                    name: alias.name.clone(),
                    type_parameters: alias
                        .type_parameters
                        .iter()
                        .map(|parameter| {
                            self.rewrite_linked_type_parameter(parameter, module, &parameters)
                        })
                        .collect(),
                    return_type: None,
                    body: TypeAliasBody::Alias(self.rewrite_linked_type_node_with_parameters(
                        &body,
                        module,
                        &parameters,
                    )),
                })
            }
            TypeComputationStatement::Return(return_type) => {
                TypeComputationStatement::Return(TypeReturnDeclaration {
                    span: return_type.span,
                    type_node: self.rewrite_linked_type_node_with_parameters(
                        &return_type.type_node,
                        module,
                        type_parameters,
                    ),
                })
            }
            TypeComputationStatement::If(if_statement) => {
                TypeComputationStatement::If(TypeComputationIfStatement {
                    span: if_statement.span,
                    condition: self.rewrite_linked_type_node_with_parameters(
                        &if_statement.condition,
                        module,
                        type_parameters,
                    ),
                    then_branch: self.rewrite_linked_type_computation_block(
                        &if_statement.then_branch,
                        module,
                        type_parameters,
                    ),
                    else_branch: if_statement.else_branch.as_ref().map(|branch| {
                        Box::new(self.rewrite_linked_type_computation_statement(
                            branch,
                            module,
                            type_parameters,
                        ))
                    }),
                })
            }
            TypeComputationStatement::Block(block) => TypeComputationStatement::Block(
                self.rewrite_linked_type_computation_block(block, module, type_parameters),
            ),
        }
    }

    pub(in crate::resolve) fn rewrite_linked_expression(
        &self,
        expression: &Expression,
    ) -> Option<Expression> {
        let kind = match &expression.kind {
            ExpressionKind::IntLiteral(value) => ExpressionKind::IntLiteral(value.clone()),
            ExpressionKind::StringLiteral(value) => ExpressionKind::StringLiteral(value.clone()),
            ExpressionKind::FloatLiteral(value) => ExpressionKind::FloatLiteral(value.clone()),
            ExpressionKind::BooleanLiteral(value) => ExpressionKind::BooleanLiteral(*value),
            ExpressionKind::NullLiteral => ExpressionKind::NullLiteral,
            ExpressionKind::UndefinedLiteral => ExpressionKind::UndefinedLiteral,
            ExpressionKind::Template(template) => ExpressionKind::Template(template.clone()),
            ExpressionKind::ArrayLiteral(elements) => ExpressionKind::ArrayLiteral(
                elements
                    .iter()
                    .map(|element| match element {
                        ArrayElement::Expression(inner) => self
                            .rewrite_linked_expression(inner)
                            .map(ArrayElement::Expression),
                        ArrayElement::Spread(spread) => Some(ArrayElement::Spread(SpreadElement {
                            span: spread.span,
                            argument: Box::new(self.rewrite_linked_expression(&spread.argument)?),
                        })),
                        ArrayElement::Hole => Some(ArrayElement::Hole),
                    })
                    .collect::<Option<Vec<_>>>()?,
            ),
            ExpressionKind::Parenthesized(inner) => {
                ExpressionKind::Parenthesized(Box::new(self.rewrite_linked_expression(inner)?))
            }
            _ => return None,
        };
        Some(Expression {
            span: expression.span,
            kind,
        })
    }
}
