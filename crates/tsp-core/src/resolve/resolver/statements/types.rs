//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn generic_class_type(
        &mut self,
        name: impl Into<String>,
        arguments: impl IntoIterator<Item = usize>,
    ) -> usize {
        let name = name.into();
        let arguments = arguments.into_iter().collect::<Vec<_>>();
        if arguments.is_empty() {
            return self.intern_type(StaticType::Class(name));
        }
        self.intern_type(StaticType::GenericClass { name, arguments })
    }

    pub(in crate::resolve) fn canonical_type_name(&self, name: &str) -> Option<&str> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| self.scope_type_binding(scope, name))
            .or_else(|| self.qualified_types.get(name))
            .and_then(|binding| binding.canonical.as_deref())
    }

    pub(in crate::resolve) fn canonical_type_node_name(
        &self,
        type_node: &TypeNode,
    ) -> Option<String> {
        let name = match &type_node.kind {
            TypeNodeKind::Qualified { name, .. } => {
                self.qualified_type_path(name)
                    .ok()
                    .flatten()
                    .or_else(|| self.canonical_std_type_name(name).map(str::to_owned))?
            }
            TypeNodeKind::Parenthesized(inner) => return self.canonical_type_node_name(inner),
            _ => type_node_type_name(type_node)?,
        };
        Some(self.canonical_type_name(&name).unwrap_or(&name).to_owned())
    }
}
