//! Resolver types: bindings.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn set_binding_type(&mut self, name: &str, type_id: Option<usize>) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.type_id = type_id;
            if let (Some(sites), Some(ty)) = (&mut self.editor_types, type_id) {
                sites.insert(EditorTypeSite::Binding(binding.span), ty);
            }
        }
    }

    pub(in crate::resolve) fn mark_binding_constructible(&mut self, name: &str) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.constructible = true;
        }
    }

    pub(in crate::resolve) fn binding_static_type(&self, binding: Binding) -> Option<StaticType> {
        binding
            .type_id
            .and_then(|index| self.types.get(index))
            .cloned()
    }

    pub(in crate::resolve) fn constructor_owner_for_static_type(
        &self,
        type_id: usize,
    ) -> Option<String> {
        let StaticType::Function { signatures } = self.types.get(type_id)? else {
            return None;
        };
        let owners = signatures
            .iter()
            .filter(|signature| signature.is_construct)
            .filter_map(|signature| signature.constructor_owner.as_deref())
            .collect::<HashSet<_>>();
        if owners.len() != 1 {
            return None;
        }
        owners.into_iter().next().map(str::to_owned)
    }

    pub(in crate::resolve) fn binding_constructor_owner(&self, binding: Binding) -> Option<String> {
        self.constructor_owner_for_static_type(binding.type_id?)
    }

    pub(in crate::resolve) fn has_construct_signature(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Function { signatures }) => {
                signatures.iter().any(|signature| signature.is_construct)
            }
            Some(StaticType::Interface(name) | StaticType::GenericInterface { name, .. }) => {
                self.interface_is_construct_interface(name, &mut HashSet::new())
            }
            Some(StaticType::Union(members)) => members
                .iter()
                .all(|member| self.has_construct_signature(*member)),
            Some(StaticType::Intersection(members)) => members
                .iter()
                .any(|member| self.has_construct_signature(*member)),
            _ => false,
        }
    }

    pub(in crate::resolve) fn function_value_static_type(&mut self, name: &str) -> Option<usize> {
        let contracts = self.lookup_function_contracts(name)?;
        if contracts.is_empty() {
            return None;
        }
        let signatures = contracts
            .iter()
            .map(|contract| self.static_function_signature_for_contract(contract))
            .collect::<Vec<_>>();
        Some(self.intern_type(StaticType::Function { signatures }))
    }

    pub(in crate::resolve) fn namespace_static_type(&mut self, path: &str) -> usize {
        self.intern_type(StaticType::Namespace(path.to_owned()))
    }

    pub(in crate::resolve) fn is_local_namespace_path(&self, path: &str) -> bool {
        self.namespace_private_paths.contains_key(path)
    }

    pub(in crate::resolve) fn active_namespace_block(&self, path: &str) -> Option<&NamespaceBlock> {
        self.scopes
            .iter()
            .rev()
            .filter_map(|scope| scope.namespace_block.as_ref())
            .find(|block| block.path == path)
    }

    pub(in crate::resolve) fn namespace_member_entry<'path>(
        &'path self,
        namespace: &'path str,
        name: &'path str,
    ) -> Option<(&'path str, &'path str, &'path QualifiedValue)> {
        self.active_namespace_block(namespace)
            .and_then(|block| self.namespace_member_at(&block.private_path, name))
            .or_else(|| self.namespace_member_at(namespace, name))
    }

    pub(in crate::resolve) fn namespace_member_at<'path>(
        &'path self,
        namespace: &'path str,
        name: &'path str,
    ) -> Option<(&'path str, &'path str, &'path QualifiedValue)> {
        let member = self.namespace_members.get(namespace)?.get(name)?;
        if let Some(NamespaceValueDeclaration::Export { namespace, name }) = &member.declaration {
            let member = self.namespace_members.get(namespace)?.get(name)?;
            return Some((namespace, name, member));
        }
        Some((namespace, name, member))
    }

    pub(in crate::resolve) fn namespace_has_private_value(
        &self,
        namespace: &str,
        name: &str,
    ) -> bool {
        self.namespace_private_paths
            .get(namespace)
            .is_some_and(|paths| {
                paths.iter().any(|path| {
                    self.namespace_members
                        .get(path)
                        .is_some_and(|members| members.contains_key(name))
                })
            })
    }

    pub(in crate::resolve) fn namespace_type_member_path(
        &self,
        namespace: &str,
        name: &str,
    ) -> String {
        if let Some(block) = self.active_namespace_block(namespace) {
            let local = join_namespace_path(&block.private_path, name);
            if self.qualified_types.contains_key(&local) {
                return local;
            }
        }
        join_namespace_path(namespace, name)
    }

    pub(in crate::resolve) fn namespace_child_path(
        &self,
        namespace: &str,
        name: &str,
    ) -> Option<String> {
        let (container, name, member) = self.namespace_member_entry(namespace, name)?;
        member
            .namespace
            .then(|| join_namespace_path(container, name))
    }

    pub(in crate::resolve) fn namespace_member_access(
        &self,
        expression: &Expression,
    ) -> Option<(String, String)> {
        let (object, member) = match &expression.kind {
            ExpressionKind::Member {
                object, property, ..
            } => (object.as_ref(), property.name.clone()),
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return None;
                };
                (object.as_ref(), property.value.clone())
            }
            ExpressionKind::Parenthesized(inner) => {
                return self.namespace_member_access(inner);
            }
            _ => return None,
        };
        let namespace = self.namespace_path_key(object)?;
        Some((namespace, member))
    }

    pub(in crate::resolve) fn namespace_member_function_contracts(
        &mut self,
        expression: &Expression,
    ) -> Option<(String, Vec<CallableContract>)> {
        let (namespace, member) = self.namespace_member_access(expression)?;
        let (_, _, value) = self.namespace_member_entry(&namespace, &member)?;
        let NamespaceValueDeclaration::Function(contracts) = value.declaration.as_ref()? else {
            return None;
        };
        let contracts = contracts.clone();
        Some((
            display_namespace_path(&join_namespace_path(&namespace, &member)),
            self.bind_namespace_callable_contracts(contracts),
        ))
    }

    pub(in crate::resolve) fn bind_namespace_callable_contracts(
        &mut self,
        mut contracts: Vec<CallableContract>,
    ) -> Vec<CallableContract> {
        for contract in &mut contracts {
            let Some(block) = contract.namespace_block.take() else {
                continue;
            };
            self.with_namespace_block(&block, |resolver| {
                let parameters = contract
                    .type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.clone())
                    .collect::<HashSet<_>>();
                let qualify = |root: &Identifier, suffix: &[Identifier]| {
                    resolver.namespace_signature_type_name(root, suffix)
                };
                for parameter in &mut contract.type_parameters {
                    bind_signature_type_parameter(parameter, &parameters, &qualify);
                }
                for parameter in &mut contract.parameters {
                    if let Some(type_node) = &mut parameter.type_node {
                        bind_signature_type(type_node, &parameters, &qualify);
                    }
                }
                if let Some(type_node) = &mut contract.return_type {
                    bind_signature_type(type_node, &parameters, &qualify);
                }
            });
        }
        contracts
    }

    pub(in crate::resolve) fn namespace_signature_type_name(
        &self,
        root: &Identifier,
        suffix: &[Identifier],
    ) -> Option<String> {
        if root.quote_origin.is_some() {
            return None;
        }
        if suffix.is_empty() {
            return self.lookup_type_binding(&root.name)?.canonical;
        }
        let name = EntityName {
            span: root.span,
            segments: std::iter::once(root).chain(suffix).cloned().collect(),
        };
        if let Some(canonical) = self.canonical_std_type_name(&name) {
            return Some(canonical.to_owned());
        }
        let path = self.qualified_type_path(&name).ok()??;
        self.qualified_types.get(&path)?.canonical.clone()
    }

    pub(in crate::resolve) fn namespace_member_static_type(
        &mut self,
        namespace: &str,
        member: &str,
    ) -> Option<usize> {
        let (container, member, value) = self.namespace_member_entry(namespace, member)?;
        if let Some(type_id) = value.type_id {
            return Some(type_id);
        }
        let container = container.to_owned();
        let member = member.to_owned();
        let value = value.clone();
        let mut type_id = match value.declaration.as_ref()? {
            NamespaceValueDeclaration::Function(contracts) => {
                let signatures = self
                    .bind_namespace_callable_contracts(contracts.clone())
                    .iter()
                    .map(|contract| self.static_function_signature_for_contract(contract))
                    .collect();
                self.intern_type(StaticType::Function { signatures })
            }
            NamespaceValueDeclaration::Class { canonical } => {
                self.constructor_static_type(canonical)
            }
            NamespaceValueDeclaration::Enum { canonical } => {
                self.intern_type(StaticType::Enum(canonical.clone()))
            }
            NamespaceValueDeclaration::Variable {
                type_node,
                initializer,
                ..
            } => {
                if let Some(type_node) = type_node {
                    self.static_type_for_annotation(type_node)?
                } else {
                    self.static_type_for_expression(initializer.as_ref()?)?
                }
            }
            NamespaceValueDeclaration::Expression(expression) => {
                self.static_type_for_expression(expression)?
            }
            NamespaceValueDeclaration::Export { .. } => return None,
        };
        if value.kind == BindingKind::Let {
            type_id = self.widen_literal_type(type_id);
        }
        if let Some(stored) = self
            .namespace_members
            .get_mut(&container)
            .and_then(|members| members.get_mut(&member))
        {
            stored.type_id = Some(type_id);
        }
        Some(type_id)
    }

    pub(in crate::resolve) fn namespace_path_key(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => self.namespace_path_key(inner),
            ExpressionKind::Identifier(identifier) => {
                self.namespace_identifier_path(&identifier.name)
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                let base = self.namespace_path_key(object)?;
                self.namespace_child_path(&base, &property.name)
            }
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return None;
                };
                let base = self.namespace_path_key(object)?;
                self.namespace_child_path(&base, &property.value)
            }
            _ => None,
        }
    }
}
