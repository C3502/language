//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn substitute_signature_value_types(
        &mut self,
        signature: &mut StaticFunctionSignature,
        substitutions: &HashMap<usize, usize>,
    ) {
        for parameter in &mut signature.parameters {
            parameter.type_id = self.resolve_static_type_parameters(
                parameter.type_id,
                substitutions,
                &mut HashSet::new(),
            );
        }
        signature.return_type = self.resolve_static_type_parameters(
            signature.return_type,
            substitutions,
            &mut HashSet::new(),
        );
    }

    pub(in crate::resolve) fn contextual_function_compatible(
        &mut self,
        expected: usize,
        actual: usize,
    ) -> bool {
        let compat = self.static_types_compatible(expected, actual);
        if compat {
            return true;
        }
        let (
            Some(StaticType::Function {
                signatures: expected,
            }),
            Some(StaticType::Function { signatures: actual }),
        ) = (self.types.get(expected), self.types.get(actual))
        else {
            return false;
        };
        let (expected, actual) = (expected.clone(), actual.clone());
        expected.iter().all(|context| {
            actual.iter().any(|signature| {
                if self.static_function_signature_assignable(context, signature) {
                    return true;
                }
                self.callback_instantiation(context, signature).is_some()
            })
        })
    }

    pub(in crate::resolve) fn callback_instantiation(
        &mut self,
        context: &StaticFunctionSignature,
        signature: &StaticFunctionSignature,
    ) -> Option<HashMap<usize, usize>> {
        if !context.type_parameters.is_empty() || signature.type_parameters.is_empty() {
            return None;
        }
        let actuals = (0..context.parameters.len())
            .map_while(|index| {
                self.static_call_parameter(signature, index)?;
                Some(StaticCallArgument {
                    ty: Some(self.static_call_parameter(context, index)?.0),
                    expression: None,
                })
            })
            .collect::<Vec<_>>();
        let substitutions = self
            .static_signature_call_substitutions(
                signature,
                &[],
                &actuals,
                Some(context.return_type),
            )
            .ok()?;
        let mut instance = signature.clone();
        self.substitute_signature_value_types(&mut instance, &substitutions);
        instance.type_parameters.clear();
        self.static_function_signature_assignable(context, &instance)
            .then_some(substitutions)
    }

    pub(in crate::resolve) fn record_callback_instantiation(
        &mut self,
        expected: usize,
        actual: usize,
        span: Span,
    ) {
        let (
            Some(StaticType::Function {
                signatures: contexts,
            }),
            Some(StaticType::Function { signatures }),
        ) = (self.types.get(expected), self.types.get(actual))
        else {
            return;
        };
        if !signatures.iter().any(|s| !s.type_parameters.is_empty()) {
            return;
        }
        let (contexts, signatures) = (contexts.clone(), signatures.clone());
        for context in &contexts {
            for signature in &signatures {
                if let Some(substitutions) = self.callback_instantiation(context, signature) {
                    self.record_static_call_descriptors(signature, &substitutions, &[], span);
                    break;
                }
                if self.static_function_signature_assignable(context, signature) {
                    break;
                }
            }
        }
    }

    pub(in crate::resolve) fn call_types_compatible(
        &mut self,
        expected: usize,
        actual: usize,
    ) -> bool {
        if self.contextual_function_compatible(expected, actual) {
            return true;
        }
        let expected = self.expand_cast_domain(expected);
        let actual = self.expand_cast_domain(actual);
        self.static_types_compatible(expected, actual)
    }

    pub(in crate::resolve) fn static_signature_call_substitutions(
        &mut self,
        signature: &StaticFunctionSignature,
        type_arguments: &[TypeNode],
        actuals: &[StaticCallArgument<'_>],
        contextual_return_type: Option<usize>,
    ) -> Result<HashMap<usize, usize>, CallInferenceFailure> {
        let mut substitutions = HashMap::new();
        for (parameter, node) in signature.type_parameters.iter().zip(type_arguments) {
            let ty = self.static_type_for_annotation(node).ok_or_else(|| {
                CallInferenceFailure::Unresolved {
                    parameter: self.display_static_type(parameter.type_id),
                }
            })?;
            substitutions.insert(parameter.type_id, ty);
        }
        let inferable = &signature.type_parameters[type_arguments.len()..];
        let mut provided = Vec::new();
        for (index, arg) in actuals.iter().enumerate() {
            let Some(original) = arg.ty else { continue };
            let (expected, optional) = self
                .static_call_parameter(signature, index)
                .expect("checked call arity");
            let Some(actual) = self.provided_argument_type(original, optional) else {
                continue;
            };
            if !inferable.is_empty() {
                self.infer_static_type_parameters(
                    expected,
                    actual,
                    inferable,
                    &mut substitutions,
                    &mut HashSet::new(),
                )?;
            }
            provided.push((index, expected, actual, original, arg.expression));
        }
        if let Some(context) = contextual_return_type.filter(|ty| {
            inferable.iter().any(|p| {
                let inferred = substitutions.get(&p.type_id).copied();
                inferred.is_none()
                    || inferred.is_some_and(|type_id| {
                        matches!(self.types.get(type_id), Some(StaticType::Literal(_)))
                    })
            }) && !self.static_type_contains_unknown(*ty)
                && !matches!(self.types.get(*ty), Some(StaticType::Object))
        }) {
            let mut inferred = HashMap::new();
            self.infer_static_type_parameters(
                signature.return_type,
                context,
                inferable,
                &mut inferred,
                &mut HashSet::new(),
            )?;
            for (parameter, ty) in inferred {
                let Some(existing) = substitutions.get(&parameter).copied() else {
                    substitutions.insert(parameter, ty);
                    continue;
                };
                if matches!(self.types.get(existing), Some(StaticType::Literal(_)))
                    && self.static_types_compatible(ty, existing)
                {
                    substitutions.insert(parameter, ty);
                }
            }
        }
        loop {
            let unresolved = signature
                .type_parameters
                .iter()
                .filter(|parameter| !substitutions.contains_key(&parameter.type_id))
                .map(|parameter| parameter.type_id)
                .collect::<HashSet<_>>();
            if unresolved.is_empty() {
                break;
            }
            let mut progressed = false;
            for parameter in &signature.type_parameters {
                if substitutions.contains_key(&parameter.type_id) {
                    continue;
                }
                let Some(constraint) = parameter.constraint else {
                    continue;
                };
                let constraint = self.resolve_static_type_parameters(
                    constraint,
                    &substitutions,
                    &mut HashSet::new(),
                );
                if self.static_type_contains_any_type_parameter(
                    constraint,
                    &unresolved,
                    &mut HashSet::new(),
                ) {
                    continue;
                }
                substitutions.insert(parameter.type_id, constraint);
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        for parameter in &signature.type_parameters {
            if substitutions.contains_key(&parameter.type_id) {
                continue;
            }
            let Some(default) = parameter.default else {
                continue;
            };
            let ty =
                self.resolve_static_type_parameters(default, &substitutions, &mut HashSet::new());
            substitutions.insert(parameter.type_id, ty);
        }
        for parameter in &signature.type_parameters {
            let ty = substitutions
                .get(&parameter.type_id)
                .copied()
                .ok_or_else(|| CallInferenceFailure::Unresolved {
                    parameter: self.display_static_type(parameter.type_id),
                })?;
            if let Some(constraint) = parameter.constraint {
                let constraint = self.resolve_static_type_parameters(
                    constraint,
                    &substitutions,
                    &mut HashSet::new(),
                );
                if !self.call_types_compatible(constraint, ty) {
                    return Err(CallInferenceFailure::Constraint {
                        parameter: self.display_static_type(parameter.type_id),
                        argument: ty,
                        constraint,
                    });
                }
            }
        }
        for (index, expected, actual, original, expression) in provided {
            let expected =
                self.resolve_static_type_parameters(expected, &substitutions, &mut HashSet::new());
            if !self.call_types_compatible(expected, actual)
                && !expression.is_some_and(|expression| {
                    self.static_array_literal_accepts_type(expected, expression)
                })
            {
                return Err(CallInferenceFailure::Argument {
                    index,
                    expected,
                    actual: original,
                });
            }
        }
        Ok(substitutions)
    }

    pub(in crate::resolve) fn infer_static_type_parameters(
        &mut self,
        expected_id: usize,
        actual_id: usize,
        inferable: &[StaticTypeParameter],
        substitutions: &mut HashMap<usize, usize>,
        visited: &mut HashSet<(usize, usize)>,
    ) -> Result<(), CallInferenceFailure> {
        if !visited.insert((expected_id, actual_id)) {
            return Ok(());
        }
        let expected = self.types[expected_id].clone();
        let actual = self.types[actual_id].clone();
        let result = match (expected, actual) {
            (StaticType::TypeParameter { name, .. }, _)
                if inferable.iter().any(|p| p.type_id == expected_id) =>
            {
                if let Some(existing) = substitutions.get(&expected_id).copied() {
                    if existing != actual_id {
                        let common = self.common_type_for_values(&[existing, actual_id]).ok_or(
                            CallInferenceFailure::Conflict {
                                parameter: name,
                                first: existing,
                                second: actual_id,
                            },
                        )?;
                        substitutions.insert(expected_id, common);
                    }
                } else {
                    substitutions.insert(expected_id, actual_id);
                }
                Ok(())
            }
            (StaticType::Array(expected), StaticType::Array(actual))
            | (StaticType::ReadonlyArray(expected), StaticType::ReadonlyArray(actual))
            | (StaticType::ReadonlyArray(expected), StaticType::Array(actual)) => self
                .infer_static_type_parameters(expected, actual, inferable, substitutions, visited),
            (StaticType::Tuple(expected), StaticType::Tuple(actual))
            | (StaticType::ReadonlyTuple(expected), StaticType::ReadonlyTuple(actual))
                if expected.len() == actual.len() =>
            {
                for (expected, actual) in expected.into_iter().zip(actual) {
                    self.infer_static_type_parameters(
                        expected,
                        actual,
                        inferable,
                        substitutions,
                        visited,
                    )?;
                }
                Ok(())
            }
            (
                StaticType::Promise {
                    value: expected_value,
                    error: expected_error,
                },
                StaticType::Promise {
                    value: actual_value,
                    error: actual_error,
                },
            ) => {
                self.infer_static_type_parameters(
                    expected_value,
                    actual_value,
                    inferable,
                    substitutions,
                    visited,
                )?;
                self.infer_static_type_parameters(
                    expected_error,
                    actual_error,
                    inferable,
                    substitutions,
                    visited,
                )
            }
            (
                StaticType::GenericInterface {
                    name: expected_name,
                    arguments: expected_arguments,
                },
                StaticType::GenericInterface {
                    name: actual_name,
                    arguments: actual_arguments,
                },
            ) if expected_name == actual_name
                && expected_arguments.len() == actual_arguments.len() =>
            {
                for (expected, actual) in expected_arguments.into_iter().zip(actual_arguments) {
                    self.infer_static_type_parameters(
                        expected,
                        actual,
                        inferable,
                        substitutions,
                        visited,
                    )?;
                }
                Ok(())
            }
            (
                StaticType::GenericClass {
                    name: expected_name,
                    arguments: expected_arguments,
                },
                StaticType::GenericClass {
                    name: actual_name,
                    arguments: actual_arguments,
                },
            ) if expected_name == actual_name
                && expected_arguments.len() == actual_arguments.len() =>
            {
                for (expected, actual) in expected_arguments.into_iter().zip(actual_arguments) {
                    self.infer_static_type_parameters(
                        expected,
                        actual,
                        inferable,
                        substitutions,
                        visited,
                    )?;
                }
                Ok(())
            }
            (
                StaticType::GenericEnum {
                    name: expected_name,
                    arguments: expected_arguments,
                },
                StaticType::GenericEnum {
                    name: actual_name,
                    arguments: actual_arguments,
                },
            ) if expected_name == actual_name
                && expected_arguments.len() == actual_arguments.len() =>
            {
                for (expected, actual) in expected_arguments.into_iter().zip(actual_arguments) {
                    self.infer_static_type_parameters(
                        expected,
                        actual,
                        inferable,
                        substitutions,
                        visited,
                    )?;
                }
                Ok(())
            }
            _ => Ok(()),
        };
        visited.remove(&(expected_id, actual_id));
        result
    }

    pub(in crate::resolve) fn resolve_static_type_parameters(
        &mut self,
        type_id: usize,
        substitutions: &HashMap<usize, usize>,
        visited: &mut HashSet<usize>,
    ) -> usize {
        if substitutions.is_empty() {
            return type_id;
        }
        if let Some(replacement) = substitutions.get(&type_id) {
            return *replacement;
        }
        if !visited.insert(type_id) {
            return type_id;
        }
        let Some(static_type) = self.types.get(type_id).cloned() else {
            visited.remove(&type_id);
            return type_id;
        };
        let result = match static_type {
            StaticType::TypeParameter { .. } => type_id,
            StaticType::Array(element) => {
                let element = self.resolve_static_type_parameters(element, substitutions, visited);
                self.intern_type(StaticType::Array(element))
            }
            StaticType::ReadonlyArray(element) => {
                let element = self.resolve_static_type_parameters(element, substitutions, visited);
                self.intern_type(StaticType::ReadonlyArray(element))
            }
            StaticType::Tuple(elements) => {
                let elements = elements
                    .into_iter()
                    .map(|element| {
                        self.resolve_static_type_parameters(element, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::Tuple(elements))
            }
            StaticType::ReadonlyTuple(elements) => {
                let elements = elements
                    .into_iter()
                    .map(|element| {
                        self.resolve_static_type_parameters(element, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::ReadonlyTuple(elements))
            }
            StaticType::Promise { value, error } => {
                let value = self.resolve_static_type_parameters(value, substitutions, visited);
                let error = self.resolve_static_type_parameters(error, substitutions, visited);
                self.intern_type(StaticType::Promise { value, error })
            }
            StaticType::GenericClass { name, arguments } => {
                let arguments = arguments
                    .into_iter()
                    .map(|argument| {
                        self.resolve_static_type_parameters(argument, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::GenericClass { name, arguments })
            }
            StaticType::GenericInterface { name, arguments } => {
                let arguments = arguments
                    .into_iter()
                    .map(|argument| {
                        self.resolve_static_type_parameters(argument, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::GenericInterface { name, arguments })
            }
            StaticType::GenericEnum { name, arguments } => {
                let arguments = arguments
                    .into_iter()
                    .map(|argument| {
                        self.resolve_static_type_parameters(argument, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::GenericEnum { name, arguments })
            }
            StaticType::Intersection(members) => {
                let members = members
                    .into_iter()
                    .map(|member| {
                        self.resolve_static_type_parameters(member, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::Intersection(members))
            }
            StaticType::Union(members) => {
                let members = members
                    .into_iter()
                    .map(|member| {
                        self.resolve_static_type_parameters(member, substitutions, visited)
                    })
                    .collect();
                self.intern_type(StaticType::Union(members))
            }
            StaticType::Function { signatures } => {
                let signatures = signatures
                    .into_iter()
                    .map(|mut signature| {
                        for formal in &mut signature.type_parameters {
                            formal.constraint = formal.constraint.map(|ty| {
                                self.resolve_static_type_parameters(ty, substitutions, visited)
                            });
                            formal.default = formal.default.map(|ty| {
                                self.resolve_static_type_parameters(ty, substitutions, visited)
                            });
                        }
                        for parameter in &mut signature.parameters {
                            parameter.type_id = self.resolve_static_type_parameters(
                                parameter.type_id,
                                substitutions,
                                visited,
                            );
                        }
                        signature.return_type = self.resolve_static_type_parameters(
                            signature.return_type,
                            substitutions,
                            visited,
                        );
                        signature
                    })
                    .collect();
                self.intern_type(StaticType::Function { signatures })
            }
            _ => type_id,
        };
        visited.remove(&type_id);
        result
    }

    pub(in crate::resolve) fn contract_more_specific(
        &mut self,
        candidate_contract: &CallableContract,
        candidate_substitutions: &HashMap<String, usize>,
        other_contract: &CallableContract,
        other_substitutions: &HashMap<String, usize>,
    ) -> bool {
        let candidate_degraded =
            self.contract_has_degraded_awaitable(candidate_contract, candidate_substitutions);
        let other_degraded =
            self.contract_has_degraded_awaitable(other_contract, other_substitutions);
        if candidate_degraded != other_degraded {
            return !candidate_degraded;
        }
        let candidate_subsumes = contract_pattern_subsumes(candidate_contract, other_contract);
        let other_subsumes = contract_pattern_subsumes(other_contract, candidate_contract);
        if candidate_subsumes != other_subsumes {
            return other_subsumes;
        }
        let mut specificity =
            |contract: &CallableContract, substitutions: &HashMap<String, usize>| {
                OverloadSpecificity::new(
                    contract.type_parameters.len(),
                    contract.parameters.iter().map(|parameter| {
                        let ty = parameter
                            .type_node
                            .as_ref()
                            .and_then(|node| {
                                let node = if parameter.is_rest {
                                    rest_element_type_node(node).unwrap_or(node)
                                } else {
                                    node
                                };
                                self.static_type_for_annotation_inner(
                                    node,
                                    substitutions,
                                    &mut HashSet::new(),
                                )
                            })
                            .map(|ty| self.call_parameter_domain(ty, parameter.optional));
                        (ty, parameter.optional, parameter.is_rest)
                    }),
                )
            };
        let candidate = specificity(candidate_contract, candidate_substitutions);
        let other = specificity(other_contract, other_substitutions);
        let candidate_parameters = self.overload_parameters_specificity(&candidate, &other);
        let other_parameters = self.overload_parameters_specificity(&other, &candidate);
        if candidate_parameters == Some(true) {
            return true;
        }
        if candidate_parameters == Some(false) || other_parameters == Some(true) {
            return false;
        }
        if other_parameters == Some(false) {
            return true;
        }
        (candidate.generics, candidate.optional, candidate.has_rest)
            < (other.generics, other.optional, other.has_rest)
    }

    /// An overload that is only selected for asynchronous input (a type
    /// parameter constrained to `Awaitable<...>`) is a fallback whenever the
    /// inferred argument stays synchronous. Such a candidate must not win
    /// overload specificity over a synchronous overload that accepts the same
    /// arguments.
    fn contract_has_degraded_awaitable(
        &mut self,
        contract: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> bool {
        contract.type_parameters.iter().any(|parameter| {
            let Some(constraint) = &parameter.constraint else {
                return false;
            };
            if !type_node_mentions_awaitable(constraint) {
                return false;
            }
            let Some(argument) = substitutions.get(&parameter.name.name).copied() else {
                return false;
            };
            !self.type_is_promise_like(argument)
        })
    }

    fn type_is_promise_like(&mut self, ty: usize) -> bool {
        match self.types.get(ty).cloned() {
            Some(StaticType::Promise { .. }) => true,
            Some(StaticType::Union(members)) => members
                .into_iter()
                .any(|member| self.type_is_promise_like(member)),
            _ => false,
        }
    }

    pub(in crate::resolve) fn call_parameter_domain(&mut self, ty: usize, optional: bool) -> usize {
        if !optional {
            return ty;
        }
        let undefined = self.intern_type(StaticType::Undefined);
        self.intern_union([ty, undefined])
    }

    pub(in crate::resolve) fn overload_more_specific(
        &mut self,
        candidate: &OverloadSpecificity,
        other: &OverloadSpecificity,
    ) -> bool {
        match self.overload_parameters_specificity(candidate, other) {
            Some(result) => result,
            None => {
                (candidate.generics, candidate.optional, candidate.has_rest)
                    < (other.generics, other.optional, other.has_rest)
            }
        }
    }

    /// Compares only parameter domains. `Some(true)` means the candidate
    /// parameters are strictly more specific, `Some(false)` means they are
    /// strictly less specific, and `None` means the parameter domains are
    /// equivalent or incomparable.
    pub(in crate::resolve) fn overload_parameters_specificity(
        &mut self,
        candidate: &OverloadSpecificity,
        other: &OverloadSpecificity,
    ) -> Option<bool> {
        let mut more_specific = false;
        for (candidate, other) in candidate.parameter_types.iter().zip(&other.parameter_types) {
            match (*candidate, *other) {
                (Some(candidate), Some(other)) => {
                    let accepts_other = self.call_types_compatible(candidate, other);
                    let accepts_candidate = self.call_types_compatible(other, candidate);
                    if accepts_other && !accepts_candidate {
                        return Some(false);
                    }
                    more_specific |= accepts_candidate && !accepts_other;
                    if !more_specific {
                        // An `Int` literal is accepted by both `Int` and `Float`
                        // parameters, while `Int` values are only accepted by
                        // `Int` parameters. Prefer the `Int` overload so exact
                        // integer calls do not become ambiguous.
                        match (self.types.get(candidate), self.types.get(other)) {
                            (Some(StaticType::Float), Some(StaticType::Int)) => {
                                return Some(false);
                            }
                            (Some(StaticType::Int), Some(StaticType::Float)) => {
                                more_specific = true;
                            }
                            _ => {}
                        }
                    }
                }
                (Some(_), None) => more_specific = true,
                (None, Some(_)) => return Some(false),
                (None, None) => {}
            }
        }
        more_specific.then_some(true)
    }
}

/// Returns whether every parameter pattern of `pattern` can be instantiated to
/// the corresponding parameter of `candidate`. Type parameters declared by
/// `pattern` act as pattern variables. This breaks ties between overloads that
/// instantiate to identical parameter domains, preferring the declaration that
/// expresses the more specific generic shape (for example a promise-returning
/// mapper over a generic mapper).
fn contract_pattern_subsumes(pattern: &CallableContract, candidate: &CallableContract) -> bool {
    if pattern.parameters.len() != candidate.parameters.len() {
        return false;
    }
    let wildcards = pattern
        .type_parameters
        .iter()
        .map(|parameter| parameter.name.name.clone())
        .collect::<HashSet<_>>();
    let mut bindings = HashMap::new();
    pattern.parameters.iter().zip(&candidate.parameters).all(
        |(pattern_parameter, candidate_parameter)| match (
            &pattern_parameter.type_node,
            &candidate_parameter.type_node,
        ) {
            (Some(pattern_node), Some(candidate_node)) => {
                type_node_pattern_matches(pattern_node, candidate_node, &wildcards, &mut bindings)
            }
            (None, None) => true,
            _ => false,
        },
    )
}

fn type_node_pattern_matches<'a>(
    pattern: &TypeNode,
    candidate: &'a TypeNode,
    wildcards: &HashSet<String>,
    bindings: &mut HashMap<String, &'a TypeNode>,
) -> bool {
    let pattern = unwrap_parenthesized_type(pattern);
    let candidate = unwrap_parenthesized_type(candidate);
    if let TypeNodeKind::Named { name, arguments } = &pattern.kind {
        if arguments.is_empty() && wildcards.contains(&name.name) {
            return match bindings.get(&name.name) {
                Some(bound) => type_nodes_equal_ignoring_spans(bound, candidate),
                None => {
                    bindings.insert(name.name.clone(), candidate);
                    true
                }
            };
        }
    }
    match (&pattern.kind, &candidate.kind) {
        (
            TypeNodeKind::Named {
                name: pattern_name,
                arguments: pattern_arguments,
            },
            TypeNodeKind::Named {
                name: candidate_name,
                arguments: candidate_arguments,
            },
        ) => {
            pattern_name.name == candidate_name.name
                && pattern_arguments.len() == candidate_arguments.len()
                && pattern_arguments.iter().zip(candidate_arguments).all(
                    |(pattern_argument, candidate_argument)| {
                        type_node_pattern_matches(
                            pattern_argument,
                            candidate_argument,
                            wildcards,
                            bindings,
                        )
                    },
                )
        }
        (
            TypeNodeKind::Qualified {
                name: pattern_name,
                arguments: pattern_arguments,
            },
            TypeNodeKind::Qualified {
                name: candidate_name,
                arguments: candidate_arguments,
            },
        ) => {
            entity_names_equal(pattern_name, candidate_name)
                && pattern_arguments.len() == candidate_arguments.len()
                && pattern_arguments.iter().zip(candidate_arguments).all(
                    |(pattern_argument, candidate_argument)| {
                        type_node_pattern_matches(
                            pattern_argument,
                            candidate_argument,
                            wildcards,
                            bindings,
                        )
                    },
                )
        }
        (TypeNodeKind::Array(pattern), TypeNodeKind::Array(candidate))
        | (TypeNodeKind::Readonly(pattern), TypeNodeKind::Readonly(candidate))
        | (TypeNodeKind::Optional(pattern), TypeNodeKind::Optional(candidate))
        | (TypeNodeKind::Rest(pattern), TypeNodeKind::Rest(candidate)) => {
            type_node_pattern_matches(pattern, candidate, wildcards, bindings)
        }
        (TypeNodeKind::Tuple(pattern), TypeNodeKind::Tuple(candidate))
        | (TypeNodeKind::Union(pattern), TypeNodeKind::Union(candidate))
        | (TypeNodeKind::Intersection(pattern), TypeNodeKind::Intersection(candidate)) => {
            pattern.len() == candidate.len()
                && pattern.iter().zip(candidate).all(|(pattern, candidate)| {
                    type_node_pattern_matches(pattern, candidate, wildcards, bindings)
                })
        }
        (
            TypeNodeKind::IndexedAccess {
                object_type: pattern_object,
                index_type: pattern_index,
            },
            TypeNodeKind::IndexedAccess {
                object_type: candidate_object,
                index_type: candidate_index,
            },
        ) => {
            type_node_pattern_matches(pattern_object, candidate_object, wildcards, bindings)
                && type_node_pattern_matches(pattern_index, candidate_index, wildcards, bindings)
        }
        _ => type_nodes_equal_ignoring_spans(pattern, candidate),
    }
}

fn unwrap_parenthesized_type(type_node: &TypeNode) -> &TypeNode {
    let mut current = type_node;
    while let TypeNodeKind::Parenthesized(inner) = &current.kind {
        current = inner;
    }
    current
}

fn type_node_mentions_awaitable(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            matches!(name.name.as_str(), "Awaitable" | "Promise")
                || arguments.iter().any(type_node_mentions_awaitable)
        }
        TypeNodeKind::Qualified { name, arguments } => {
            name.segments
                .last()
                .is_some_and(|segment| matches!(segment.name.as_str(), "Awaitable" | "Promise"))
                || arguments.iter().any(type_node_mentions_awaitable)
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => type_node_mentions_awaitable(inner),
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => elements.iter().any(type_node_mentions_awaitable),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => type_node_mentions_awaitable(object_type) || type_node_mentions_awaitable(index_type),
        _ => false,
    }
}

fn entity_names_equal(left: &EntityName, right: &EntityName) -> bool {
    left.segments.len() == right.segments.len()
        && left
            .segments
            .iter()
            .zip(&right.segments)
            .all(|(left, right)| left.name == right.name)
}

fn type_nodes_equal_ignoring_spans(left: &TypeNode, right: &TypeNode) -> bool {
    let left = unwrap_parenthesized_type(left);
    let right = unwrap_parenthesized_type(right);
    match (&left.kind, &right.kind) {
        (
            TypeNodeKind::Named {
                name: left_name,
                arguments: left_arguments,
            },
            TypeNodeKind::Named {
                name: right_name,
                arguments: right_arguments,
            },
        ) => {
            left_name.name == right_name.name
                && left_arguments.len() == right_arguments.len()
                && left_arguments
                    .iter()
                    .zip(right_arguments)
                    .all(|(left, right)| type_nodes_equal_ignoring_spans(left, right))
        }
        (
            TypeNodeKind::Qualified {
                name: left_name,
                arguments: left_arguments,
            },
            TypeNodeKind::Qualified {
                name: right_name,
                arguments: right_arguments,
            },
        ) => {
            entity_names_equal(left_name, right_name)
                && left_arguments.len() == right_arguments.len()
                && left_arguments
                    .iter()
                    .zip(right_arguments)
                    .all(|(left, right)| type_nodes_equal_ignoring_spans(left, right))
        }
        (TypeNodeKind::Array(left), TypeNodeKind::Array(right))
        | (TypeNodeKind::Readonly(left), TypeNodeKind::Readonly(right))
        | (TypeNodeKind::Optional(left), TypeNodeKind::Optional(right))
        | (TypeNodeKind::Rest(left), TypeNodeKind::Rest(right)) => {
            type_nodes_equal_ignoring_spans(left, right)
        }
        (TypeNodeKind::Tuple(left), TypeNodeKind::Tuple(right))
        | (TypeNodeKind::Union(left), TypeNodeKind::Union(right))
        | (TypeNodeKind::Intersection(left), TypeNodeKind::Intersection(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| type_nodes_equal_ignoring_spans(left, right))
        }
        (
            TypeNodeKind::IndexedAccess {
                object_type: left_object,
                index_type: left_index,
            },
            TypeNodeKind::IndexedAccess {
                object_type: right_object,
                index_type: right_index,
            },
        ) => {
            type_nodes_equal_ignoring_spans(left_object, right_object)
                && type_nodes_equal_ignoring_spans(left_index, right_index)
        }
        _ => false,
    }
}
