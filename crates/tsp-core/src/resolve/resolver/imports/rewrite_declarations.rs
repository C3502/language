//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn rewrite_linked_type_parameter(
        &self,
        parameter: &TypeParameter,
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> TypeParameter {
        TypeParameter {
            span: parameter.span,
            name: parameter.name.clone(),
            constraint: parameter.constraint.as_ref().map(|constraint| {
                self.rewrite_linked_type_node_with_parameters(constraint, module, type_parameters)
            }),
            default: parameter.default.as_ref().map(|default| {
                self.rewrite_linked_type_node_with_parameters(default, module, type_parameters)
            }),
        }
    }

    pub(in crate::resolve) fn rewrite_linked_parameters(
        &self,
        parameters: &[Parameter],
        module: &LinkedModule,
        type_parameters: &HashSet<String>,
    ) -> Vec<Parameter> {
        parameters
            .iter()
            .map(|parameter| Parameter {
                span: parameter.span,
                annotations: parameter.annotations.clone(),
                modifiers: parameter.modifiers.clone(),
                pattern: parameter.pattern.clone(),
                optional: parameter.optional,
                is_rest: parameter.is_rest,
                type_node: parameter.type_node.as_ref().map(|type_node| {
                    self.rewrite_linked_type_node_with_parameters(
                        type_node,
                        module,
                        type_parameters,
                    )
                }),
                default_value: parameter.default_value.clone(),
            })
            .collect()
    }

    pub(in crate::resolve) fn rewrite_linked_function(
        &self,
        function: &FunctionDeclaration,
        module: &LinkedModule,
    ) -> FunctionDeclaration {
        let type_parameters = function
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        FunctionDeclaration {
            span: function.span,
            annotations: function.annotations.clone(),
            name: function.name.clone(),
            type_parameters: function
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            parameters: self.rewrite_linked_parameters(
                &function.parameters,
                module,
                &type_parameters,
            ),
            return_type: function.return_type.as_ref().map(|type_node| {
                self.rewrite_linked_type_node_with_parameters(type_node, module, &type_parameters)
            }),
            body: function.body.clone(),
            is_async: function.is_async,
            is_generator: function.is_generator,
        }
    }

    pub(in crate::resolve) fn rewrite_linked_class(
        &self,
        class: &ClassDeclaration,
        module: &LinkedModule,
    ) -> ClassDeclaration {
        let type_parameters = class
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        ClassDeclaration {
            span: class.span,
            annotations: class.annotations.clone(),
            name: class.name.clone(),
            is_abstract: class.is_abstract,
            type_parameters: class
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            extends: class.extends.as_ref().map(|extends| match extends {
                ClassHeritage::Type(type_node) => {
                    ClassHeritage::Type(self.rewrite_linked_type_node_with_parameters(
                        type_node,
                        module,
                        &type_parameters,
                    ))
                }
                ClassHeritage::Expression(expression) => {
                    ClassHeritage::Expression(expression.clone())
                }
            }),
            implements: class
                .implements
                .iter()
                .map(|interface| {
                    self.rewrite_linked_type_node_with_parameters(
                        interface,
                        module,
                        &type_parameters,
                    )
                })
                .collect(),
            members: class
                .members
                .iter()
                .map(|member| {
                    let kind = match &member.kind {
                        ClassMemberKind::Field(field) => {
                            ClassMemberKind::Field(ClassFieldDeclaration {
                                span: field.span,
                                modifiers: field.modifiers.clone(),
                                name: field.name.clone(),
                                optional: field.optional,
                                type_node: field.type_node.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &type_parameters,
                                    )
                                }),
                                initializer: field.initializer.clone(),
                            })
                        }
                        ClassMemberKind::Method(method) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            ClassMemberKind::Method(ClassMethodDeclaration {
                                span: method.span,
                                modifiers: method.modifiers.clone(),
                                name: method.name.clone(),
                                type_parameters: method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &method.parameters,
                                    module,
                                    &parameters,
                                ),
                                return_type: method.return_type.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &parameters,
                                    )
                                }),
                                body: method.body.clone(),
                                is_async: method.is_async,
                                is_generator: method.is_generator,
                            })
                        }
                        ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                            let rewritten = ClassAccessorDeclaration {
                                span: accessor.span,
                                modifiers: accessor.modifiers.clone(),
                                name: accessor.name.clone(),
                                parameters: self.rewrite_linked_parameters(
                                    &accessor.parameters,
                                    module,
                                    &type_parameters,
                                ),
                                return_type: accessor.return_type.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &type_parameters,
                                    )
                                }),
                                body: accessor.body.clone(),
                                is_async: accessor.is_async,
                            };
                            if matches!(member.kind, ClassMemberKind::Getter(_)) {
                                ClassMemberKind::Getter(rewritten)
                            } else {
                                ClassMemberKind::Setter(rewritten)
                            }
                        }
                        ClassMemberKind::Constructor(constructor) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                constructor
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            ClassMemberKind::Constructor(ClassConstructorDeclaration {
                                span: constructor.span,
                                modifiers: constructor.modifiers.clone(),
                                type_parameters: constructor
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &constructor.parameters,
                                    module,
                                    &parameters,
                                ),
                                body: constructor.body.clone(),
                            })
                        }
                        ClassMemberKind::IndexSignature(signature) => {
                            ClassMemberKind::IndexSignature(IndexSignatureDeclaration {
                                span: signature.span,
                                readonly: signature.readonly,
                                parameter_name: signature.parameter_name.clone(),
                                parameter_type: self.rewrite_linked_type_node_with_parameters(
                                    &signature.parameter_type,
                                    module,
                                    &type_parameters,
                                ),
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &signature.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        ClassMemberKind::StaticBlock(block) => {
                            ClassMemberKind::StaticBlock(block.clone())
                        }
                    };
                    ClassMember {
                        span: member.span,
                        annotations: member.annotations.clone(),
                        kind,
                    }
                })
                .collect(),
        }
    }

    pub(in crate::resolve) fn rewrite_linked_interface(
        &self,
        interface: &InterfaceDeclaration,
        module: &LinkedModule,
    ) -> InterfaceDeclaration {
        let type_parameters = interface
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        InterfaceDeclaration {
            span: interface.span,
            annotations: interface.annotations.clone(),
            name: interface.name.clone(),
            type_parameters: interface
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            extends: interface
                .extends
                .iter()
                .map(|parent| {
                    self.rewrite_linked_type_node_with_parameters(parent, module, &type_parameters)
                })
                .collect(),
            members: interface
                .members
                .iter()
                .map(|member| {
                    let kind = match &member.kind {
                        InterfaceMemberKind::Field(field) => {
                            InterfaceMemberKind::Field(InterfaceFieldDeclaration {
                                span: field.span,
                                modifiers: field.modifiers.clone(),
                                name: field.name.clone(),
                                optional: field.optional,
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &field.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        InterfaceMemberKind::Method(method)
                        | InterfaceMemberKind::Getter(method)
                        | InterfaceMemberKind::Setter(method) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            let rewritten = InterfaceMethodDeclaration {
                                span: method.span,
                                name: method.name.clone(),
                                optional: method.optional,
                                type_parameters: method
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &method.parameters,
                                    module,
                                    &parameters,
                                ),
                                return_type: method.return_type.as_ref().map(|type_node| {
                                    self.rewrite_linked_type_node_with_parameters(
                                        type_node,
                                        module,
                                        &parameters,
                                    )
                                }),
                                body: method.body.clone(),
                                is_default: method.is_default,
                                is_async: method.is_async,
                                is_generator: method.is_generator,
                            };
                            match member.kind {
                                InterfaceMemberKind::Getter(_) => {
                                    InterfaceMemberKind::Getter(rewritten)
                                }
                                InterfaceMemberKind::Setter(_) => {
                                    InterfaceMemberKind::Setter(rewritten)
                                }
                                _ => InterfaceMemberKind::Method(rewritten),
                            }
                        }
                        InterfaceMemberKind::IndexSignature(signature) => {
                            InterfaceMemberKind::IndexSignature(IndexSignatureDeclaration {
                                span: signature.span,
                                readonly: signature.readonly,
                                parameter_name: signature.parameter_name.clone(),
                                parameter_type: self.rewrite_linked_type_node_with_parameters(
                                    &signature.parameter_type,
                                    module,
                                    &type_parameters,
                                ),
                                type_node: self.rewrite_linked_type_node_with_parameters(
                                    &signature.type_node,
                                    module,
                                    &type_parameters,
                                ),
                            })
                        }
                        InterfaceMemberKind::CallSignature(signature)
                        | InterfaceMemberKind::ConstructSignature(signature) => {
                            let mut parameters = type_parameters.clone();
                            parameters.extend(
                                signature
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.name.clone()),
                            );
                            let rewritten = InterfaceCallSignature {
                                span: signature.span,
                                type_parameters: signature
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| {
                                        self.rewrite_linked_type_parameter(
                                            parameter,
                                            module,
                                            &parameters,
                                        )
                                    })
                                    .collect(),
                                parameters: self.rewrite_linked_parameters(
                                    &signature.parameters,
                                    module,
                                    &parameters,
                                ),
                                return_type: self.rewrite_linked_type_node_with_parameters(
                                    &signature.return_type,
                                    module,
                                    &parameters,
                                ),
                            };
                            if matches!(member.kind, InterfaceMemberKind::CallSignature(_)) {
                                InterfaceMemberKind::CallSignature(rewritten)
                            } else {
                                InterfaceMemberKind::ConstructSignature(rewritten)
                            }
                        }
                    };
                    InterfaceMember {
                        span: member.span,
                        annotations: member.annotations.clone(),
                        kind,
                    }
                })
                .collect(),
        }
    }

    pub(in crate::resolve) fn rewrite_linked_enum(
        &self,
        enum_declaration: &EnumDeclaration,
        module: &LinkedModule,
        category: EnumCategory,
    ) -> EnumDeclaration {
        let type_parameters = enum_declaration
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        let mut declaration = enum_declaration.clone();
        for parameter in &mut declaration.type_parameters {
            *parameter = self.rewrite_linked_type_parameter(parameter, module, &type_parameters);
        }
        for member in &mut declaration.members {
            if category == EnumCategory::Tagged {
                for field in member.fields.iter_mut().flatten() {
                    field.type_node = self.rewrite_linked_type_node_with_parameters(
                        &field.type_node,
                        module,
                        &type_parameters,
                    );
                }
            }
        }
        declaration
    }

    pub(in crate::resolve) fn rewrite_linked_type_alias(
        &self,
        alias: &TypeAliasDeclaration,
        module: &LinkedModule,
    ) -> TypeAliasDeclaration {
        let type_parameters = alias
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone())
            .collect::<HashSet<_>>();
        TypeAliasDeclaration {
            span: alias.span,
            annotations: alias.annotations.clone(),
            name: alias.name.clone(),
            type_parameters: alias
                .type_parameters
                .iter()
                .map(|parameter| {
                    self.rewrite_linked_type_parameter(parameter, module, &type_parameters)
                })
                .collect(),
            return_type: alias.return_type.as_ref().map(|type_node| {
                self.rewrite_linked_type_node_with_parameters(type_node, module, &type_parameters)
            }),
            body: match &alias.body {
                TypeAliasBody::Alias(type_node) => {
                    TypeAliasBody::Alias(self.rewrite_linked_type_node_with_parameters(
                        type_node,
                        module,
                        &type_parameters,
                    ))
                }
                TypeAliasBody::Computation(block) => TypeAliasBody::Computation(
                    self.rewrite_linked_type_computation_block(block, module, &type_parameters),
                ),
            },
        }
    }
}
