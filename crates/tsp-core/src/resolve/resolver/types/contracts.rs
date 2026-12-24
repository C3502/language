//! Resolver types: contracts.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn intersection_conflicts(
        &mut self,
        left_id: usize,
        right_id: usize,
    ) -> bool {
        let (Some(left), Some(right)) = (
            self.types.get(left_id).cloned(),
            self.types.get(right_id).cloned(),
        ) else {
            return false;
        };
        let primitive = |static_type: &StaticType| {
            matches!(
                static_type,
                StaticType::Int
                    | StaticType::String
                    | StaticType::Boolean
                    | StaticType::Float
                    | StaticType::Symbol
                    | StaticType::Null
                    | StaticType::Undefined
                    | StaticType::Literal(_)
            )
        };
        if primitive(&left) && primitive(&right) {
            return !self.static_types_compatible(left_id, right_id)
                && !self.static_types_compatible(right_id, left_id);
        }
        match (left, right) {
            (StaticType::Class(left), StaticType::Class(right))
            | (
                StaticType::GenericClass { name: left, .. },
                StaticType::GenericClass { name: right, .. },
            )
            | (StaticType::Class(left), StaticType::GenericClass { name: right, .. })
            | (StaticType::GenericClass { name: left, .. }, StaticType::Class(right)) => {
                !self.class_derives_from(&left, &right) && !self.class_derives_from(&right, &left)
            }
            _ => false,
        }
    }

    pub(in crate::resolve) fn interface_contract_instance(
        &self,
        static_type: &StaticType,
    ) -> Option<(InterfaceContract, HashMap<String, usize>)> {
        let (name, arguments) = match static_type {
            StaticType::Interface(name) => (name, &[][..]),
            StaticType::GenericInterface { name, arguments } => (name, arguments.as_slice()),
            _ => return None,
        };
        let local = self.interfaces.get(name)?.clone();
        let contract = self.effective_interface_contract(name, arguments, &mut HashSet::new())?;
        let substitutions = local
            .type_parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| (parameter.name.name.clone(), *argument))
            .collect();
        Some((contract, substitutions))
    }

    pub(in crate::resolve) fn effective_interface_contract(
        &self,
        name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<InterfaceContract> {
        let arguments = arguments
            .iter()
            .map(|argument| {
                self.type_node_for_static_type_argument(*argument)
                    .unwrap_or_else(|| std_type_node("unknown").expect("unknown type node"))
            })
            .collect::<Vec<_>>();
        self.effective_interface_contract_nodes(name, &arguments, visited)
    }

    pub(in crate::resolve) fn effective_interface_contract_nodes(
        &self,
        name: &str,
        arguments: &[TypeNode],
        visited: &mut HashSet<String>,
    ) -> Option<InterfaceContract> {
        let mut contract = self.interfaces.get(name)?.clone();
        let key = format!(
            "{name}<{}>",
            arguments.iter().map(type_key).collect::<Vec<_>>().join(",")
        );
        if !visited.insert(key.clone()) {
            return Some(contract);
        }
        let substitutions = contract
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments
                    .get(index)
                    .or(parameter.default.as_ref())
                    .map(|argument| (parameter.name.name.clone(), argument.clone()))
            })
            .collect::<HashMap<_, _>>();
        let base_types = contract.base_types.clone();
        for base_type in base_types {
            let base_type = substitute_type_node(&base_type, &substitutions);
            let Some(base_name) = self.canonical_type_node_name(&base_type) else {
                continue;
            };
            let base_arguments = type_node_arguments(&base_type);
            let Some(base) =
                self.effective_interface_contract_nodes(&base_name, base_arguments, visited)
            else {
                continue;
            };
            if contract.call_signatures.is_empty()
                && contract.construct_signatures.is_empty()
                && base.call_signatures.is_empty()
                && base.construct_signatures.is_empty()
                && base.static_properties.is_empty()
                && base.static_methods.is_empty()
            {
                continue;
            }
            contract.call_signatures.extend(base.call_signatures);
            contract
                .construct_signatures
                .extend(base.construct_signatures);
            for (name, property) in base.static_properties {
                contract.static_properties.entry(name).or_insert(property);
            }
            for (name, methods) in base.static_methods {
                contract
                    .static_methods
                    .entry(name)
                    .or_default()
                    .extend(methods);
            }
        }
        visited.remove(&key);
        Some(contract)
    }

    pub(in crate::resolve) fn interface_is_construct_interface(
        &self,
        name: &str,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(name.to_owned()) {
            return false;
        }
        let Some(contract) = self.interfaces.get(name) else {
            return false;
        };
        !contract.construct_signatures.is_empty()
            || contract.base_types.iter().any(|base| {
                self.canonical_type_node_name(base)
                    .is_some_and(|name| self.interface_is_construct_interface(&name, visited))
            })
    }

    pub(in crate::resolve) fn interface_function_signatures(
        &mut self,
        type_id: usize,
    ) -> Option<Vec<StaticFunctionSignature>> {
        let static_type = self.types.get(type_id)?.clone();
        let (contract, substitutions) = self.interface_contract_instance(&static_type)?;
        let signatures = if contract.call_signatures.is_empty() {
            contract.construct_signatures
        } else {
            contract.call_signatures
        };
        if signatures.is_empty() {
            return None;
        }
        Some(
            signatures
                .iter()
                .map(|signature| {
                    self.static_function_signature_for_contract_with_substitutions(
                        signature,
                        &substitutions,
                    )
                })
                .collect(),
        )
    }

    pub(in crate::resolve) fn interface_call_return_type(
        &mut self,
        type_id: usize,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let static_type = self.types.get(type_id)?.clone();
        let (contract, base_substitutions) = self.interface_contract_instance(&static_type)?;
        let contracts = if contract.call_signatures.is_empty() {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if contracts.is_empty() {
            return None;
        }
        self.generic_call_return(
            contracts,
            type_arguments,
            arguments,
            trailing_closure,
            &base_substitutions,
            contextual_return_type,
        )
    }

    pub(in crate::resolve) fn direct_call_contract_groups(
        &self,
        type_id: usize,
        is_new: bool,
    ) -> Vec<Vec<CallableContractInstance>> {
        let Some(static_type) = self.types.get(type_id).cloned() else {
            return Vec::new();
        };
        match static_type {
            StaticType::Interface(_) | StaticType::GenericInterface { .. } => {
                let Some((contract, substitutions)) =
                    self.interface_contract_instance(&static_type)
                else {
                    return Vec::new();
                };
                let contracts = if is_new || contract.call_signatures.is_empty() {
                    &contract.construct_signatures
                } else {
                    &contract.call_signatures
                };
                if contracts.is_empty() {
                    return Vec::new();
                }
                vec![contracts
                    .iter()
                    .cloned()
                    .map(|contract| CallableContractInstance {
                        contract,
                        substitutions: substitutions.clone(),
                    })
                    .collect()]
            }
            StaticType::Intersection(members) => members
                .into_iter()
                .flat_map(|member| self.direct_call_contract_groups(member, is_new))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(in crate::resolve) fn intersection_call_return_type(
        &mut self,
        type_id: usize,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
        trailing_closure: bool,
        contextual_return_type: Option<usize>,
    ) -> Option<usize> {
        let groups = self.direct_call_contract_groups(type_id, false);
        let mut returns = Vec::new();
        for group in groups {
            if let Some(return_type) = self.generic_call_return_instances(
                &group,
                type_arguments,
                arguments,
                trailing_closure,
                contextual_return_type,
            ) {
                returns.push(return_type);
            }
        }
        match returns.as_slice() {
            [] => None,
            [only] => Some(*only),
            _ => Some(self.intern_intersection(returns)),
        }
    }

    pub(in crate::resolve) fn interface_construct_signatures(
        &mut self,
        type_id: usize,
    ) -> Option<Vec<StaticFunctionSignature>> {
        let static_type = self.types.get(type_id)?.clone();
        let (contract, substitutions) = self.interface_contract_instance(&static_type)?;
        if contract.construct_signatures.is_empty() {
            return None;
        }
        Some(
            contract
                .construct_signatures
                .iter()
                .map(|signature| {
                    self.static_function_signature_for_contract_with_substitutions(
                        signature,
                        &substitutions,
                    )
                })
                .collect(),
        )
    }

    pub(in crate::resolve) fn interface_accepts_function_signatures(
        &self,
        expected_id: usize,
        actual_signatures: &[StaticFunctionSignature],
    ) -> bool {
        let Some(expected) = self.types.get(expected_id) else {
            return false;
        };
        let Some((contract, substitutions)) = self.interface_contract_instance(expected) else {
            return false;
        };
        let is_construct = actual_signatures
            .first()
            .is_some_and(|signature| signature.is_construct);
        let expected_signatures = if is_construct {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if expected_signatures.is_empty() {
            return false;
        }
        let Some(substitutions) = contract
            .type_parameters
            .iter()
            .map(|parameter| {
                let argument = substitutions.get(&parameter.name.name)?;
                let argument = self.type_node_for_static_type_argument(*argument)?;
                Some((parameter.name.name.clone(), argument))
            })
            .collect::<Option<HashMap<_, _>>>()
        else {
            return false;
        };
        let r = expected_signatures.iter().all(|expected_signature| {
            actual_signatures.iter().any(|actual_signature| {
                self.contract_accepts_static_signature(
                    expected_signature,
                    &substitutions,
                    actual_signature,
                )
            })
        });
        r
    }

    pub(in crate::resolve) fn interface_callable_shape_substitutions(
        &self,
        contract: &InterfaceContract,
        arguments: &[usize],
    ) -> HashMap<String, String> {
        let mut substitutions = HashMap::new();
        for (index, parameter) in contract.type_parameters.iter().enumerate() {
            let shape = arguments
                .get(index)
                .map(|argument| self.static_type_shape_key(*argument))
                .or_else(|| {
                    parameter
                        .default
                        .as_ref()
                        .map(|default| self.type_node_shape_key(default, &substitutions))
                });
            if let Some(shape) = shape {
                substitutions.insert(parameter.name.name.clone(), shape);
            }
        }
        substitutions
    }

    pub(in crate::resolve) fn callable_shape_type_id(&self, shape: &str) -> Option<usize> {
        self.types.iter().enumerate().find_map(|(index, _)| {
            if self.static_type_shape_key(index) != shape {
                return None;
            }
            Some(index)
        })
    }

    pub(in crate::resolve) fn callable_type_node_assignable(
        &self,
        expected: &TypeNode,
        expected_substitutions: &HashMap<String, String>,
        actual: &TypeNode,
        actual_substitutions: &HashMap<String, String>,
        contravariant: bool,
    ) -> bool {
        let expected_shape = self.type_node_shape_key(expected, expected_substitutions);
        let actual_shape = self.type_node_shape_key(actual, actual_substitutions);
        if expected_shape == actual_shape {
            return true;
        }
        let (Some(expected_id), Some(actual_id)) = (
            self.callable_shape_type_id(&expected_shape),
            self.callable_shape_type_id(&actual_shape),
        ) else {
            return false;
        };
        if contravariant {
            self.static_types_compatible(actual_id, expected_id)
        } else {
            self.static_types_compatible(expected_id, actual_id)
        }
    }

    pub(in crate::resolve) fn callable_contracts_shape_compatible(
        &self,
        expected: &CallableContract,
        expected_substitutions: &HashMap<String, String>,
        actual: &CallableContract,
        actual_substitutions: &HashMap<String, String>,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }
        if actual.type_parameters.len() < expected.type_parameters.len() {
            return false;
        }
        let actual_minimum = required_callable_parameter_count(actual);
        let expected_minimum = required_callable_parameter_count(expected);
        if actual_minimum > expected_minimum {
            return false;
        }
        match (
            maximum_callable_parameter_count(expected),
            maximum_callable_parameter_count(actual),
        ) {
            (Some(_), Some(_)) => {}
            (None, Some(_)) => return false,
            _ => {}
        }

        let mut expected_types = expected_substitutions.clone();
        for (expected_parameter, actual_parameter) in
            expected.type_parameters.iter().zip(&actual.type_parameters)
        {
            expected_types.insert(
                expected_parameter.name.name.clone(),
                actual_parameter.name.name.clone(),
            );
        }
        for (expected_parameter, actual_parameter) in
            expected.type_parameters.iter().zip(&actual.type_parameters)
        {
            match (
                expected_parameter.constraint.as_ref(),
                actual_parameter.constraint.as_ref(),
            ) {
                (None, Some(_)) => return false,
                (Some(expected_constraint), Some(actual_constraint))
                    if !self.callable_type_node_assignable(
                        expected_constraint,
                        &expected_types,
                        actual_constraint,
                        actual_substitutions,
                        true,
                    ) =>
                {
                    return false;
                }
                _ => {}
            }
        }

        for (index, expected_parameter) in expected.parameters.iter().enumerate() {
            let actual_parameter = callable_parameter_for_argument(&actual.parameters, index);
            let Some(actual_parameter) = actual_parameter else {
                // A callback may ignore trailing parameters that the expected
                // signature provides, so fewer actual parameters is valid.
                continue;
            };
            match (
                expected_parameter.type_node.as_ref(),
                actual_parameter.type_node.as_ref(),
            ) {
                (None, _) => {}
                (Some(expected_type), Some(actual_type)) => {
                    let expected_type = if expected_parameter.is_rest {
                        rest_element_type_node(expected_type).unwrap_or(expected_type)
                    } else {
                        expected_type
                    };
                    let actual_type = if actual_parameter.is_rest {
                        rest_element_type_node(actual_type).unwrap_or(actual_type)
                    } else {
                        actual_type
                    };
                    if !self.callable_type_node_assignable(
                        expected_type,
                        &expected_types,
                        actual_type,
                        actual_substitutions,
                        true,
                    ) {
                        return false;
                    }
                }
                (Some(_), None) => return false,
            }
        }

        match (expected.return_type.as_ref(), actual.return_type.as_ref()) {
            (None, _) => true,
            (Some(expected_return), Some(actual_return)) => {
                let expected_shape = self.type_node_shape_key(expected_return, &expected_types);
                if expected_shape == "void" || expected_shape == "undefined" {
                    return true;
                }
                self.type_node_shape_key(actual_return, actual_substitutions) == "never"
                    || self.callable_type_node_assignable(
                        expected_return,
                        &expected_types,
                        actual_return,
                        actual_substitutions,
                        false,
                    )
            }
            (Some(_), None) => false,
        }
    }

    pub(in crate::resolve) fn interface_contracts_structurally_compatible(
        &self,
        expected_id: usize,
        actual_id: usize,
    ) -> bool {
        let (Some(expected), Some(actual)) =
            (self.types.get(expected_id), self.types.get(actual_id))
        else {
            return false;
        };
        let Some((expected_contract, expected_arguments)) =
            self.interface_contract_instance(expected)
        else {
            return false;
        };
        let Some((actual_contract, actual_arguments)) = self.interface_contract_instance(actual)
        else {
            return false;
        };
        let expected_calls = !expected_contract.call_signatures.is_empty();
        let expected_constructs = !expected_contract.construct_signatures.is_empty();
        if expected_calls == expected_constructs {
            return false;
        }
        let expected_signatures = if expected_calls {
            &expected_contract.call_signatures
        } else {
            &expected_contract.construct_signatures
        };
        let actual_signatures = if expected_calls {
            &actual_contract.call_signatures
        } else {
            &actual_contract.construct_signatures
        };
        if actual_signatures.is_empty() {
            return false;
        }
        let expected_arguments = expected_contract
            .type_parameters
            .iter()
            .filter_map(|parameter| expected_arguments.get(&parameter.name.name).copied())
            .collect::<Vec<_>>();
        let actual_arguments = actual_contract
            .type_parameters
            .iter()
            .filter_map(|parameter| actual_arguments.get(&parameter.name.name).copied())
            .collect::<Vec<_>>();
        let expected_substitutions =
            self.interface_callable_shape_substitutions(&expected_contract, &expected_arguments);
        let actual_substitutions =
            self.interface_callable_shape_substitutions(&actual_contract, &actual_arguments);
        if !expected_signatures.iter().all(|expected_signature| {
            actual_signatures.iter().any(|actual_signature| {
                self.callable_contracts_shape_compatible(
                    expected_signature,
                    &expected_substitutions,
                    actual_signature,
                    &actual_substitutions,
                )
            })
        }) {
            return false;
        }
        if !expected_constructs {
            return true;
        }
        for (name, expected_property) in &expected_contract.static_properties {
            if name == "prototype" {
                continue;
            }
            let Some(actual_property) = actual_contract.static_properties.get(name) else {
                if expected_property.optional {
                    continue;
                }
                return false;
            };
            if !expected_property.optional && actual_property.optional {
                return false;
            }
            if !expected_property.readonly && actual_property.readonly {
                return false;
            }
            match (
                expected_property.type_node.as_ref(),
                actual_property.type_node.as_ref(),
            ) {
                (Some(expected_type), Some(actual_type)) => {
                    if expected_property.readonly {
                        if !self.callable_type_node_assignable(
                            expected_type,
                            &expected_substitutions,
                            actual_type,
                            &actual_substitutions,
                            false,
                        ) {
                            return false;
                        }
                    } else if self.type_node_shape_key(expected_type, &expected_substitutions)
                        != self.type_node_shape_key(actual_type, &actual_substitutions)
                    {
                        return false;
                    }
                }
                (Some(_), None) => return false,
                _ => {}
            }
        }
        for (name, expected_methods) in &expected_contract.static_methods {
            let Some(actual_methods) = actual_contract.static_methods.get(name) else {
                if expected_methods.iter().all(|method| method.optional) {
                    continue;
                }
                return false;
            };
            if !expected_methods.iter().all(|expected_method| {
                actual_methods.iter().any(|actual_method| {
                    (!actual_method.optional || expected_method.optional)
                        && self.callable_contracts_shape_compatible(
                            expected_method,
                            &expected_substitutions,
                            actual_method,
                            &actual_substitutions,
                        )
                })
            }) {
                return false;
            }
        }
        true
    }

    pub(in crate::resolve) fn interface_accepts_function_contracts(
        &mut self,
        expected_id: usize,
        actual_contracts: &[CallableContract],
    ) -> bool {
        let Some(expected) = self.types.get(expected_id).cloned() else {
            return false;
        };
        let Some((contract, substitutions)) = self.interface_contract_instance(&expected) else {
            return false;
        };
        let is_construct = actual_contracts
            .first()
            .is_some_and(|contract| contract.is_construct);
        let expected_signatures = if is_construct {
            &contract.construct_signatures
        } else {
            &contract.call_signatures
        };
        if expected_signatures.is_empty() {
            return false;
        }
        expected_signatures.iter().all(|expected_signature| {
            actual_contracts.iter().any(|actual_contract| {
                self.callable_contract_assignable(
                    expected_signature,
                    &substitutions,
                    actual_contract,
                )
            })
        })
    }

    pub(in crate::resolve) fn callable_contract_assignable(
        &mut self,
        expected: &CallableContract,
        expected_substitutions: &HashMap<String, usize>,
        actual: &CallableContract,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }
        let expected_signature = self.static_function_signature_for_contract_with_substitutions(
            expected,
            expected_substitutions,
        );
        let actual_signature = self.static_function_signature_for_contract(actual);
        self.static_function_signature_assignable(&expected_signature, &actual_signature)
    }

    pub(in crate::resolve) fn contract_accepts_static_signature(
        &self,
        expected: &CallableContract,
        substitutions: &HashMap<String, TypeNode>,
        actual: &StaticFunctionSignature,
    ) -> bool {
        if expected.is_construct != actual.is_construct {
            return false;
        }
        if expected.is_construct {
            if let Some(owner) = actual.constructor_owner.as_deref() {
                if self.classes.get(owner).is_some_and(|info| {
                    info.is_abstract
                        || info.constructor_access.unwrap_or(MemberAccess::Public)
                            != MemberAccess::Public
                }) {
                    return false;
                }
            }
        }
        if actual.type_parameters.len() < expected.type_parameters.len() {
            return false;
        }
        for (index, expected_parameter) in expected.type_parameters.iter().enumerate() {
            let actual_parameter = actual.type_parameters.get(index);
            match (
                expected_parameter.constraint.as_ref(),
                actual_parameter.and_then(|parameter| parameter.constraint),
            ) {
                (None, None) => {}
                (None, Some(_)) => return false,
                (Some(_), None) => {}
                (Some(expected_constraint), Some(actual_constraint)) => {
                    if !matches!(self.types.get(actual_constraint), Some(StaticType::Unknown))
                        && !self.type_node_satisfies_static_type(
                            expected_constraint,
                            substitutions,
                            actual_constraint,
                            &mut HashSet::new(),
                        )
                    {
                        return false;
                    }
                }
            }
        }
        let expected_minimum = required_callable_parameter_count(expected);
        let actual_minimum = static_function_minimum_arity(actual);
        if actual_minimum > expected_minimum {
            return false;
        }
        let expected_maximum = if expected
            .parameters
            .last()
            .is_some_and(|parameter| parameter.is_rest)
        {
            None
        } else {
            Some(expected.parameters.len())
        };
        let actual_maximum = static_function_maximum_arity(actual);
        match (expected_maximum, actual_maximum) {
            (Some(_), Some(_)) => {}
            (Some(_), None) => {}
            (None, Some(_)) => return false,
            _ => {}
        }

        for (index, expected_parameter) in expected.parameters.iter().enumerate() {
            let actual_parameter = actual.parameters.get(index).or_else(|| {
                actual
                    .parameters
                    .last()
                    .filter(|parameter| parameter.is_rest)
            });
            let Some(actual_parameter) = actual_parameter else {
                // A callback may ignore trailing parameters that the expected
                // signature provides, so fewer actual parameters is valid.
                continue;
            };
            let Some(expected_type) = expected_parameter.type_node.as_ref() else {
                continue;
            };
            if !matches!(
                self.types.get(actual_parameter.type_id),
                Some(StaticType::Unknown)
            ) && !self.type_node_satisfies_static_type(
                expected_type,
                substitutions,
                actual_parameter.type_id,
                &mut HashSet::new(),
            ) {
                return false;
            }
        }

        let Some(expected_return) = expected.return_type.as_ref() else {
            return false;
        };
        matches!(self.types.get(actual.return_type), Some(StaticType::Never))
            || self.static_type_assignable_to_type_node(
                actual.return_type,
                expected_return,
                substitutions,
            )
    }
}
