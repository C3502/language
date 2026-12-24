//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn resolve_for_each_binding(
        &mut self,
        binding: &ForEachBinding,
        inferred_element_type: Option<usize>,
    ) {
        match binding {
            ForEachBinding::Variable(variable) => {
                let kind = match variable.kind {
                    VariableKind::Let => BindingKind::Let,
                    VariableKind::Const => BindingKind::Const,
                };
                for declaration in &variable.declarations {
                    self.ensure_binding_pattern_declared(&declaration.pattern, kind);
                }
                for declaration in &variable.declarations {
                    if let Some(type_node) = &declaration.type_node {
                        self.resolve_type_node(type_node);
                        let type_id = self.static_type_for_annotation(type_node);
                        self.apply_for_each_binding_type(&declaration.pattern, type_id);
                    } else {
                        self.apply_for_each_binding_type(
                            &declaration.pattern,
                            inferred_element_type,
                        );
                    }
                    if let Some(initializer) = &declaration.initializer {
                        self.diagnostics.push(Diagnostic::error(
                            declaration.span,
                            "for...in and for...of declarations cannot have an initializer",
                        ));
                        self.resolve_expression(initializer);
                    }
                    self.resolve_binding_pattern_defaults(&declaration.pattern);
                }
            }
            ForEachBinding::Expression(expression) => {
                self.check_assignment_target(expression);
                self.resolve_assignment_target_expression(expression);
                self.check_destructuring_element_target(expression, inferred_element_type);
                self.invalidate_nullish_target(expression);
            }
        }
    }

    pub(in crate::resolve) fn apply_for_each_binding_type(
        &mut self,
        pattern: &BindingPattern,
        element_type: Option<usize>,
    ) {
        let Some(element_type) = element_type else {
            return;
        };
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.set_binding_type(&identifier.name, Some(element_type));
            }
            BindingPattern::Array(array) => {
                let tuple = match self.types.get(element_type).cloned() {
                    Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                        Some(elements)
                    }
                    _ => None,
                };
                let array_element = match self.types.get(element_type).cloned() {
                    Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                        Some(element)
                    }
                    _ => None,
                };
                for (index, pattern_element) in array.elements.iter().enumerate() {
                    match pattern_element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            let item = tuple
                                .as_ref()
                                .and_then(|elements| elements.get(index).copied())
                                .or(array_element);
                            self.apply_for_each_binding_type(pattern, item);
                        }
                        ArrayBindingElement::Rest(rest) => {
                            let rest_type = array_element
                                .map(|element| self.intern_type(StaticType::Array(element)));
                            self.apply_for_each_binding_type(&rest.pattern, rest_type);
                        }
                        ArrayBindingElement::Hole(_) => {}
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn for_of_element_type(
        &mut self,
        source_type: usize,
        is_await: bool,
    ) -> Result<(usize, Option<usize>), ForOfFailure> {
        let source_error = if is_await {
            self.compute_awaited_standard_type(source_type, true, &mut HashSet::new())
        } else {
            None
        };
        let source_type = if is_await {
            self.awaited_type(source_type).unwrap_or(source_type)
        } else {
            source_type
        };
        let element = self
            .iteration_source_element(source_type, &mut HashSet::new())
            .or_else(|| {
                if is_await {
                    self.iteration_iterator_element(source_type, &mut HashSet::new())
                } else {
                    None
                }
            })
            .ok_or(ForOfFailure::NotIterable)?;
        if !is_await && element.semantics != IterationSemantics::Sync {
            return Err(ForOfFailure::Asynchronous);
        }
        let element_type = if is_await {
            self.awaited_type(element.element_type)
                .unwrap_or(element.element_type)
        } else {
            element.element_type
        };
        let error_type = if is_await {
            let mut errors = Vec::new();
            if let Some(source_error) = source_error {
                errors.push(source_error);
            }
            if let Some(element_error) = element.error_type {
                errors.push(element_error);
            }
            self.union_non_never_types(errors)
        } else {
            None
        };
        Ok((element_type, error_type))
    }

    pub(in crate::resolve) fn iteration_source_element(
        &mut self,
        source_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!("source:{}", self.static_type_key_for_id(source_type));
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.iteration_source_element_inner(source_type, visited);
        visited.remove(&key);
        result
    }

    pub(in crate::resolve) fn iteration_source_element_inner(
        &mut self,
        source_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        match self.types.get(source_type).cloned()? {
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                Some(IterationElement {
                    element_type: element,
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)
                if elements.is_empty() =>
            {
                Some(IterationElement {
                    element_type: self.intern_type(StaticType::Never),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                Some(IterationElement {
                    element_type: self.intern_union(elements),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => {
                Some(IterationElement {
                    element_type: self.intern_type(StaticType::String),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Union(members) => {
                let mut result = None;
                for member in members {
                    let next = self.iteration_source_element(member, visited)?;
                    result = Some(match result {
                        Some(previous) => self.combine_iteration_elements(previous, next),
                        None => next,
                    });
                }
                result
            }
            StaticType::GenericInterface { name, arguments } => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterable" | "Generator" => {
                            self.std_iteration_element(protocol, &arguments)
                        }
                        _ => None,
                    };
                }
                self.interface_iteration_source(&name, &arguments, visited)
            }
            StaticType::Interface(name) => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterable" | "Generator" => self.std_iteration_element(protocol, &[]),
                        _ => None,
                    };
                }
                self.interface_iteration_source(&name, &[], visited)
            }
            StaticType::Class(name) => self.class_iteration_source(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_iteration_source(&name, &arguments, visited)
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn iteration_iterator_element(
        &mut self,
        iterator_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!("iterator:{}", self.static_type_key_for_id(iterator_type));
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.iteration_iterator_element_inner(iterator_type, visited);
        visited.remove(&key);
        result
    }

    pub(in crate::resolve) fn iteration_iterator_element_inner(
        &mut self,
        iterator_type: usize,
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        match self.types.get(iterator_type).cloned()? {
            StaticType::Union(members) => {
                let mut result = None;
                for member in members {
                    let next = self.iteration_iterator_element(member, visited)?;
                    result = Some(match result {
                        Some(previous) => self.combine_iteration_elements(previous, next),
                        None => next,
                    });
                }
                result
            }
            StaticType::GenericInterface { name, arguments } => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterator" | "Generator" => {
                            self.std_iteration_element(protocol, &arguments)
                        }
                        _ => None,
                    };
                }
                self.interface_iterator_object(&name, &arguments, visited)
            }
            StaticType::Interface(name) => {
                if let Some(protocol) = self.std_iteration_protocol_name(&name) {
                    return match protocol {
                        "Iterator" | "Generator" => self.std_iteration_element(protocol, &[]),
                        _ => None,
                    };
                }
                self.interface_iterator_object(&name, &[], visited)
            }
            StaticType::Class(name) => self.class_iterator_object(&name, &[], visited),
            StaticType::GenericClass { name, arguments } => {
                self.class_iterator_object(&name, &arguments, visited)
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn iteration_next_output_element(
        &mut self,
        output_type: usize,
        visited: &mut HashSet<usize>,
    ) -> Option<IterationElement> {
        if !visited.insert(output_type) {
            return None;
        }
        let result = self.iteration_next_output_element_inner(output_type, visited);
        visited.remove(&output_type);
        result
    }

    pub(in crate::resolve) fn iteration_next_output_element_inner(
        &mut self,
        output_type: usize,
        visited: &mut HashSet<usize>,
    ) -> Option<IterationElement> {
        match self.types.get(output_type).cloned()? {
            StaticType::Promise { value, error } => {
                let inner = self.iteration_next_output_element(value, visited)?;
                let error_type = match inner.error_type {
                    Some(inner_error) => Some(self.intern_union([error, inner_error])),
                    None => Some(error),
                };
                Some(IterationElement {
                    element_type: inner.element_type,
                    semantics: match inner.semantics {
                        IterationSemantics::Sync => IterationSemantics::Async,
                        IterationSemantics::Async | IterationSemantics::Mixed => {
                            IterationSemantics::Mixed
                        }
                    },
                    error_type,
                })
            }
            StaticType::Union(members) => {
                let mut result = None;
                for member in members {
                    let next = self.iteration_next_output_element(member, visited)?;
                    result = Some(match result {
                        Some(previous) => self.combine_iteration_elements(previous, next),
                        None => next,
                    });
                }
                result
            }
            StaticType::GenericEnum { name, arguments } => {
                let info = self.enums.get(&name)?;
                let is_iterator_result = info.standard_name == Some("IteratorResult")
                    || (name == "IteratorResult"
                        && self.standard_type_identities.contains("IteratorResult"));
                if !is_iterator_result {
                    return None;
                }
                Some(IterationElement {
                    element_type: arguments
                        .first()
                        .copied()
                        .unwrap_or_else(|| self.intern_type(StaticType::Unknown)),
                    semantics: IterationSemantics::Sync,
                    error_type: None,
                })
            }
            StaticType::Enum(name) => {
                let info = self.enums.get(&name)?;
                if info.standard_name == Some("IteratorResult") {
                    Some(IterationElement {
                        element_type: self.intern_type(StaticType::Unknown),
                        semantics: IterationSemantics::Sync,
                        error_type: None,
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn std_iteration_protocol_name(
        &self,
        name: &str,
    ) -> Option<&'static str> {
        if self.standard_type_identities.contains(name) {
            if let Some(protocol) = match name {
                "Iterable" => Some("Iterable"),
                "Iterator" => Some("Iterator"),
                "Generator" => Some("Generator"),
                _ => None,
            } {
                return Some(protocol);
            }
        }
        if let Some(export) = std_export_for_canonical(name) {
            if std_export_specifier(export.name) == Some("std/collections")
                && matches!(export.name, "Iterable" | "Iterator" | "Generator")
            {
                return Some(export.name);
            }
        }
        if self.interfaces.contains_key(name) {
            return None;
        }
        matches!(name, "Iterable" | "Iterator" | "Generator").then_some(match name {
            "Iterable" => "Iterable",
            "Iterator" => "Iterator",
            "Generator" => "Generator",
            _ => unreachable!("iteration protocol name was matched above"),
        })
    }

    pub(in crate::resolve) fn std_iteration_element(
        &mut self,
        protocol: &'static str,
        arguments: &[usize],
    ) -> Option<IterationElement> {
        if !matches!(protocol, "Iterable" | "Iterator" | "Generator") {
            return None;
        }
        if let Some(output_type) = arguments.get(2).copied() {
            return self.iteration_next_output_element(output_type, &mut HashSet::new());
        }
        Some(IterationElement {
            element_type: arguments
                .first()
                .copied()
                .unwrap_or_else(|| self.intern_type(StaticType::Unknown)),
            semantics: IterationSemantics::Sync,
            error_type: None,
        })
    }

    pub(in crate::resolve) fn interface_iteration_source(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "interface-source:{interface_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.interface_iteration_source_inner(interface_name, arguments, visited);
        visited.remove(&key);
        result
    }

    pub(in crate::resolve) fn interface_iteration_source_inner(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let contract = self.interfaces.get(interface_name)?.clone();
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(iterator_type) =
            self.interface_method_return(interface_name, &substitutions, "iterator")
        {
            if let Some(element) = self.iteration_iterator_element(iterator_type, visited) {
                return Some(element);
            }
        }
        if let Some(next_output) =
            self.interface_method_return(interface_name, &substitutions, "next")
        {
            if let Some(element) =
                self.iteration_next_output_element(next_output, &mut HashSet::new())
            {
                return Some(element);
            }
        }
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            if let Some(element) = self.iteration_source_element(base_type, visited) {
                return Some(element);
            }
        }
        None
    }

    pub(in crate::resolve) fn interface_iterator_object(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "interface-iterator:{interface_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.interface_iterator_object_inner(interface_name, arguments, visited);
        visited.remove(&key);
        result
    }

    pub(in crate::resolve) fn interface_iterator_object_inner(
        &mut self,
        interface_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let contract = self.interfaces.get(interface_name)?.clone();
        let substitutions = self.type_parameter_substitutions(&contract.type_parameters, arguments);
        if let Some(next_output) =
            self.interface_method_return(interface_name, &substitutions, "next")
        {
            if let Some(element) =
                self.iteration_next_output_element(next_output, &mut HashSet::new())
            {
                return Some(element);
            }
        }
        for base in &contract.base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            if let Some(element) = self.iteration_iterator_element(base_type, visited) {
                return Some(element);
            }
        }
        None
    }

    pub(in crate::resolve) fn interface_method_return(
        &mut self,
        interface_name: &str,
        substitutions: &HashMap<String, usize>,
        method: &str,
    ) -> Option<usize> {
        let contract = self.interfaces.get(interface_name)?.clone();
        let contracts = contract.methods.get(method)?;
        self.callable_return_type(contracts, substitutions)
    }

    pub(in crate::resolve) fn class_iteration_source(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "class-source:{class_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.class_iteration_source_inner(class_name, arguments, visited);
        visited.remove(&key);
        result
    }

    pub(in crate::resolve) fn class_iteration_source_inner(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let info = self.classes.get(class_name)?.clone();
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(contracts) = info.instance_methods.get("iterator") {
            if let Some(return_type) = self.class_callable_return(
                contracts,
                info.instance_access.get("iterator"),
                &substitutions,
            ) {
                if let Some(element) = self.iteration_iterator_element(return_type, visited) {
                    return Some(element);
                }
            }
        }
        if let Some(contracts) = info.instance_methods.get("next") {
            if let Some(next_output) = self.class_callable_return(
                contracts,
                info.instance_access.get("next"),
                &substitutions,
            ) {
                if let Some(element) =
                    self.iteration_next_output_element(next_output, &mut HashSet::new())
                {
                    return Some(element);
                }
            }
        }
        for base in &info.bases {
            if let Some(element) = self.class_iteration_source(base, &[], visited) {
                return Some(element);
            }
        }
        None
    }

    pub(in crate::resolve) fn class_iterator_object(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let key = format!(
            "class-iterator:{class_name}<{}>",
            arguments
                .iter()
                .map(|argument| self.static_type_key_for_id(*argument))
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(key.clone()) {
            return None;
        }
        let result = self.class_iterator_object_inner(class_name, arguments, visited);
        visited.remove(&key);
        result
    }

    pub(in crate::resolve) fn class_iterator_object_inner(
        &mut self,
        class_name: &str,
        arguments: &[usize],
        visited: &mut HashSet<String>,
    ) -> Option<IterationElement> {
        let info = self.classes.get(class_name)?.clone();
        let substitutions = self.class_type_substitutions(class_name, arguments);
        if let Some(contracts) = info.instance_methods.get("next") {
            if let Some(next_output) = self.class_callable_return(
                contracts,
                info.instance_access.get("next"),
                &substitutions,
            ) {
                if let Some(element) =
                    self.iteration_next_output_element(next_output, &mut HashSet::new())
                {
                    return Some(element);
                }
            }
        }
        for base in &info.bases {
            if let Some(element) = self.class_iterator_object(base, &[], visited) {
                return Some(element);
            }
        }
        None
    }

    pub(in crate::resolve) fn callable_return_type(
        &mut self,
        contracts: &[CallableContract],
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        for contract in contracts {
            if !contract.access.is_public()
                || contract.optional
                || !Self::callable_accepts_argument_count(contract, 0)
            {
                continue;
            }
            let Some(return_type) = &contract.return_type else {
                continue;
            };
            if let Some(type_id) = self.static_type_for_annotation_inner(
                return_type,
                substitutions,
                &mut HashSet::new(),
            ) {
                return Some(type_id);
            }
        }
        None
    }

    pub(in crate::resolve) fn class_callable_return(
        &mut self,
        contracts: &[CallableContract],
        access: Option<&MemberAccess>,
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        if access.is_some_and(|access| !access.is_public()) {
            return None;
        }
        self.callable_return_type(contracts, substitutions)
    }

    pub(in crate::resolve) fn combine_iteration_elements(
        &mut self,
        left: IterationElement,
        right: IterationElement,
    ) -> IterationElement {
        let error_type = match (left.error_type, right.error_type) {
            (Some(left), Some(right)) => Some(self.intern_union([left, right])),
            (Some(error), None) | (None, Some(error)) => Some(error),
            (None, None) => None,
        };
        IterationElement {
            element_type: self.intern_union([left.element_type, right.element_type]),
            semantics: match (left.semantics, right.semantics) {
                (IterationSemantics::Sync, IterationSemantics::Sync) => IterationSemantics::Sync,
                (IterationSemantics::Async, IterationSemantics::Async) => IterationSemantics::Async,
                _ => IterationSemantics::Mixed,
            },
            error_type,
        }
    }
}
