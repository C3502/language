//! Resolver compatibility: unresolved type references.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn unresolved_type_reference(
        &mut self,
        node: &TypeNode,
    ) -> Option<UnresolvedTypeReference> {
        let (root, name, arguments) = match &node.kind {
            TypeNodeKind::Named { name, arguments } => (&name.name, name.name.clone(), arguments),
            TypeNodeKind::Qualified { name, arguments } => (
                &name.segments.first()?.name,
                entity_name_key(name),
                arguments,
            ),
            TypeNodeKind::Parenthesized(inner) => return self.unresolved_type_reference(inner),
            _ => return None,
        };
        if self.is_type_parameter(root) {
            return None;
        }
        let binding = self.lookup_type_binding(root)?;
        let arguments = arguments
            .iter()
            .map(|argument| self.static_type_for_annotation(argument))
            .collect::<Option<Vec<_>>>()?;
        Some(UnresolvedTypeReference {
            declaration: binding.span,
            name,
            arguments,
        })
    }

    pub(in crate::resolve) fn record_unresolved_value_type(
        &mut self,
        identifier: &Identifier,
        type_node: &TypeNode,
    ) {
        if let Some(reference) = self.unresolved_type_reference(type_node) {
            self.scopes
                .last_mut()
                .expect("scope exists")
                .unresolved_value_types
                .insert(identifier.name.clone(), reference);
        }
    }

    pub(in crate::resolve) fn cast_preserves_unresolved_type(
        &mut self,
        expression: &Expression,
        target: &TypeNode,
    ) -> bool {
        let Some(identifier) = direct_identifier(expression) else {
            return false;
        };
        let Some(reference) = self.unresolved_type_reference(target) else {
            return false;
        };
        self.scopes
            .iter()
            .rev()
            .find(|scope| scope.values.contains_key(&identifier.name))
            .and_then(|scope| scope.unresolved_value_types.get(&identifier.name))
            == Some(&reference)
    }
}
