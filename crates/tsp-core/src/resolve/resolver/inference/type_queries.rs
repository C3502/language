//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn linked_namespace_import(
        &self,
        name: &str,
    ) -> Option<LinkedNamespaceImport> {
        let scope = self.value_binding_scope(name)?;
        let (name, _) = self.quote_lookup_scope(name);
        let binding = scope.values.get(name)?;
        if binding.kind != BindingKind::Import {
            return None;
        }
        self.linked_imports.as_ref()?.namespaces.get(name).cloned()
    }

    pub(in crate::resolve) fn namespace_member_for_type_query<'ast>(
        &self,
        name: &'ast EntityName,
    ) -> Option<(String, &'ast Identifier)> {
        let (root, rest) = name.segments.split_first()?;
        let (member, namespace) = rest.split_last()?;
        let mut path = self.namespace_identifier_path(&root.name)?;
        for segment in namespace {
            path = self.namespace_child_path(&path, &segment.name)?;
        }
        Some((path, member))
    }

    pub(in crate::resolve) fn macro_name_in_type_query<'ast>(
        &self,
        name: &'ast EntityName,
    ) -> Option<&'ast Identifier> {
        let first = name.segments.first()?;
        if self.lookup(&first.name)?.kind == BindingKind::Macro {
            return Some(first);
        }
        let (namespace, member) = self.namespace_member_for_type_query(name)?;
        let is_macro =
            self.namespace_member_entry(&namespace, &member.name)
                .is_some_and(|(_, _, value)| value.kind == BindingKind::Macro)
                || self
                    .std_namespaces
                    .get(&namespace)
                    .is_some_and(|namespace| {
                        namespace.exports.iter().any(|export| {
                            export.name == member.name && export.kind.is_builtin_macro()
                        })
                    });
        is_macro.then_some(member)
    }

    pub(in crate::resolve) fn report_missing_namespace_member_for_type_query(
        &mut self,
        name: &EntityName,
    ) {
        let Some(first) = name.segments.first() else {
            return;
        };
        let Some(mut namespace) = self.namespace_identifier_path(&first.name) else {
            return;
        };
        if !self.is_local_namespace_path(&namespace) {
            return;
        }
        for member in &name.segments[1..] {
            let Some((container, name, value)) =
                self.namespace_member_entry(&namespace, &member.name)
            else {
                if self.namespace_has_private_value(&namespace, &member.name) {
                    self.report_private_namespace_member(&namespace, &member.name, member.span);
                } else if self
                    .reported_type_query_member_errors
                    .insert((member.span.start, member.span.end))
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "namespace-member-missing",
                        format!(
                            "namespace `{}` has no member `{}`",
                            display_namespace_path(&namespace),
                            member.name
                        ),
                    ));
                }
                return;
            };
            if !value.namespace {
                return;
            }
            namespace = join_namespace_path(container, name);
        }
    }
}
