//! Resolver compatibility: variance checking.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn generic_arguments_compatible_by_variance(
        &self,
        name: &str,
        expected_arguments: &[usize],
        actual_arguments: &[usize],
    ) -> bool {
        if expected_arguments == actual_arguments {
            return true;
        }
        let Some(contract) = self.interfaces.get(name) else {
            return false;
        };
        let parameters = contract
            .type_parameters
            .iter()
            .map(|parameter| parameter.name.name.as_str())
            .collect::<Vec<_>>();
        for (index, (expected, actual)) in
            expected_arguments.iter().zip(actual_arguments).enumerate()
        {
            let Some(parameter) = parameters.get(index) else {
                return false;
            };
            let variance = self.interface_parameter_variance(name, parameter);
            let covariant = self.static_types_compatible(*expected, *actual);
            let contravariant = self.static_types_compatible(*actual, *expected);
            let compatible = match variance {
                TypeParameterVariance::Covariant => covariant,
                TypeParameterVariance::Contravariant => contravariant,
                TypeParameterVariance::Invariant => covariant && contravariant,
                TypeParameterVariance::Absent => true,
            };
            if !compatible {
                return false;
            }
        }
        true
    }

    pub(in crate::resolve) fn interface_parameter_variance(
        &self,
        name: &str,
        parameter: &str,
    ) -> TypeParameterVariance {
        self.interface_parameter_variance_with_visited(name, parameter, &mut HashSet::new())
    }

    pub(in crate::resolve) fn interface_parameter_variance_with_visited(
        &self,
        name: &str,
        parameter: &str,
        visited: &mut HashSet<(String, String)>,
    ) -> TypeParameterVariance {
        let Some(contract) = self.interfaces.get(name) else {
            return TypeParameterVariance::Invariant;
        };
        if !contract
            .type_parameters
            .iter()
            .any(|candidate| candidate.name.name == parameter)
        {
            return TypeParameterVariance::Absent;
        }
        let key = (name.to_owned(), parameter.to_owned());
        if !visited.insert(key.clone()) {
            // Coinductively assume a recursive occurrence preserves the
            // polarity of the surrounding position. Concrete writes or
            // inputs still mark the parameter invariant/contravariant.
            return TypeParameterVariance::Covariant;
        }
        // Type parameters with defaults (for example `Iterator`'s `Output`
        // defaulting to `IteratorResult<T, R>`) can forward the parameter
        // being analysed through their default. Expand those defaults so the
        // variance walk observes the real occurrence.
        let parameter_defaults = contract
            .type_parameters
            .iter()
            .filter(|candidate| candidate.name.name != parameter)
            .filter_map(|parameter| {
                parameter
                    .default
                    .as_ref()
                    .map(|default| (parameter.name.name.clone(), default.clone()))
            })
            .collect::<HashMap<_, _>>();
        let mut walk = VarianceWalk::default();
        for property in contract
            .properties
            .values()
            .chain(contract.default_properties.values())
        {
            let Some(type_node) = &property.type_node else {
                continue;
            };
            let type_node = substitute_type_node(type_node, &parameter_defaults);
            if property.readonly {
                self.walk_type_variance(
                    &type_node,
                    parameter,
                    VariancePolarity::Covariant,
                    &mut walk,
                    visited,
                );
            } else {
                self.walk_invariant_type_variance(&type_node, parameter, &mut walk, visited);
            }
        }
        for methods in contract
            .methods
            .values()
            .chain(contract.default_methods.values())
            .chain(contract.static_methods.values())
        {
            for method in methods {
                self.walk_callable_contract_variance_with_defaults(
                    method,
                    parameter,
                    &parameter_defaults,
                    &mut walk,
                    visited,
                );
            }
        }
        for property in contract.static_properties.values() {
            let Some(type_node) = &property.type_node else {
                continue;
            };
            let type_node = substitute_type_node(type_node, &parameter_defaults);
            if property.readonly {
                self.walk_type_variance(
                    &type_node,
                    parameter,
                    VariancePolarity::Covariant,
                    &mut walk,
                    visited,
                );
            } else {
                self.walk_invariant_type_variance(&type_node, parameter, &mut walk, visited);
            }
        }
        for signature in contract
            .call_signatures
            .iter()
            .chain(&contract.construct_signatures)
        {
            self.walk_callable_contract_variance_with_defaults(
                signature,
                parameter,
                &parameter_defaults,
                &mut walk,
                visited,
            );
        }
        for base in &contract.base_types {
            let base = substitute_type_node(base, &parameter_defaults);
            self.walk_type_variance(
                &base,
                parameter,
                VariancePolarity::Covariant,
                &mut walk,
                visited,
            );
        }
        visited.remove(&key);
        walk.finish()
    }

    pub(in crate::resolve) fn walk_callable_contract_variance_with_defaults(
        &self,
        signature: &CallableContract,
        parameter: &str,
        defaults: &HashMap<String, TypeNode>,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        if signature
            .type_parameters
            .iter()
            .any(|type_parameter| type_parameter.name.name == parameter)
        {
            return;
        }
        for parameter_contract in &signature.parameters {
            if let Some(type_node) = &parameter_contract.type_node {
                let type_node = substitute_type_node(type_node, defaults);
                self.walk_type_variance(
                    &type_node,
                    parameter,
                    VariancePolarity::Contravariant,
                    walk,
                    visited,
                );
            }
        }
        if let Some(return_type) = &signature.return_type {
            let return_type = substitute_type_node(return_type, defaults);
            self.walk_type_variance(
                &return_type,
                parameter,
                VariancePolarity::Covariant,
                walk,
                visited,
            );
        }
    }

    pub(in crate::resolve) fn walk_type_function_variance(
        &self,
        function: &TypeFunction,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        if function
            .type_parameters
            .iter()
            .any(|type_parameter| type_parameter.name.name == parameter)
        {
            return;
        }
        for parameter_type in &function.parameters {
            self.walk_type_variance(
                &parameter_type.type_node,
                parameter,
                VariancePolarity::Contravariant,
                walk,
                visited,
            );
        }
        self.walk_type_variance(
            &function.type_node,
            parameter,
            VariancePolarity::Covariant,
            walk,
            visited,
        );
    }

    pub(in crate::resolve) fn walk_type_variance(
        &self,
        type_node: &TypeNode,
        parameter: &str,
        polarity: VariancePolarity,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if arguments.is_empty() {
                    if name.name == parameter {
                        walk.observe(polarity);
                    }
                    return;
                }
                self.walk_generic_arguments_variance(
                    &name.name, arguments, parameter, polarity, walk, visited,
                );
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if arguments.is_empty() {
                    return;
                }
                let name = name
                    .segments
                    .iter()
                    .map(|segment| segment.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                self.walk_generic_arguments_variance(
                    &name, arguments, parameter, polarity, walk, visited,
                );
            }
            TypeNodeKind::Infer { name, constraint } => {
                if name.name != parameter {
                    if let Some(constraint) = constraint {
                        self.walk_invariant_type_variance(constraint, parameter, walk, visited);
                    }
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
            TypeNodeKind::Array(element) => {
                self.walk_invariant_type_variance(element, parameter, walk, visited);
            }
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.walk_invariant_type_variance(object_type, parameter, walk, visited);
                self.walk_invariant_type_variance(index_type, parameter, walk, visited);
            }
            TypeNodeKind::Readonly(inner) => {
                self.walk_readonly_type_variance(inner, parameter, polarity, walk, visited);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.walk_invariant_type_variance(element, parameter, walk, visited);
                }
            }
            TypeNodeKind::Union(members) | TypeNodeKind::Intersection(members) => {
                for member in members {
                    self.walk_type_variance(member, parameter, polarity, walk, visited);
                }
            }
            TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => {
                self.walk_type_variance(inner, parameter, polarity, walk, visited);
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => {
                self.walk_type_variance(type_node, parameter, polarity, walk, visited);
            }
            TypeNodeKind::Function(function) => {
                self.walk_type_function_variance(function, parameter, walk, visited);
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                for nested in [check_type, extends_type, true_type, false_type] {
                    self.walk_invariant_type_variance(nested, parameter, walk, visited);
                }
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.walk_invariant_type_variance(left, parameter, walk, visited);
                self.walk_invariant_type_variance(right, parameter, walk, visited);
            }
            TypeNodeKind::Object(object) => {
                self.walk_type_object_variance(object, parameter, walk, visited);
            }
            TypeNodeKind::Mapped(mapped) => {
                self.walk_invariant_type_variance(&mapped.constraint, parameter, walk, visited);
                if let Some(name_type) = &mapped.name_type {
                    self.walk_invariant_type_variance(name_type, parameter, walk, visited);
                }
                self.walk_invariant_type_variance(&mapped.value_type, parameter, walk, visited);
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.walk_invariant_type_variance(type_node, parameter, walk, visited);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.walk_type_match_variance(match_expression, parameter, walk, visited);
            }
        }
    }

    pub(in crate::resolve) fn walk_readonly_type_variance(
        &self,
        type_node: &TypeNode,
        parameter: &str,
        polarity: VariancePolarity,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        match &type_node.kind {
            TypeNodeKind::Array(element) => {
                self.walk_type_variance(element, parameter, polarity, walk, visited);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.walk_type_variance(element, parameter, polarity, walk, visited);
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                self.walk_readonly_type_variance(inner, parameter, polarity, walk, visited);
            }
            _ => {
                self.walk_type_variance(type_node, parameter, polarity, walk, visited);
            }
        }
    }

    pub(in crate::resolve) fn walk_invariant_type_variance(
        &self,
        type_node: &TypeNode,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        let mut nested = VarianceWalk::default();
        self.walk_type_variance(
            type_node,
            parameter,
            VariancePolarity::Covariant,
            &mut nested,
            visited,
        );
        if nested.found() {
            walk.observe_invariant();
        }
    }

    pub(in crate::resolve) fn walk_generic_arguments_variance(
        &self,
        name: &str,
        arguments: &[TypeNode],
        parameter: &str,
        polarity: VariancePolarity,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        for (index, argument) in arguments.iter().enumerate() {
            match self.generic_parameter_variance(name, index, visited) {
                TypeParameterVariance::Covariant => {
                    self.walk_type_variance(argument, parameter, polarity, walk, visited);
                }
                TypeParameterVariance::Contravariant => {
                    self.walk_type_variance(argument, parameter, polarity.flip(), walk, visited);
                }
                TypeParameterVariance::Invariant => {
                    self.walk_invariant_type_variance(argument, parameter, walk, visited);
                }
                TypeParameterVariance::Absent => {}
            }
        }
    }

    pub(in crate::resolve) fn generic_parameter_variance(
        &self,
        name: &str,
        index: usize,
        visited: &mut HashSet<(String, String)>,
    ) -> TypeParameterVariance {
        let canonical = self.canonical_type_name(name).unwrap_or(name);
        let leaf = canonical.rsplit('.').next().unwrap_or(canonical);
        match leaf {
            "Promise" | "ReadonlyArray" | "Awaitable" | "Intersection" => {
                return TypeParameterVariance::Covariant;
            }
            "Array" | "Map" | "Set" => return TypeParameterVariance::Invariant,
            _ => {}
        }
        let Some(contract) = self.interfaces.get(canonical) else {
            let Some(info) = self.enums.get(canonical).or_else(|| self.enums.get(leaf)) else {
                return TypeParameterVariance::Invariant;
            };
            let Some(parameter) = info.type_parameters.get(index) else {
                return TypeParameterVariance::Invariant;
            };
            let key = (canonical.to_owned(), parameter.name.name.clone());
            if !visited.insert(key.clone()) {
                return TypeParameterVariance::Covariant;
            }
            let mut walk = VarianceWalk::default();
            for fields in info.payload_fields.values() {
                for field in fields {
                    self.walk_type_variance(
                        field,
                        &parameter.name.name,
                        VariancePolarity::Covariant,
                        &mut walk,
                        visited,
                    );
                }
            }
            visited.remove(&key);
            return walk.finish();
        };
        let Some(parameter) = contract.type_parameters.get(index) else {
            return TypeParameterVariance::Invariant;
        };
        self.interface_parameter_variance_with_visited(canonical, &parameter.name.name, visited)
    }

    pub(in crate::resolve) fn walk_type_object_variance(
        &self,
        object: &TypeObject,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        for member in &object.members {
            match &member.kind {
                TypeMemberKind::Property(property) => {
                    if property.readonly {
                        self.walk_type_variance(
                            &property.type_node,
                            parameter,
                            VariancePolarity::Covariant,
                            walk,
                            visited,
                        );
                    } else {
                        self.walk_invariant_type_variance(
                            &property.type_node,
                            parameter,
                            walk,
                            visited,
                        );
                    }
                }
                TypeMemberKind::Method(method)
                | TypeMemberKind::Getter(method)
                | TypeMemberKind::Setter(method) => {
                    if method
                        .type_parameters
                        .iter()
                        .any(|type_parameter| type_parameter.name.name == parameter)
                    {
                        continue;
                    }
                    for parameter_type in &method.parameters {
                        self.walk_type_variance(
                            &parameter_type.type_node,
                            parameter,
                            VariancePolarity::Contravariant,
                            walk,
                            visited,
                        );
                    }
                    if let Some(return_type) = &method.return_type {
                        self.walk_type_variance(
                            return_type,
                            parameter,
                            VariancePolarity::Covariant,
                            walk,
                            visited,
                        );
                    }
                }
                TypeMemberKind::IndexSignature(signature) => {
                    self.walk_type_variance(
                        &signature.parameter_type,
                        parameter,
                        VariancePolarity::Contravariant,
                        walk,
                        visited,
                    );
                    if signature.readonly {
                        self.walk_type_variance(
                            &signature.type_node,
                            parameter,
                            VariancePolarity::Covariant,
                            walk,
                            visited,
                        );
                    } else {
                        self.walk_invariant_type_variance(
                            &signature.type_node,
                            parameter,
                            walk,
                            visited,
                        );
                    }
                }
                TypeMemberKind::CallSignature(signature)
                | TypeMemberKind::ConstructSignature(signature) => {
                    self.walk_type_function_variance(signature, parameter, walk, visited);
                }
            }
        }
    }

    pub(in crate::resolve) fn walk_type_match_variance(
        &self,
        match_expression: &TypeMatchExpression,
        parameter: &str,
        walk: &mut VarianceWalk,
        visited: &mut HashSet<(String, String)>,
    ) {
        self.walk_invariant_type_variance(&match_expression.subject, parameter, walk, visited);
        for arm in &match_expression.arms {
            self.walk_invariant_type_variance(&arm.pattern, parameter, walk, visited);
            if let Some(guard) = &arm.guard {
                self.walk_invariant_type_variance(guard, parameter, walk, visited);
            }
            match &arm.body {
                TypeMatchArmBody::Type(type_node) => {
                    self.walk_invariant_type_variance(type_node, parameter, walk, visited);
                }
                TypeMatchArmBody::Block(block) => {
                    for statement in &block.statements {
                        let type_node = match statement {
                            TypeMatchBlockStatement::Yield { type_node, .. }
                            | TypeMatchBlockStatement::Return { type_node, .. }
                            | TypeMatchBlockStatement::Expression { type_node, .. } => type_node,
                        };
                        self.walk_invariant_type_variance(type_node, parameter, walk, visited);
                    }
                }
            }
        }
    }
}
