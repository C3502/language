//! Resolver types: linked types.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn linked_semantic_type(
        &self,
        type_id: usize,
    ) -> Option<LinkedSemanticType> {
        self.linked_semantic_type_inner(type_id, &mut HashSet::new(), &[])
    }

    pub(in crate::resolve) fn linked_semantic_name(&self, name: String) -> String {
        if name.contains("::") {
            return name;
        }
        self.linked_imports
            .as_ref()
            .and_then(|imports| imports.project.module(&imports.current))
            .and_then(|module| linked_type_canonical(&module.locals, &name))
            .unwrap_or(name)
    }

    pub(in crate::resolve) fn linked_semantic_type_inner(
        &self,
        type_id: usize,
        visiting: &mut HashSet<usize>,
        binders: &[usize],
    ) -> Option<LinkedSemanticType> {
        if !visiting.insert(type_id) {
            return Some(LinkedSemanticType::Unknown);
        }
        let static_type = self.types.get(type_id)?.clone();
        let linked = match static_type {
            StaticType::This(bound) => LinkedSemanticType::This(match bound {
                Some(bound) => Some(Box::new(
                    self.linked_semantic_type_inner(bound, visiting, binders)?,
                )),
                None => None,
            }),
            StaticType::Unknown => LinkedSemanticType::Unknown,
            StaticType::TypeParameter { .. } => {
                binders.iter().position(|&bound| bound == type_id).map_or(
                    LinkedSemanticType::Unknown,
                    LinkedSemanticType::BoundParameter,
                )
            }
            StaticType::Never => LinkedSemanticType::Never,
            StaticType::Void => LinkedSemanticType::Void,
            StaticType::Object => LinkedSemanticType::Object,
            StaticType::Namespace(name) => LinkedSemanticType::Namespace(name),
            StaticType::Function { signatures } => {
                let mut linked_signatures = Vec::with_capacity(signatures.len());
                for signature in signatures {
                    let mut scoped_binders = binders.to_vec();
                    scoped_binders.extend(
                        signature
                            .type_parameters
                            .iter()
                            .map(|formal| formal.type_id),
                    );
                    let binders = scoped_binders.as_slice();
                    let mut parameters = Vec::with_capacity(signature.parameters.len());
                    for parameter in signature.parameters {
                        parameters.push(LinkedSemanticFunctionParameter {
                            type_id: self.linked_semantic_type_inner(
                                parameter.type_id,
                                visiting,
                                binders,
                            )?,
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        });
                    }
                    let type_parameters =
                        signature
                            .type_parameters
                            .iter()
                            .map(|parameter| {
                                Some(LinkedSemanticTypeParameter {
                                    name: self.display_static_type(parameter.type_id),
                                    descriptor: self
                                        .runtime_type_parameters
                                        .get(&parameter.type_id)
                                        .cloned(),
                                    constraint: match parameter.constraint {
                                        Some(constraint) => Some(self.linked_semantic_type_inner(
                                            constraint, visiting, binders,
                                        )?),
                                        None => None,
                                    },
                                    default: match parameter.default {
                                        Some(default) => Some(self.linked_semantic_type_inner(
                                            default, visiting, binders,
                                        )?),
                                        None => None,
                                    },
                                })
                            })
                            .collect::<Option<Vec<_>>>()?;
                    linked_signatures.push(LinkedSemanticFunctionSignature {
                        type_parameters,
                        parameters,
                        return_type: self.linked_semantic_type_inner(
                            signature.return_type,
                            visiting,
                            binders,
                        )?,
                        is_construct: signature.is_construct,
                        constructor_owner: signature
                            .constructor_owner
                            .map(|name| self.linked_semantic_name(name)),
                    });
                }
                LinkedSemanticType::Function {
                    signatures: linked_signatures,
                }
            }
            StaticType::Tuple(elements) => LinkedSemanticType::Tuple(
                elements
                    .into_iter()
                    .map(|element| self.linked_semantic_type_inner(element, visiting, binders))
                    .collect::<Option<Vec<_>>>()?,
            ),
            StaticType::ReadonlyTuple(elements) => LinkedSemanticType::ReadonlyTuple(
                elements
                    .into_iter()
                    .map(|element| self.linked_semantic_type_inner(element, visiting, binders))
                    .collect::<Option<Vec<_>>>()?,
            ),
            StaticType::Array(element) => LinkedSemanticType::Array(Box::new(
                self.linked_semantic_type_inner(element, visiting, binders)?,
            )),
            StaticType::ReadonlyArray(element) => LinkedSemanticType::ReadonlyArray(Box::new(
                self.linked_semantic_type_inner(element, visiting, binders)?,
            )),
            StaticType::Promise { value, error } => LinkedSemanticType::Promise {
                value: Box::new(self.linked_semantic_type_inner(value, visiting, binders)?),
                error: Box::new(self.linked_semantic_type_inner(error, visiting, binders)?),
            },
            StaticType::Class(name) => LinkedSemanticType::Class(self.linked_semantic_name(name)),
            StaticType::GenericClass { name, arguments } => LinkedSemanticType::GenericClass {
                name: self.linked_semantic_name(name),
                arguments: arguments
                    .into_iter()
                    .map(|argument| self.linked_semantic_type_inner(argument, visiting, binders))
                    .collect::<Option<Vec<_>>>()?,
            },
            StaticType::Interface(name) => {
                LinkedSemanticType::Interface(self.linked_semantic_name(name))
            }
            StaticType::GenericInterface { name, arguments } => {
                LinkedSemanticType::GenericInterface {
                    name: self.linked_semantic_name(name),
                    arguments: arguments
                        .into_iter()
                        .map(|argument| {
                            self.linked_semantic_type_inner(argument, visiting, binders)
                        })
                        .collect::<Option<Vec<_>>>()?,
                }
            }
            StaticType::Intersection(members) => LinkedSemanticType::Intersection(
                members
                    .into_iter()
                    .map(|member| self.linked_semantic_type_inner(member, visiting, binders))
                    .collect::<Option<Vec<_>>>()?,
            ),
            StaticType::Union(members) => LinkedSemanticType::Union(
                members
                    .into_iter()
                    .map(|member| self.linked_semantic_type_inner(member, visiting, binders))
                    .collect::<Option<Vec<_>>>()?,
            ),
            StaticType::Boolean => LinkedSemanticType::Boolean,
            StaticType::Int => LinkedSemanticType::Int,
            StaticType::String => LinkedSemanticType::String,
            StaticType::Float => LinkedSemanticType::Float,
            StaticType::Symbol => LinkedSemanticType::Symbol,
            StaticType::Null => LinkedSemanticType::Null,
            StaticType::Undefined => LinkedSemanticType::Undefined,
            StaticType::Literal(literal) => LinkedSemanticType::Literal(match literal {
                StaticLiteral::Int(value) => LinkedSemanticLiteral::Int(value),
                StaticLiteral::String(value) => LinkedSemanticLiteral::String(value),
                StaticLiteral::Boolean(value) => LinkedSemanticLiteral::Boolean(value),
                StaticLiteral::Float(value) => LinkedSemanticLiteral::Float(value),
            }),
            StaticType::Enum(name) => LinkedSemanticType::Enum(self.linked_semantic_name(name)),
            StaticType::GenericEnum { name, arguments } => LinkedSemanticType::GenericEnum {
                name: self.linked_semantic_name(name),
                arguments: arguments
                    .into_iter()
                    .map(|argument| self.linked_semantic_type_inner(argument, visiting, binders))
                    .collect::<Option<Vec<_>>>()?,
            },
            StaticType::EnumMember { enum_name, member } => LinkedSemanticType::EnumMember {
                enum_name: self.linked_semantic_name(enum_name),
                member,
            },
            StaticType::Structural(_) => LinkedSemanticType::Object,
        };
        visiting.remove(&type_id);
        Some(linked)
    }

    pub(in crate::resolve) fn intern_linked_semantic_type(
        &mut self,
        linked: &LinkedSemanticType,
    ) -> usize {
        self.intern_linked_semantic_type_in_scope(linked, &[])
    }

    pub(in crate::resolve) fn intern_linked_semantic_type_in_scope(
        &mut self,
        linked: &LinkedSemanticType,
        binders: &[usize],
    ) -> usize {
        match linked {
            LinkedSemanticType::BoundParameter(index) => binders[*index],
            LinkedSemanticType::This(bound) => {
                let bound = bound
                    .as_ref()
                    .map(|bound| self.intern_linked_semantic_type_in_scope(bound, binders));
                self.intern_type(StaticType::This(bound))
            }
            LinkedSemanticType::Unknown => self.intern_type(StaticType::Unknown),
            LinkedSemanticType::Never => self.intern_type(StaticType::Never),
            LinkedSemanticType::Void => self.intern_type(StaticType::Void),
            LinkedSemanticType::Object => self.intern_type(StaticType::Object),
            LinkedSemanticType::Namespace(name) => {
                self.intern_type(StaticType::Namespace(name.clone()))
            }
            LinkedSemanticType::Function { signatures } => {
                let signatures = signatures
                    .iter()
                    .map(|signature| {
                        let ids: Vec<_> = signature
                            .type_parameters
                            .iter()
                            .map(|formal| {
                                let id = self.fresh_type_parameter(&formal.name);
                                if let Some(slot) = &formal.descriptor {
                                    self.runtime_type_parameters.insert(id, slot.clone());
                                }
                                id
                            })
                            .collect();
                        let mut scoped_binders = binders.to_vec();
                        scoped_binders.extend(&ids);
                        let binders = scoped_binders.as_slice();
                        StaticFunctionSignature {
                            type_parameters: signature
                                .type_parameters
                                .iter()
                                .zip(ids)
                                .map(|(formal, type_id)| StaticTypeParameter {
                                    type_id,
                                    constraint: formal.constraint.as_ref().map(|ty| {
                                        self.intern_linked_semantic_type_in_scope(ty, binders)
                                    }),
                                    default: formal.default.as_ref().map(|ty| {
                                        self.intern_linked_semantic_type_in_scope(ty, binders)
                                    }),
                                })
                                .collect(),
                            parameters: signature
                                .parameters
                                .iter()
                                .map(|parameter| StaticFunctionParameter {
                                    type_id: self.intern_linked_semantic_type_in_scope(
                                        &parameter.type_id,
                                        binders,
                                    ),
                                    optional: parameter.optional,
                                    is_rest: parameter.is_rest,
                                })
                                .collect(),
                            return_type: self.intern_linked_semantic_type_in_scope(
                                &signature.return_type,
                                binders,
                            ),
                            is_construct: signature.is_construct,
                            constructor_owner: signature.constructor_owner.clone(),
                        }
                    })
                    .collect();
                self.intern_type(StaticType::Function { signatures })
            }
            LinkedSemanticType::Tuple(elements) => {
                let elements = elements
                    .iter()
                    .map(|element| self.intern_linked_semantic_type_in_scope(element, binders))
                    .collect();
                self.intern_type(StaticType::Tuple(elements))
            }
            LinkedSemanticType::ReadonlyTuple(elements) => {
                let elements = elements
                    .iter()
                    .map(|element| self.intern_linked_semantic_type_in_scope(element, binders))
                    .collect();
                self.intern_type(StaticType::ReadonlyTuple(elements))
            }
            LinkedSemanticType::Array(element) => {
                let element = self.intern_linked_semantic_type_in_scope(element, binders);
                self.intern_type(StaticType::Array(element))
            }
            LinkedSemanticType::ReadonlyArray(element) => {
                let element = self.intern_linked_semantic_type_in_scope(element, binders);
                self.intern_type(StaticType::ReadonlyArray(element))
            }
            LinkedSemanticType::Promise { value, error } => {
                let value = self.intern_linked_semantic_type_in_scope(value, binders);
                let error = self.intern_linked_semantic_type_in_scope(error, binders);
                self.intern_type(StaticType::Promise { value, error })
            }
            LinkedSemanticType::Class(name) => self.intern_type(StaticType::Class(name.clone())),
            LinkedSemanticType::GenericClass { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.intern_linked_semantic_type_in_scope(argument, binders))
                    .collect();
                self.intern_type(StaticType::GenericClass {
                    name: name.clone(),
                    arguments,
                })
            }
            LinkedSemanticType::Interface(name) => {
                self.intern_type(StaticType::Interface(name.clone()))
            }
            LinkedSemanticType::GenericInterface { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.intern_linked_semantic_type_in_scope(argument, binders))
                    .collect();
                self.intern_type(StaticType::GenericInterface {
                    name: name.clone(),
                    arguments,
                })
            }
            LinkedSemanticType::Intersection(members) => {
                let members = members
                    .iter()
                    .map(|member| self.intern_linked_semantic_type_in_scope(member, binders))
                    .collect::<Vec<_>>();
                self.intern_intersection(members)
            }
            LinkedSemanticType::Union(members) => {
                let members = members
                    .iter()
                    .map(|member| self.intern_linked_semantic_type_in_scope(member, binders))
                    .collect::<Vec<_>>();
                self.intern_union(members)
            }
            LinkedSemanticType::Boolean => self.intern_type(StaticType::Boolean),
            LinkedSemanticType::Int => self.intern_type(StaticType::Int),
            LinkedSemanticType::String => self.intern_type(StaticType::String),
            LinkedSemanticType::Float => self.intern_type(StaticType::Float),
            LinkedSemanticType::Symbol => self.intern_type(StaticType::Symbol),
            LinkedSemanticType::Null => self.intern_type(StaticType::Null),
            LinkedSemanticType::Undefined => self.intern_type(StaticType::Undefined),
            LinkedSemanticType::Literal(literal) => {
                let literal = match literal {
                    LinkedSemanticLiteral::Int(value) => StaticLiteral::Int(value.clone()),
                    LinkedSemanticLiteral::String(value) => StaticLiteral::String(value.clone()),
                    LinkedSemanticLiteral::Boolean(value) => StaticLiteral::Boolean(*value),
                    LinkedSemanticLiteral::Float(value) => StaticLiteral::Float(value.clone()),
                };
                self.intern_type(StaticType::Literal(literal))
            }
            LinkedSemanticType::Enum(name) => self.intern_type(StaticType::Enum(name.clone())),
            LinkedSemanticType::GenericEnum { name, arguments } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.intern_linked_semantic_type_in_scope(argument, binders))
                    .collect();
                self.intern_type(StaticType::GenericEnum {
                    name: name.clone(),
                    arguments,
                })
            }
            LinkedSemanticType::EnumMember { enum_name, member } => {
                self.intern_type(StaticType::EnumMember {
                    enum_name: enum_name.clone(),
                    member: member.clone(),
                })
            }
        }
    }

    pub(in crate::resolve) fn current_qualified_name(&self, name: &str) -> String {
        let Some(block) = self.current_namespace_block() else {
            return name.to_owned();
        };
        self.namespace_member_entry(&block.path, name).map_or_else(
            || join_namespace_path(&block.path, name),
            |(container, name, _)| join_namespace_path(container, name),
        )
    }

    pub(in crate::resolve) fn linked_origin_for_name(&self, qualified: &str) -> Option<String> {
        self.linked_imports.as_ref()?;
        Some(linked_origin(self.current_module.as_ref()?, qualified))
    }

    pub(in crate::resolve) fn capture_linked_value_type(
        &self,
        qualified: &str,
        type_id: Option<usize>,
    ) {
        let Some(type_id) = type_id else {
            return;
        };
        let Some(origin) = self.linked_origin_for_name(qualified) else {
            return;
        };
        let Some(linked) = self.linked_semantic_type(type_id) else {
            return;
        };
        if let Some(project) = self
            .linked_imports
            .as_ref()
            .map(|environment| &environment.project)
        {
            project.record_export_value_type(origin, linked);
        }
    }

    pub(in crate::resolve) fn capture_linked_callable_return(
        &self,
        qualified: &str,
        span: Span,
        inferred: Option<usize>,
    ) {
        let Some(inferred) = inferred else {
            return;
        };
        let Some(origin) = self.linked_origin_for_name(qualified) else {
            return;
        };
        let Some(linked) = self.linked_semantic_type(inferred) else {
            return;
        };
        if let Some(project) = self
            .linked_imports
            .as_ref()
            .map(|environment| &environment.project)
        {
            project.record_export_callable_return(origin, span, linked);
        }
    }

    pub(in crate::resolve) fn publish_default_parameter_types(
        &mut self,
        owner: &str,
        span: Span,
        parameters: &[Parameter],
    ) {
        if !parameters.iter().any(parameter_infers_default) {
            return;
        }
        let Some(origin) = self.linked_origin_for_name(owner) else {
            return;
        };
        let types = self
            .parameter_contracts(parameters)
            .into_iter()
            .zip(parameters)
            .map(|(contract, parameter)| {
                if parameter_infers_default(parameter) {
                    contract.type_node
                } else {
                    None
                }
            })
            .collect();
        if let Some(environment) = &self.linked_imports {
            environment
                .project
                .record_default_parameter_types(origin, span, types);
        }
    }

    pub(in crate::resolve) fn capture_function_semantics(
        &mut self,
        function: &FunctionDeclaration,
        inferred_return: Option<usize>,
    ) {
        let name = if function.name.name.is_empty() {
            "default"
        } else {
            function.name.name.as_str()
        };
        let qualified = self.current_qualified_name(name);
        self.publish_default_parameter_types(&qualified, function.span, &function.parameters);
        self.capture_linked_callable_return(&qualified, function.span, inferred_return);
        let value_type = if function.name.name.is_empty() {
            let mut contract = self.callable_contract(
                function.span,
                MemberAccess::Public,
                &function.type_parameters,
                &function.parameters,
                function.return_type.as_ref(),
                false,
                function.is_async && !function.is_generator,
                false,
            );
            contract.inferred_return_type = inferred_return;
            let signature = self.static_function_signature_for_contract(&contract);
            Some(self.intern_type(StaticType::Function {
                signatures: vec![signature],
            }))
        } else {
            self.function_value_static_type(&function.name.name)
        };
        self.capture_linked_value_type(&qualified, value_type);
    }

    pub(in crate::resolve) fn capture_variable_semantics(&mut self, variable: &VariableStatement) {
        for declaration in &variable.declarations {
            for identifier in binding_pattern_identifiers(&declaration.pattern) {
                let type_id = self
                    .lookup(&identifier.name)
                    .and_then(|binding| binding.type_id);
                let qualified = self.current_qualified_name(&identifier.name);
                if let Some((namespace, name)) = qualified.rsplit_once('.') {
                    if let Some(member) = self
                        .namespace_members
                        .get_mut(namespace)
                        .and_then(|members| members.get_mut(name))
                    {
                        member.type_id = type_id;
                    }
                }
                self.capture_linked_value_type(&qualified, type_id);
            }
        }
    }

    pub(in crate::resolve) fn capture_class_semantics(&mut self, class: &ClassDeclaration) {
        if class.name.name.is_empty() {
            return;
        }
        let canonical = self.declaration_canonical_name(&class.name.name);
        for member in &class.members {
            match &member.kind {
                ClassMemberKind::Method(method) => self.publish_default_parameter_types(
                    &canonical,
                    method.span,
                    &method.parameters,
                ),
                ClassMemberKind::Constructor(ctor) => {
                    self.publish_default_parameter_types(&canonical, ctor.span, &ctor.parameters)
                }
                _ => {}
            }
        }
        let mut inferred_returns = Vec::new();
        if let Some(info) = self.classes.get(&canonical) {
            for contracts in info
                .instance_methods
                .values()
                .chain(info.static_methods.values())
            {
                for contract in contracts {
                    if let Some(inferred) = contract.inferred_return_type {
                        inferred_returns.push((contract.span, inferred));
                    }
                }
            }
        }
        for (span, inferred) in inferred_returns {
            self.capture_linked_callable_return(&canonical, span, Some(inferred));
        }
        let value_type = Some(self.constructor_static_type(&canonical));
        self.capture_linked_value_type(&canonical, value_type);
    }
}
