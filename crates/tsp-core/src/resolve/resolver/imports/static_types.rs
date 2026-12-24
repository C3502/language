//! Resolver import submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn linked_export_at_path(
        module: &LinkedModule,
        path: &[String],
    ) -> Option<LinkedExport> {
        let (first, rest) = path.split_first()?;
        let mut export = module.exports.get(first)?.clone();
        for segment in rest {
            let namespace = export.namespace.as_ref()?;
            export = namespace.members.get(segment)?.clone();
        }
        Some(export)
    }

    pub(in crate::resolve) fn linked_type_static_type(
        &mut self,
        ty: &LinkedType,
        module: &LinkedModule,
    ) -> Option<usize> {
        match ty {
            LinkedType::Class { canonical, .. } => {
                self.register_linked_type(ty, module);
                let ty = std_prelude_instance_type(canonical)
                    .unwrap_or_else(|| StaticType::Class(canonical.clone()));
                Some(self.intern_type(ty))
            }
            LinkedType::Annotation { canonical, .. } | LinkedType::Interface { canonical, .. } => {
                self.register_linked_type(ty, module);
                Some(self.intern_type(StaticType::Interface(canonical.clone())))
            }
            LinkedType::Enum { canonical, .. } => {
                self.register_linked_type(ty, module);
                Some(self.intern_type(StaticType::Enum(canonical.clone())))
            }
            LinkedType::TypeAlias { canonical, .. } => {
                self.register_linked_type(ty, module);
                self.static_type_for_annotation(&TypeNode {
                    span: Span::new(0, 0),
                    kind: TypeNodeKind::Named {
                        name: Identifier::new(Span::empty(0), canonical.clone()),
                        arguments: Vec::new(),
                    },
                })
            }
            LinkedType::Namespace(_) => Some(self.intern_type(StaticType::Object)),
        }
    }

    pub(in crate::resolve) fn module_type_path_static_type(
        &mut self,
        module: &LinkedModule,
        path: &[String],
    ) -> Option<usize> {
        let export = Self::linked_export_at_path(module, path)?;
        if let Some(ty) = export.ty.as_ref() {
            if let Some(type_id) = self.linked_type_static_type(ty, module) {
                return Some(type_id);
            }
        }
        if let Some(value) = export.value.as_ref() {
            return self.linked_value_static_type(value, module, export.origin.as_deref());
        }
        export
            .namespace
            .as_ref()
            .map(|_| self.intern_type(StaticType::Object))
    }

    pub(in crate::resolve) fn module_value_path_static_type(
        &mut self,
        module: &LinkedModule,
        path: &[String],
    ) -> Option<usize> {
        let export = Self::linked_export_at_path(module, path)?;
        if let Some(value) = export.value.as_ref() {
            return self.linked_value_static_type(value, module, export.origin.as_deref());
        }
        export
            .namespace
            .as_ref()
            .map(|_| self.intern_type(StaticType::Object))
    }

    pub(in crate::resolve) fn rewrite_linked_type_node(
        &self,
        type_node: &TypeNode,
        module: &LinkedModule,
    ) -> TypeNode {
        self.rewrite_linked_type_node_with_parameters(type_node, module, &HashSet::new())
    }

    pub(in crate::resolve) fn quote_type_canonical(
        &self,
        identifier: &Identifier,
        suffix: &[String],
        module: &LinkedModule,
    ) -> Option<String> {
        let origin = identifier.quote_origin.as_ref()?;
        let name = &identifier.name;
        let source = match &origin.module {
            QuoteModule::Local => Some(module.path.as_path()),
            QuoteModule::Linked(path) => Some(path.as_path()),
            QuoteModule::Prelude => None,
            QuoteModule::Unlinked(_) | QuoteModule::CompileTimeOnly => return None,
        };
        if let Some(source) = source {
            if let Some(binding) = self
                .linked_imports
                .as_ref()
                .and_then(|imports| imports.project.quote_scope_binding(source, name))
            {
                return binding.type_canonical(suffix);
            }
        }
        if suffix.is_empty() {
            if stdlib::PRELUDE_VALUES.contains(&name.as_str()) {
                return Some(core_std_origin(name));
            }
            if stdlib::LANGUAGE_TYPES.contains(&name.as_str()) {
                return Some(name.clone());
            }
        }
        None
    }

    pub(in crate::resolve) fn linked_declaration_type_reference(
        &self,
        module: &LinkedModule,
        span: Span,
        segments: &[String],
    ) -> Option<LinkedType> {
        module
            .namespace_type_reference(span, segments)
            .cloned()
            .or_else(|| module.local_type_reference(segments))
            .or_else(|| {
                module.imported_type_reference(
                    segments,
                    self.linked_imports.as_ref().map(|imports| &imports.project),
                )
            })
            .or_else(|| module.type_reference(segments))
    }
}
