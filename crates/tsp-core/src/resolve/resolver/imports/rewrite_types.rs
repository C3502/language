//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn rewrite_linked_type_node_with_parameters(
        &self,
        type_node: &TypeNode,
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> TypeNode {
        let kind = match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| {
                        self.rewrite_linked_type_node_with_parameters(
                            argument,
                            module,
                            type_parameters,
                        )
                    })
                    .collect::<Vec<_>>();
                let mut name = name.clone();
                if name.quote_origin.is_some() {
                    name.name = self
                        .quote_type_canonical(&name, &[], module)
                        .unwrap_or_else(|| format!("\0{}\0", name.name));
                    name.quote_origin = None;
                } else if !type_parameters.contains(&name.name) {
                    let segments = std::slice::from_ref(&name.name);
                    match self.linked_declaration_type_reference(module, type_node.span, segments) {
                        Some(ty) => {
                            if let Some(canonical) = ty.canonical() {
                                name.name = canonical.to_owned();
                            }
                        }
                        None if stdlib::PRELUDE_VALUES.contains(&name.name.as_str()) => {
                            name.name = core_std_origin(&name.name);
                        }
                        None => {}
                    }
                }
                TypeNodeKind::Named { name, arguments }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| {
                        self.rewrite_linked_type_node_with_parameters(
                            argument,
                            module,
                            type_parameters,
                        )
                    })
                    .collect::<Vec<_>>();
                if let Some(root) = name
                    .segments
                    .first()
                    .filter(|root| root.quote_origin.is_some())
                {
                    let suffix = name
                        .segments
                        .iter()
                        .skip(1)
                        .map(|segment| segment.name.clone())
                        .collect::<Vec<_>>();
                    let canonical = self
                        .quote_type_canonical(root, &suffix, module)
                        .unwrap_or_else(|| format!("\0{}\0", entity_name_key(name)));
                    return TypeNode {
                        span: type_node.span,
                        kind: TypeNodeKind::Named {
                            name: Identifier::new(name.span, canonical),
                            arguments,
                        },
                    };
                }
                let segments = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.clone())
                    .collect::<Vec<_>>();
                if !segments
                    .first()
                    .is_some_and(|segment| type_parameters.contains(segment))
                {
                    let ty =
                        self.linked_declaration_type_reference(module, type_node.span, &segments);
                    if let Some(ty) = ty {
                        if let Some(canonical) = ty.canonical() {
                            return TypeNode {
                                span: type_node.span,
                                kind: TypeNodeKind::Named {
                                    name: Identifier::new(name.span, canonical),
                                    arguments,
                                },
                            };
                        }
                    }
                }
                TypeNodeKind::Qualified {
                    name: name.clone(),
                    arguments,
                }
            }
            TypeNodeKind::Array(inner) => TypeNodeKind::Array(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => TypeNodeKind::IndexedAccess {
                object_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    object_type,
                    module,
                    type_parameters,
                )),
                index_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    index_type,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Readonly(inner) => TypeNodeKind::Readonly(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::Tuple(items) => TypeNodeKind::Tuple(
                items
                    .iter()
                    .map(|item| {
                        self.rewrite_linked_type_node_with_parameters(item, module, type_parameters)
                    })
                    .collect(),
            ),
            TypeNodeKind::Union(items) => TypeNodeKind::Union(
                items
                    .iter()
                    .map(|item| {
                        self.rewrite_linked_type_node_with_parameters(item, module, type_parameters)
                    })
                    .collect(),
            ),
            TypeNodeKind::Intersection(items) => TypeNodeKind::Intersection(
                items
                    .iter()
                    .map(|item| {
                        self.rewrite_linked_type_node_with_parameters(item, module, type_parameters)
                    })
                    .collect(),
            ),
            TypeNodeKind::Optional(inner) => TypeNodeKind::Optional(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::Rest(inner) => TypeNodeKind::Rest(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::NamedTupleElement {
                name,
                optional,
                type_node,
            } => TypeNodeKind::NamedTupleElement {
                name: name.clone(),
                optional: *optional,
                type_node: Box::new(self.rewrite_linked_type_node_with_parameters(
                    type_node,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Parenthesized(inner) => TypeNodeKind::Parenthesized(Box::new(
                self.rewrite_linked_type_node_with_parameters(inner, module, type_parameters),
            )),
            TypeNodeKind::Infer { name, constraint } => TypeNodeKind::Infer {
                name: name.clone(),
                constraint: constraint.as_ref().map(|constraint| {
                    Box::new(self.rewrite_linked_type_node_with_parameters(
                        constraint,
                        module,
                        type_parameters,
                    ))
                }),
            },
            TypeNodeKind::Function(function) => {
                let mut parameters = type_parameters.clone();
                parameters.extend(
                    function
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.name.clone()),
                );
                TypeNodeKind::Function(TypeFunction {
                    type_parameters: function
                        .type_parameters
                        .iter()
                        .map(|parameter| {
                            self.rewrite_linked_type_parameter(parameter, module, &parameters)
                        })
                        .collect(),
                    parameters: function
                        .parameters
                        .iter()
                        .map(|parameter| TypeFunctionParameter {
                            span: parameter.span,
                            name: parameter.name.clone(),
                            type_node: self.rewrite_linked_type_node_with_parameters(
                                &parameter.type_node,
                                module,
                                &parameters,
                            ),
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        })
                        .collect(),
                    type_node: Box::new(self.rewrite_linked_type_node_with_parameters(
                        &function.type_node,
                        module,
                        &parameters,
                    )),
                    is_construct: function.is_construct,
                })
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => TypeNodeKind::Conditional {
                check_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    check_type,
                    module,
                    type_parameters,
                )),
                extends_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    extends_type,
                    module,
                    type_parameters,
                )),
                true_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    true_type,
                    module,
                    type_parameters,
                )),
                false_type: Box::new(self.rewrite_linked_type_node_with_parameters(
                    false_type,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Comparison {
                left,
                operator,
                right,
            } => TypeNodeKind::Comparison {
                left: Box::new(self.rewrite_linked_type_node_with_parameters(
                    left,
                    module,
                    type_parameters,
                )),
                operator: *operator,
                right: Box::new(self.rewrite_linked_type_node_with_parameters(
                    right,
                    module,
                    type_parameters,
                )),
            },
            TypeNodeKind::Match(match_expression) => TypeNodeKind::Match(TypeMatchExpression {
                span: match_expression.span,
                subject: Box::new(self.rewrite_linked_type_node_with_parameters(
                    &match_expression.subject,
                    module,
                    type_parameters,
                )),
                arms: match_expression
                    .arms
                    .iter()
                    .map(|arm| TypeMatchArm {
                        span: arm.span,
                        pattern: self.rewrite_linked_type_node_with_parameters(
                            &arm.pattern,
                            module,
                            type_parameters,
                        ),
                        guard: arm.guard.as_ref().map(|guard| {
                            self.rewrite_linked_type_node_with_parameters(
                                guard,
                                module,
                                type_parameters,
                            )
                        }),
                        body: match &arm.body {
                            TypeMatchArmBody::Type(type_node) => TypeMatchArmBody::Type(
                                self.rewrite_linked_type_node_with_parameters(
                                    type_node,
                                    module,
                                    type_parameters,
                                ),
                            ),
                            TypeMatchArmBody::Block(block) => {
                                TypeMatchArmBody::Block(TypeMatchBlock {
                                    span: block.span,
                                    statements: block
                                        .statements
                                        .iter()
                                        .map(|statement| match statement {
                                            TypeMatchBlockStatement::Yield { span, type_node } => {
                                                TypeMatchBlockStatement::Yield {
                                                    span: *span,
                                                    type_node: self
                                                        .rewrite_linked_type_node_with_parameters(
                                                            type_node,
                                                            module,
                                                            type_parameters,
                                                        ),
                                                }
                                            }
                                            TypeMatchBlockStatement::Return { span, type_node } => {
                                                TypeMatchBlockStatement::Return {
                                                    span: *span,
                                                    type_node: self
                                                        .rewrite_linked_type_node_with_parameters(
                                                            type_node,
                                                            module,
                                                            type_parameters,
                                                        ),
                                                }
                                            }
                                            TypeMatchBlockStatement::Expression {
                                                span,
                                                type_node,
                                                has_semicolon,
                                            } => TypeMatchBlockStatement::Expression {
                                                span: *span,
                                                type_node: self
                                                    .rewrite_linked_type_node_with_parameters(
                                                        type_node,
                                                        module,
                                                        type_parameters,
                                                    ),
                                                has_semicolon: *has_semicolon,
                                            },
                                        })
                                        .collect(),
                                })
                            }
                        },
                    })
                    .collect(),
            }),
            TypeNodeKind::Wildcard
            | TypeNodeKind::Literal(_)
            | TypeNodeKind::TypeQuery(_)
            | TypeNodeKind::Object(_)
            | TypeNodeKind::Mapped(_)
            | TypeNodeKind::TemplateLiteral(_) => type_node.kind.clone(),
        };
        TypeNode {
            span: type_node.span,
            kind,
        }
    }
}
