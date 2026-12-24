//! Resolver compatibility: descriptor rendering.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn describe_annotation_descriptor(
        &mut self,
        target: &TypeNode,
        scope_limit: usize,
        parameters: &HashMap<String, DescriptorArgument>,
        expanding: &mut HashSet<String>,
    ) -> DescriptorArgument {
        let checkable = Some(RuntimeDescriptorKind::RuntimeCheck);
        let (root, name, arguments) = match &target.kind {
            TypeNodeKind::Named { name, arguments } => {
                if let Some(parameter) = parameters.get(&name.name) {
                    return if arguments.is_empty() {
                        parameter.clone()
                    } else {
                        DescriptorArgument::new(None)
                    };
                }
                (&name.name, name.name.clone(), arguments)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let Some(root) = name.segments.first() else {
                    return DescriptorArgument::new(None);
                };
                (&root.name, entity_name_key(name), arguments)
            }
            TypeNodeKind::Literal(_) => return DescriptorArgument::new(checkable),
            TypeNodeKind::Parenthesized(inner)
            | TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::NamedTupleElement {
                type_node: inner, ..
            } => {
                return self.describe_annotation_descriptor(
                    inner,
                    scope_limit,
                    parameters,
                    expanding,
                );
            }
            TypeNodeKind::Tuple(elements)
            | TypeNodeKind::Union(elements)
            | TypeNodeKind::Intersection(elements) => {
                let mut descriptor = DescriptorArgument::new(checkable);
                for element in elements {
                    descriptor.combine(self.describe_annotation_descriptor(
                        element,
                        scope_limit,
                        parameters,
                        expanding,
                    ));
                }
                return descriptor;
            }
            _ => {
                return self.static_type_for_annotation(target).map_or_else(
                    || DescriptorArgument::new(None),
                    |type_id| self.static_type_descriptor(type_id, &mut HashSet::new()),
                );
            }
        };
        let mut declaration_limit = scope_limit;
        for (index, scope) in self.scopes[..scope_limit].iter().enumerate().rev() {
            if scope.type_parameters.contains(root) {
                if name != *root || !arguments.is_empty() {
                    return DescriptorArgument::new(None);
                }
                let mut descriptor = DescriptorArgument::new(checkable);
                if let Some(parameter) = scope
                    .runtime_type_parameters
                    .get(root)
                    .and_then(|type_id| self.runtime_type_parameters.get(type_id))
                {
                    descriptor.parameters.push(parameter.clone());
                }
                return descriptor;
            }
            if scope.type_only_imports.contains(root) {
                return DescriptorArgument::new(None);
            }
            if scope.types.contains_key(root) {
                declaration_limit = index + 1;
                break;
            }
        }
        let argument_descriptors = arguments
            .iter()
            .map(|argument| {
                self.describe_annotation_descriptor(argument, scope_limit, parameters, expanding)
            })
            .collect::<Vec<_>>();
        let combine_arguments = || {
            let mut descriptor = DescriptorArgument::new(checkable);
            for argument in &argument_descriptors {
                descriptor.combine(argument.clone());
            }
            descriptor
        };
        if self
            .lookup_type_binding(root)
            .and_then(|binding| binding.canonical)
            .as_deref()
            == Some("Intersection")
        {
            return combine_arguments();
        }
        if let TypeNodeKind::Qualified { name, .. } = &target.kind {
            if let Some(export) = self
                .canonical_std_type_name(name)
                .and_then(stdlib::export_by_name)
            {
                let mut descriptor = combine_arguments();
                if !export.has_value() {
                    descriptor.availability =
                        Some(RuntimeDescriptorKind::TypeIdentity).min(descriptor.availability);
                }
                return descriptor;
            }
        }
        let scope = &self.scopes[declaration_limit - 1];
        let binding = scope
            .types
            .get(&name)
            .or_else(|| self.qualified_types.get(&name))
            .cloned();
        let canonical = binding
            .as_ref()
            .and_then(|binding| binding.canonical.as_deref())
            .unwrap_or(&name);
        let (formals, components, callable) = if let Some(alias) = scope
            .type_aliases
            .get(&name)
            .or_else(|| self.qualified_type_aliases.get(canonical))
        {
            (
                alias.type_parameters.clone(),
                alias
                    .alias_type()
                    .map(|type_node| vec![type_node.clone()])
                    .unwrap_or_default(),
                false,
            )
        } else if let Some(class) = self.classes.get(canonical) {
            (class.type_parameters.clone(), Vec::new(), false)
        } else if let Some(contract) = self.interfaces.get(canonical) {
            (
                contract.type_parameters.clone(),
                Vec::new(),
                !contract.call_signatures.is_empty() || !contract.construct_signatures.is_empty(),
            )
        } else {
            if !arguments.is_empty()
                && stdlib::export_by_name(canonical).is_some_and(|export| export.has_type())
            {
                return combine_arguments();
            }
            if binding.is_some_and(|binding| {
                binding.kind == TypeBindingKind::Import && binding.canonical.is_none()
            }) {
                return combine_arguments();
            }
            return self.static_type_for_annotation(target).map_or_else(
                || DescriptorArgument::new(None),
                |type_id| self.static_type_descriptor(type_id, &mut HashSet::new()),
            );
        };
        if !expanding.insert(canonical.to_owned()) {
            return DescriptorArgument::new(None);
        }
        let mut bound = HashMap::new();
        let mut descriptor = if callable {
            DescriptorArgument::new(Some(RuntimeDescriptorKind::TypeIdentity))
        } else {
            DescriptorArgument::new(checkable)
        };
        for (index, formal) in formals.iter().enumerate() {
            let argument = argument_descriptors.get(index).cloned().unwrap_or_else(|| {
                formal.default.as_ref().map_or_else(
                    || DescriptorArgument::new(None),
                    |default| {
                        self.describe_annotation_descriptor(
                            default,
                            declaration_limit,
                            &bound,
                            expanding,
                        )
                    },
                )
            });
            if components.is_empty() {
                descriptor.combine(argument.clone());
            }
            bound.insert(formal.name.name.clone(), argument);
        }
        for component in &components {
            descriptor.combine(self.describe_annotation_descriptor(
                component,
                declaration_limit,
                &bound,
                expanding,
            ));
        }
        expanding.remove(canonical);
        descriptor
    }

    pub(in crate::resolve) fn static_type_descriptor(
        &self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> DescriptorArgument {
        let identity = Some(RuntimeDescriptorKind::TypeIdentity);
        let mut descriptor = DescriptorArgument::new(Some(RuntimeDescriptorKind::RuntimeCheck));
        if !visited.insert(type_id) {
            return descriptor;
        }
        let children = match self.types.get(type_id) {
            Some(StaticType::This(bound)) => bound.iter().copied().collect(),
            None => return DescriptorArgument::new(None),
            Some(StaticType::Unknown | StaticType::Void) => {
                descriptor.availability = identity;
                Vec::new()
            }
            Some(StaticType::TypeParameter { .. }) => {
                if let Some(parameter) = self.runtime_type_parameters.get(&type_id) {
                    descriptor.parameters.push(parameter.clone());
                }
                Vec::new()
            }
            Some(StaticType::Function { signatures }) => {
                descriptor.availability = identity;
                signatures
                    .iter()
                    .flat_map(|signature| {
                        signature
                            .parameters
                            .iter()
                            .map(|parameter| parameter.type_id)
                            .chain(std::iter::once(signature.return_type))
                    })
                    .collect()
            }
            Some(
                StaticType::Class(name) | StaticType::Interface(name) | StaticType::Enum(name),
            ) => {
                if self.runtime_type_imports.get(name) == Some(&false) {
                    descriptor.availability = None;
                } else if self.interfaces.get(name).is_some_and(|contract| {
                    !contract.call_signatures.is_empty()
                        || !contract.construct_signatures.is_empty()
                }) {
                    descriptor.availability = identity;
                }
                Vec::new()
            }
            Some(
                StaticType::GenericClass { name, arguments }
                | StaticType::GenericInterface { name, arguments }
                | StaticType::GenericEnum { name, arguments },
            ) => {
                if self.runtime_type_imports.get(name) == Some(&false) {
                    descriptor.availability = None;
                } else if self.interfaces.get(name).is_some_and(|contract| {
                    !contract.call_signatures.is_empty()
                        || !contract.construct_signatures.is_empty()
                }) {
                    descriptor.availability = identity;
                }
                arguments.clone()
            }
            Some(
                StaticType::Tuple(members)
                | StaticType::ReadonlyTuple(members)
                | StaticType::Intersection(members)
                | StaticType::Union(members),
            ) => members.clone(),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => vec![*element],
            Some(StaticType::Promise { value, error }) => vec![*value, *error],
            Some(_) => Vec::new(),
        };
        for child in children {
            descriptor.combine(self.static_type_descriptor(child, visited));
        }
        visited.remove(&type_id);
        descriptor
    }
}
