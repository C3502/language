//! Resolver inference submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn match_expression_type(
        &mut self,
        match_expression: &MatchExpression,
        report_missing: bool,
    ) -> Option<usize> {
        let cache_key = (match_expression.span.start, match_expression.span.end);
        let info = self
            .match_value_cache
            .get(&cache_key)
            .cloned()
            .unwrap_or_else(|| self.match_value_info(match_expression));

        if info.missing_span.is_some() {
            if report_missing {
                self.report_match_missing_value(&info);
            }
            return None;
        }
        if info.values.is_empty() {
            if !info.unknown && !match_expression.arms.is_empty() {
                return Some(self.intern_type(StaticType::Never));
            }
            return Some(self.intern_type(StaticType::Void));
        }
        if let Some(common) = self.common_type_for_values(&info.values) {
            return Some(common);
        }
        if report_missing && self.reported_match_result_errors.insert(cache_key) {
            self.diagnostics.push(Diagnostic::error_with_code(
                match_expression.span,
                "match-result-type",
                "match arms do not share a unique common type; add an explicit result type annotation",
            ));
        }
        None
    }

    pub(in crate::resolve) fn static_type_for_type_query(
        &mut self,
        query: &TypeQuery,
    ) -> Option<usize> {
        let name = match &query.operand {
            TypeQueryOperand::EntityName(name) => name,
            TypeQueryOperand::Import(source) => {
                return self
                    .linked_module_for_specifier(&source.value)
                    .map(|module| self.module_namespace_type(&module));
            }
        };
        let first = name.segments.first()?;
        if name.segments.len() == 1 {
            if let Some(import) = self.linked_namespace_import(&first.name) {
                return Some(self.module_namespace_type(&import.module));
            }
            if self.classes.contains_key(&first.name) {
                return Some(self.constructor_static_type(&first.name));
            }
            if let Some(binding) = self.lookup(&first.name) {
                if let Some(type_id) = binding.type_id {
                    return Some(type_id);
                }
                if binding.kind == BindingKind::Class {
                    let class_name = self.value_class_name(&first.name)?;
                    return Some(self.constructor_static_type(&class_name));
                }
            }
            if self.function_value_static_type(&first.name).is_some() {
                return self.function_value_static_type(&first.name);
            }
            if let Some(path) = self.namespace_identifier_path(&first.name) {
                return Some(self.namespace_static_type(&path));
            }
            return Some(self.intern_type(StaticType::Unknown));
        }

        if let Some(import) = self.linked_namespace_import(&first.name) {
            let path = name
                .segments
                .iter()
                .skip(1)
                .map(|segment| segment.name.clone())
                .collect::<Vec<_>>();
            let export = Self::linked_export_at_path(&import.module, &path)?;
            if matches!(&export.value, Some(LinkedValue::Namespace))
                || (export.value.is_none() && export.namespace.is_some())
            {
                return Some(self.namespace_static_type(&entity_name_key(name)));
            }
            return self.module_value_path_static_type(&import.module, &path);
        }
        if let Some((namespace, member)) = self.namespace_member_for_type_query(name) {
            if let Some(type_id) = self.namespace_member_static_type(&namespace, &member.name) {
                return Some(type_id);
            }
            if let Some(path) = self.namespace_child_path(&namespace, &member.name) {
                return Some(self.namespace_static_type(&path));
            }
        }
        None
    }
}
