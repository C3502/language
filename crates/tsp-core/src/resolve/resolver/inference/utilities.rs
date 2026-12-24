//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn constructor_static_type(&mut self, class_name: &str) -> usize {
        let instance_type = self.class_instance_type_id(class_name);
        if let Some(name) = std_prelude_class_name(class_name).filter(|name| *name != "Object") {
            let parameter_type = self.intern_type(StaticType::Unknown);
            return self.intern_type(StaticType::Function {
                signatures: vec![StaticFunctionSignature {
                    type_parameters: Vec::new(),
                    parameters: vec![StaticFunctionParameter {
                        type_id: parameter_type,
                        optional: name != "Float",
                        is_rest: false,
                    }],
                    return_type: instance_type,
                    is_construct: false,
                    constructor_owner: Some(class_name.to_owned()),
                }],
            });
        }
        let constructors = self
            .classes
            .get(class_name)
            .map(|info| info.constructors.clone())
            .unwrap_or_default();
        let signatures = if constructors.is_empty() {
            vec![StaticFunctionSignature {
                type_parameters: Vec::new(),
                parameters: Vec::new(),
                return_type: instance_type,
                is_construct: true,
                constructor_owner: Some(class_name.to_owned()),
            }]
        } else {
            constructors
                .iter()
                .map(|constructor| {
                    let mut signature = self.static_function_signature_for_contract(constructor);
                    signature.return_type = instance_type;
                    signature.is_construct = true;
                    signature.constructor_owner = Some(class_name.to_owned());
                    signature
                })
                .collect()
        };
        self.intern_type(StaticType::Function { signatures })
    }

    pub(in crate::resolve) fn compute_standard_type_utility_type(
        &mut self,
        utility: &'static str,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        match utility {
            "Awaited" | "AwaitedError" => {
                let source_type = arguments
                    .first()
                    .and_then(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                self.compute_awaited_standard_type(
                    source_type,
                    utility == "AwaitedError",
                    &mut HashSet::new(),
                )
            }
            "Constructor" => {
                let instance_type = arguments
                    .first()
                    .and_then(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                let parameter_type = arguments
                    .get(1)
                    .and_then(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Tuple(Vec::new())));
                let parameter_forms = self.constructor_parameter_forms(parameter_type)?;
                Some(
                    self.intern_type(StaticType::Function {
                        signatures: parameter_forms
                            .into_iter()
                            .map(|parameters| StaticFunctionSignature {
                                type_parameters: Vec::new(),
                                parameters,
                                return_type: instance_type,
                                is_construct: true,
                                constructor_owner: None,
                            })
                            .collect(),
                    }),
                )
            }
            "InstanceType" | "ConstructorParameters" => {
                let constructor_type = arguments
                    .first()
                    .and_then(|argument| {
                        self.static_type_for_annotation_inner(
                            argument,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                self.compute_constructor_utility_type(utility, constructor_type, None)
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn constructor_utility_signatures(
        &mut self,
        constructor_type: usize,
    ) -> Option<Vec<StaticFunctionSignature>> {
        let static_type = self.types.get(constructor_type)?.clone();
        let signatures = match static_type {
            StaticType::Function { signatures } => signatures
                .into_iter()
                .filter(|signature| signature.is_construct)
                .collect(),
            StaticType::Interface(_) | StaticType::GenericInterface { .. } => {
                self.interface_construct_signatures(constructor_type)?
            }
            _ => return None,
        };
        (!signatures.is_empty()).then_some(signatures)
    }

    pub(in crate::resolve) fn constructor_parameter_tuple_variants(
        &mut self,
        signature: &StaticFunctionSignature,
    ) -> Vec<usize> {
        if let Some((rest, prefix)) = signature
            .parameters
            .split_last()
            .filter(|(parameter, _)| parameter.is_rest)
        {
            if let Some(forms) = self.constructor_parameter_forms(rest.type_id) {
                let mut variants = Vec::new();
                for form in forms {
                    let mut parameters = prefix.to_vec();
                    parameters.extend(form);
                    if parameters.last().is_some_and(|parameter| parameter.is_rest) {
                        let elements = parameters
                            .iter()
                            .map(|parameter| match self.types.get(parameter.type_id) {
                                Some(
                                    StaticType::Array(element) | StaticType::ReadonlyArray(element),
                                ) => *element,
                                _ => parameter.type_id,
                            })
                            .collect::<Vec<_>>();
                        let element = self.intern_union(elements);
                        variants.push(self.intern_type(StaticType::Array(element)));
                    } else {
                        variants.push(
                            self.intern_type(StaticType::Tuple(
                                parameters
                                    .into_iter()
                                    .map(|parameter| parameter.type_id)
                                    .collect(),
                            )),
                        );
                    }
                }
                if !variants.is_empty() {
                    return variants;
                }
            }
            let elements = signature
                .parameters
                .iter()
                .map(|parameter| match self.types.get(parameter.type_id) {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        *element
                    }
                    _ => parameter.type_id,
                })
                .collect::<Vec<_>>();
            let element = self.intern_union(elements);
            return vec![self.intern_type(StaticType::Array(element))];
        }

        let mut arity = signature.parameters.len();
        let mut variants = vec![self.intern_type(StaticType::Tuple(
            signature
                .parameters
                .iter()
                .map(|parameter| parameter.type_id)
                .collect(),
        ))];
        while arity > 0 && signature.parameters[arity - 1].optional {
            arity -= 1;
            variants.push(
                self.intern_type(StaticType::Tuple(
                    signature
                        .parameters
                        .iter()
                        .take(arity)
                        .map(|parameter| parameter.type_id)
                        .collect(),
                )),
            );
        }
        variants
    }

    pub(in crate::resolve) fn constructor_parameter_forms(
        &mut self,
        parameter_type: usize,
    ) -> Option<Vec<Vec<StaticFunctionParameter>>> {
        match self.types.get(parameter_type)?.clone() {
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                Some(vec![elements
                    .into_iter()
                    .map(|type_id| StaticFunctionParameter {
                        type_id,
                        optional: false,
                        is_rest: false,
                    })
                    .collect()])
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                Some(vec![vec![StaticFunctionParameter {
                    type_id: element,
                    optional: false,
                    is_rest: true,
                }]])
            }
            StaticType::Union(members) => {
                let mut forms = Vec::new();
                for member in members {
                    forms.extend(self.constructor_parameter_forms(member)?);
                }
                (!forms.is_empty()).then_some(forms)
            }
            StaticType::Unknown => None,
            _ => None,
        }
    }

    pub(in crate::resolve) fn is_unknown_array_type(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                matches!(self.types.get(*element), Some(StaticType::Unknown))
            }
            _ => false,
        }
    }

    pub(in crate::resolve) fn compute_constructor_utility_type(
        &mut self,
        utility: &str,
        constructor_type: usize,
        parameter_type: Option<usize>,
    ) -> Option<usize> {
        let Some(construct_signatures) = self.constructor_utility_signatures(constructor_type)
        else {
            return Some(self.intern_type(StaticType::Unknown));
        };
        match utility {
            "InstanceType" => Some(
                self.intern_union(
                    construct_signatures
                        .into_iter()
                        .map(|signature| signature.return_type),
                ),
            ),
            "ConstructorParameters" => {
                let tuples = construct_signatures
                    .iter()
                    .flat_map(|signature| self.constructor_parameter_tuple_variants(signature))
                    .collect::<Vec<_>>();
                Some(self.intern_union(tuples))
            }
            "Constructor" => {
                let Some(parameter_type) = parameter_type else {
                    return Some(self.intern_type(StaticType::Function {
                        signatures: construct_signatures,
                    }));
                };
                if self.is_unknown_array_type(parameter_type) {
                    return Some(self.intern_type(StaticType::Function {
                        signatures: construct_signatures,
                    }));
                }
                let Some(parameter_forms) = self.constructor_parameter_forms(parameter_type) else {
                    return Some(self.intern_type(StaticType::Unknown));
                };
                let return_type = self.intern_union(
                    construct_signatures
                        .iter()
                        .map(|signature| signature.return_type),
                );
                let constructor_owner = construct_signatures
                    .first()
                    .and_then(|signature| signature.constructor_owner.clone())
                    .filter(|owner| {
                        construct_signatures
                            .iter()
                            .all(|signature| signature.constructor_owner.as_deref() == Some(owner))
                    });
                Some(
                    self.intern_type(StaticType::Function {
                        signatures: parameter_forms
                            .into_iter()
                            .map(|parameters| StaticFunctionSignature {
                                type_parameters: Vec::new(),
                                parameters,
                                return_type,
                                is_construct: true,
                                constructor_owner: constructor_owner.clone(),
                            })
                            .collect(),
                    }),
                )
            }
            _ => None,
        }
    }
}
