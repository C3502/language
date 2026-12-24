//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn infer_generic_type_arguments(
        &mut self,
        expected: &TypeNode,
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        if let TypeNodeKind::Named { name, arguments } = &expected.kind {
            if arguments.is_empty() && generic_names.contains(&name.name) {
                return self.unify_type_argument(&name.name, actual, substitutions);
            }
        }
        if let Some(StaticType::Union(members)) = self.types.get(actual).cloned() {
            for member in members {
                self.infer_generic_type_arguments(expected, member, generic_names, substitutions)?;
            }
            return Ok(());
        }
        match &expected.kind {
            TypeNodeKind::Named { arguments, .. } if arguments.is_empty() => Ok(()),
            TypeNodeKind::Named { name, arguments }
                if matches!(name.name.as_str(), "Array" | "ReadonlyArray")
                    && arguments.len() == 1 =>
            {
                let Some(actual) = self.inferred_array_element_type(actual) else {
                    return Ok(());
                };
                self.infer_generic_type_arguments(
                    &arguments[0],
                    actual,
                    generic_names,
                    substitutions,
                )
            }
            TypeNodeKind::Named { name, arguments }
                if name.name == "Promise" && !arguments.is_empty() =>
            {
                let Some(StaticType::Promise { value, error }) = self.types.get(actual).cloned()
                else {
                    return Ok(());
                };
                self.infer_generic_type_arguments(
                    &arguments[0],
                    value,
                    generic_names,
                    substitutions,
                )?;
                if let Some(error_type) = arguments.get(1) {
                    self.infer_generic_type_arguments(
                        error_type,
                        error,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Named { name, arguments }
                if self.classes.contains_key(&name.name)
                    || self.interfaces.contains_key(&name.name) =>
            {
                if let Some(actual_arguments) =
                    self.inferred_named_type_arguments(actual, &name.name)
                {
                    for (expected, actual) in arguments.iter().zip(actual_arguments) {
                        self.infer_generic_type_arguments(
                            expected,
                            actual,
                            generic_names,
                            substitutions,
                        )?;
                    }
                    return Ok(());
                }
                self.infer_call_signature_interface_arguments(
                    &name.name,
                    arguments,
                    actual,
                    generic_names,
                    substitutions,
                )
            }
            TypeNodeKind::Array(inner) => {
                let Some(actual) = self.inferred_array_element_type(actual) else {
                    return Ok(());
                };
                self.infer_generic_type_arguments(inner, actual, generic_names, substitutions)
            }
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Optional(inner) => {
                self.infer_generic_type_arguments(inner, actual, generic_names, substitutions)
            }
            TypeNodeKind::Union(members) => {
                let formals: Vec<TypeParameter> = generic_names
                    .iter()
                    .map(|name| TypeParameter {
                        span: Span::empty(0),
                        name: Identifier::new(Span::empty(0), name.clone()),
                        constraint: None,
                        default: None,
                    })
                    .collect();
                let mut candidates = Vec::new();
                for member in members {
                    let has_generic =
                        type_node_has_unresolved_parameter(member, &formals, &HashMap::new());
                    if !has_generic {
                        if let Some(concrete) = self.static_type_for_annotation(member) {
                            if self.static_types_compatible(concrete, actual) {
                                return Ok(());
                            }
                        }
                    } else {
                        candidates.push(member);
                    }
                }
                for candidate in candidates {
                    self.infer_generic_type_arguments(
                        candidate,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Intersection(members) => {
                for member in members {
                    self.infer_generic_type_arguments(
                        member,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Tuple(elements) => {
                let Some(StaticType::Tuple(actual) | StaticType::ReadonlyTuple(actual)) =
                    self.types.get(actual).cloned()
                else {
                    return Ok(());
                };
                let rest_index = elements
                    .iter()
                    .position(|element| matches!(element.kind, TypeNodeKind::Rest(_)));
                let fixed_count = rest_index.unwrap_or(elements.len());
                if rest_index.is_none() && elements.len() != actual.len() {
                    return Ok(());
                }
                for (expected, actual) in elements
                    .iter()
                    .take(fixed_count)
                    .zip(actual.iter().copied())
                {
                    self.infer_generic_type_arguments(
                        expected,
                        actual,
                        generic_names,
                        substitutions,
                    )?;
                }
                if let Some(rest_index) = rest_index {
                    let TypeNodeKind::Rest(inner) = &elements[rest_index].kind else {
                        return Ok(());
                    };
                    if let Some(tail) = actual.get(rest_index..) {
                        let tuple = self.intern_type(StaticType::Tuple(tail.to_vec()));
                        self.infer_generic_type_arguments(
                            inner,
                            tuple,
                            generic_names,
                            substitutions,
                        )?;
                    }
                }
                Ok(())
            }
            TypeNodeKind::Function(function) => {
                let Some(StaticType::Function { signatures }) = self.types.get(actual).cloned()
                else {
                    return Ok(());
                };
                for signature in signatures {
                    for (index, expected_parameter) in function.parameters.iter().enumerate() {
                        let Some(actual_parameter) = signature.parameters.get(index) else {
                            continue;
                        };
                        self.infer_generic_type_arguments(
                            &expected_parameter.type_node,
                            actual_parameter.type_id,
                            generic_names,
                            substitutions,
                        )?;
                    }
                    self.infer_generic_type_arguments(
                        &function.type_node,
                        signature.return_type,
                        generic_names,
                        substitutions,
                    )?;
                }
                Ok(())
            }
            TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => self.infer_generic_type_arguments(inner, actual, generic_names, substitutions),
            _ => Ok(()),
        }
    }

    /// Infers type arguments from a function value passed where a
    /// call-signature interface (such as `Array.Mapper<T, U>`) is expected.
    /// The interface's type parameters are substituted with the expected type
    /// arguments before unifying the call signature with the actual function.
    pub(in crate::resolve) fn infer_call_signature_interface_arguments(
        &mut self,
        interface_name: &str,
        type_arguments: &[TypeNode],
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let Some(contract) = self.interfaces.get(interface_name).cloned() else {
            return Ok(());
        };
        let signatures = if contract.call_signatures.is_empty() {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if signatures.is_empty() {
            return Ok(());
        }
        let Some(StaticType::Function {
            signatures: actual_signatures,
        }) = self.types.get(actual).cloned()
        else {
            return Ok(());
        };
        let interface_substitutions = contract
            .type_parameters
            .iter()
            .zip(type_arguments)
            .map(|(parameter, argument)| (parameter.name.name.clone(), argument.clone()))
            .collect::<HashMap<_, _>>();
        for signature in signatures {
            if !signature.type_parameters.is_empty() {
                continue;
            }
            for actual_signature in &actual_signatures {
                if actual_signature.is_construct != signature.is_construct {
                    continue;
                }
                for (index, parameter) in signature.parameters.iter().enumerate() {
                    let Some(expected) = parameter.type_node.as_ref() else {
                        continue;
                    };
                    let Some(actual_parameter) = actual_signature.parameters.get(index) else {
                        break;
                    };
                    let expected = substitute_type_node(expected, &interface_substitutions);
                    self.infer_generic_type_arguments(
                        &expected,
                        actual_parameter.type_id,
                        generic_names,
                        substitutions,
                    )?;
                }
                if let Some(expected) = signature.return_type.as_ref() {
                    let expected = substitute_type_node(expected, &interface_substitutions);
                    self.infer_generic_type_arguments(
                        &expected,
                        actual_signature.return_type,
                        generic_names,
                        substitutions,
                    )?;
                }
            }
        }
        Ok(())
    }

    pub(in crate::resolve) fn inferred_array_element_type(
        &mut self,
        actual: usize,
    ) -> Option<usize> {
        match self.types.get(actual).cloned() {
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => Some(element),
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                Some(if elements.is_empty() {
                    self.intern_type(StaticType::Never)
                } else {
                    self.intern_union(elements)
                })
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn infer_rest_argument(
        &mut self,
        expected: &TypeNode,
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let expected = rest_element_type_node(expected).unwrap_or(expected);
        self.infer_generic_type_arguments(expected, actual, generic_names, substitutions)
    }

    pub(in crate::resolve) fn infer_spread_argument(
        &mut self,
        expected: &TypeNode,
        is_rest: bool,
        actual: usize,
        generic_names: &HashSet<String>,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let expected = if is_rest {
            rest_element_type_node(expected).unwrap_or(expected)
        } else {
            expected
        };
        match self.types.get(actual).cloned() {
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                for element in elements {
                    self.infer_generic_type_arguments(
                        expected,
                        element,
                        generic_names,
                        substitutions,
                    )?;
                }
            }
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.infer_generic_type_arguments(expected, element, generic_names, substitutions)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(in crate::resolve) fn unify_type_argument(
        &mut self,
        name: &str,
        actual: usize,
        substitutions: &mut HashMap<String, usize>,
    ) -> Result<(), CallInferenceFailure> {
        let Some(existing) = substitutions.get(name).copied() else {
            substitutions.insert(name.to_owned(), actual);
            return Ok(());
        };
        if existing == actual {
            return Ok(());
        }
        let Some(common) = self.common_type_for_values(&[existing, actual]) else {
            return Err(CallInferenceFailure::Conflict {
                parameter: name.to_owned(),
                first: existing,
                second: actual,
            });
        };
        substitutions.insert(name.to_owned(), common);
        Ok(())
    }
}
