//! Resolver members: core.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn class_instance_type_id(&mut self, class_name: &str) -> usize {
        if let Some(primitive) = std_prelude_instance_type(class_name) {
            return self.intern_type(primitive);
        }
        let parameters = self
            .classes
            .get(class_name)
            .map(|info| info.type_parameters.clone())
            .unwrap_or_default();
        if parameters.is_empty() {
            return self.intern_type(StaticType::Class(class_name.to_owned()));
        }
        let unknown = self.intern_type(StaticType::Unknown);
        self.intern_type(StaticType::GenericClass {
            name: class_name.to_owned(),
            arguments: vec![unknown; parameters.len()],
        })
    }

    pub(in crate::resolve) fn class_method_matches_standard_signature(
        &mut self,
        method: &CallableContract,
        signature: &StaticProtocolSignature,
        receiver: usize,
    ) -> ContractCompatibility {
        let expected_count = signature.parameters.len();
        if required_callable_parameter_count(method) > expected_count {
            return ContractCompatibility::Mismatch;
        }
        if maximum_callable_parameter_count(method).is_some_and(|count| count < expected_count) {
            return ContractCompatibility::Mismatch;
        }

        let substitutions = HashMap::from([("this".to_owned(), receiver)]);
        let mut unknown = false;
        for (index, expected) in signature.parameters.iter().enumerate() {
            let Some(parameter) = method.parameters.get(index) else {
                unknown = true;
                continue;
            };
            let Some(type_node) = &parameter.type_node else {
                unknown = true;
                continue;
            };
            let Some(actual) = self.static_type_for_annotation_inner(
                type_node,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                unknown = true;
                continue;
            };
            if !self.static_types_compatible(*expected, actual) {
                return ContractCompatibility::Mismatch;
            }
        }

        let actual_return = if let Some(return_type) = &method.return_type {
            self.static_type_for_annotation_inner(return_type, &substitutions, &mut HashSet::new())
        } else {
            method.inferred_return_type.map(|inferred| {
                let slot = self.intern_type(StaticType::This(None));
                self.resolve_static_type_parameters(
                    inferred,
                    &HashMap::from([(slot, receiver)]),
                    &mut HashSet::new(),
                )
            })
        };
        let Some(actual_return) = actual_return else {
            return ContractCompatibility::Unknown;
        };
        if method.is_async && matches!(self.types[signature.return_type], StaticType::Void) {
            return ContractCompatibility::Mismatch;
        }
        if !self.static_types_compatible(signature.return_type, actual_return) {
            return ContractCompatibility::Mismatch;
        }
        if unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Compatible
        }
    }

    pub(in crate::resolve) fn interface_type_parts(
        &self,
        type_id: usize,
    ) -> Option<(String, Vec<usize>)> {
        match self.types.get(type_id)? {
            StaticType::Interface(name) => Some((name.clone(), Vec::new())),
            StaticType::GenericInterface { name, arguments } => {
                Some((name.clone(), arguments.clone()))
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn inferred_named_type_arguments(
        &mut self,
        actual: usize,
        expected_name: &str,
    ) -> Option<Vec<usize>> {
        self.inferred_named_type_arguments_inner(actual, expected_name, &mut HashSet::new())
    }

    pub(in crate::resolve) fn inferred_named_type_arguments_inner(
        &mut self,
        actual: usize,
        expected_name: &str,
        visited: &mut HashSet<String>,
    ) -> Option<Vec<usize>> {
        let (name, arguments) = match self.types.get(actual).cloned()? {
            StaticType::Class(name) | StaticType::Interface(name) => (name, Vec::new()),
            StaticType::GenericClass { name, arguments }
            | StaticType::GenericInterface { name, arguments } => (name, arguments),
            StaticType::Array(element) => (
                self.standard_nominal_origin_for_export("Array")
                    .unwrap_or_else(|| "Array".to_owned()),
                vec![element],
            ),
            StaticType::ReadonlyArray(element) => (
                self.standard_nominal_origin_for_export("ReadonlyArray")
                    .unwrap_or_else(|| "ReadonlyArray".to_owned()),
                vec![element],
            ),
            StaticType::Promise { value, error } => (
                self.standard_nominal_origin_for_export("Promise")
                    .unwrap_or_else(|| "Promise".to_owned()),
                vec![value, error],
            ),
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                let element = if elements.is_empty() {
                    self.intern_type(StaticType::Never)
                } else {
                    self.intern_union(elements)
                };
                let name = match self.types.get(actual).cloned()? {
                    StaticType::Tuple(_) => self
                        .standard_nominal_origin_for_export("Array")
                        .unwrap_or_else(|| "Array".to_owned()),
                    _ => self
                        .standard_nominal_origin_for_export("ReadonlyArray")
                        .unwrap_or_else(|| "ReadonlyArray".to_owned()),
                };
                (name, vec![element])
            }
            StaticType::Intersection(members) => {
                for member in members {
                    if let Some(arguments) =
                        self.inferred_named_type_arguments_inner(member, expected_name, visited)
                    {
                        return Some(arguments);
                    }
                }
                return None;
            }
            _ => return None,
        };
        if name == expected_name
            || self
                .canonical_type_name(&name)
                .is_some_and(|canonical| canonical == expected_name)
        {
            return Some(arguments);
        }
        let visit_key = format!("{name}<{arguments:?}>");
        if !visited.insert(visit_key) {
            return None;
        }

        if let Some(contract) = self.interfaces.get(&name).cloned() {
            let substitutions =
                self.type_parameter_substitutions(&contract.type_parameters, &arguments);
            for base in &contract.base_types {
                let Some(base_id) = self.static_type_for_annotation_inner(
                    base,
                    &substitutions,
                    &mut HashSet::new(),
                ) else {
                    continue;
                };
                if let Some(found) =
                    self.inferred_named_type_arguments_inner(base_id, expected_name, visited)
                {
                    return Some(found);
                }
            }
            return None;
        }

        let info = self.classes.get(&name).cloned()?;
        let substitutions = self.class_type_substitutions(&name, &arguments);
        for implemented in &info.implemented_interface_types {
            let Some(implemented_id) = self.static_type_for_annotation_inner(
                implemented,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if let Some(found) =
                self.inferred_named_type_arguments_inner(implemented_id, expected_name, visited)
            {
                return Some(found);
            }
        }
        for base in &info.base_types {
            let Some(base_id) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            if let Some(found) =
                self.inferred_named_type_arguments_inner(base_id, expected_name, visited)
            {
                return Some(found);
            }
        }
        None
    }

    pub(in crate::resolve) fn class_member_contract(
        &self,
        class_name: &str,
        member_name: &str,
        visited: &mut HashSet<String>,
    ) -> Option<ClassMemberContract> {
        self.class_member_contract_in_position(class_name, member_name, false, visited)
    }

    pub(in crate::resolve) fn class_member_contract_in_position(
        &self,
        class_name: &str,
        member_name: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> Option<ClassMemberContract> {
        self.class_member_contract_with_substitutions(
            class_name,
            member_name,
            is_static,
            &HashMap::new(),
            visited,
        )
    }

    pub(in crate::resolve) fn class_member_contract_with_substitutions(
        &self,
        class_name: &str,
        member_name: &str,
        is_static: bool,
        substitutions: &HashMap<String, TypeNode>,
        visited: &mut HashSet<String>,
    ) -> Option<ClassMemberContract> {
        if !visited.insert(class_name.to_owned()) {
            return None;
        }
        let info = self.classes.get(class_name)?;
        let properties = if is_static {
            &info.static_properties
        } else {
            &info.instance_properties
        };
        let methods = if is_static {
            &info.static_methods
        } else {
            &info.instance_methods
        };
        if let Some(property) = properties.get(member_name) {
            return Some(substitute_class_member_contract(
                &ClassMemberContract::Property(Box::new(property.clone())),
                substitutions,
            ));
        }
        if let Some(methods) = methods.get(member_name) {
            return Some(substitute_class_member_contract(
                &ClassMemberContract::Method(methods.clone()),
                substitutions,
            ));
        }
        for (index, base) in info.bases.iter().enumerate() {
            let base_substitutions = info
                .base_types
                .get(index)
                .map(|base_type| {
                    let base_type = substitute_type_node(base_type, substitutions);
                    let arguments = type_node_arguments(&base_type);
                    let parameters = self
                        .classes
                        .get(base)
                        .map(|info| info.type_parameters.clone())
                        .unwrap_or_default();
                    parameters
                        .iter()
                        .enumerate()
                        .filter_map(|(index, parameter)| {
                            arguments
                                .get(index)
                                .or(parameter.default.as_ref())
                                .cloned()
                                .map(|argument| (parameter.name.name.clone(), argument))
                        })
                        .collect::<HashMap<_, _>>()
                })
                .unwrap_or_default();
            if let Some(contract) = self.class_member_contract_with_substitutions(
                base,
                member_name,
                is_static,
                &base_substitutions,
                visited,
            ) {
                return Some(contract);
            }
            if !self.classes.contains_key(base) {
                return None;
            }
        }
        None
    }

    pub(in crate::resolve) fn resolve_type_parameter_substitutions(
        &mut self,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
        outer: &HashMap<String, usize>,
    ) -> HashMap<String, usize> {
        let mut substitutions = outer.clone();
        for (index, parameter) in parameters.iter().enumerate() {
            let argument = arguments.get(index).or(parameter.default.as_ref());
            let Some(argument) = argument else {
                continue;
            };
            let Some(type_id) = self.static_type_for_annotation_inner(
                argument,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            substitutions.insert(parameter.name.name.clone(), type_id);
        }
        substitutions
    }
}
