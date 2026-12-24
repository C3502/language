//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn awaited_type(&mut self, source_type: usize) -> Option<usize> {
        self.compute_awaited_standard_type(source_type, false, &mut HashSet::new())
    }

    pub(in crate::resolve) fn compute_awaited_standard_type(
        &mut self,
        source_type: usize,
        extract_error: bool,
        expanding: &mut HashSet<usize>,
    ) -> Option<usize> {
        if !expanding.insert(source_type) {
            return Some(self.intern_type(StaticType::Unknown));
        }
        let result =
            self.compute_awaited_standard_type_inner(source_type, extract_error, expanding);
        expanding.remove(&source_type);
        result
    }

    pub(in crate::resolve) fn compute_awaited_standard_type_inner(
        &mut self,
        source_type: usize,
        extract_error: bool,
        expanding: &mut HashSet<usize>,
    ) -> Option<usize> {
        match self.types.get(source_type).cloned()? {
            StaticType::Promise { value, error } => {
                if extract_error {
                    let nested = self.compute_awaited_standard_type(value, true, expanding)?;
                    Some(self.intern_union([error, nested]))
                } else {
                    self.compute_awaited_standard_type(value, false, expanding)
                }
            }
            StaticType::Union(members) => {
                let results = members
                    .into_iter()
                    .map(|member| {
                        self.compute_awaited_standard_type(member, extract_error, expanding)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(self.intern_union(results))
            }
            StaticType::GenericEnum { .. } | StaticType::Enum(_) => {
                if extract_error {
                    Some(self.intern_type(StaticType::Never))
                } else {
                    Some(source_type)
                }
            }
            StaticType::Unknown => Some(source_type),
            _ if extract_error => Some(self.intern_type(StaticType::Never)),
            _ => Some(source_type),
        }
    }

    pub(in crate::resolve) fn promise_error_type(&self, type_id: usize) -> Option<usize> {
        match self.types.get(type_id)? {
            StaticType::Promise { error, .. } => Some(*error),
            _ => None,
        }
    }

    pub(in crate::resolve) fn begin_promise_effects(
        &mut self,
        annotated: Option<usize>,
        span: Span,
        track: bool,
    ) -> bool {
        if !track {
            return false;
        }
        let declared_error = annotated.and_then(|type_id| self.promise_error_type(type_id));
        self.promise_effects.push(PromiseEffectFrame {
            span,
            declared_error,
            inferred_errors: Vec::new(),
            pending_release_errors: Vec::new(),
            unknown_awaited_error: false,
        });
        true
    }

    pub(in crate::resolve) fn finish_promise_effects(&mut self) -> Option<usize> {
        let frame = self.promise_effects.pop()?;
        let mut errors = frame.inferred_errors;
        errors.extend(frame.pending_release_errors);
        let inferred_error = self.inferred_rejection_type(errors);
        if matches!(self.types.get(inferred_error), Some(StaticType::Never)) {
            return None;
        }
        let Some(declared_error) = frame.declared_error else {
            return Some(inferred_error);
        };
        if self.static_types_compatible(declared_error, inferred_error) {
            return None;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            frame.span,
            "promise-error-mismatch",
            format!(
                "declared rejection type `{}` does not cover inferred rejection type `{}`",
                self.display_static_type(declared_error),
                self.display_static_type(inferred_error)
            ),
        ));
        None
    }

    pub(in crate::resolve) fn merge_inferred_promise_errors(
        &mut self,
        inferred_return: usize,
        inferred_errors: Option<usize>,
    ) -> usize {
        if !matches!(
            self.types.get(inferred_return),
            Some(StaticType::Promise { .. })
        ) {
            return inferred_return;
        }
        let value = self
            .compute_awaited_standard_type(inferred_return, false, &mut HashSet::new())
            .unwrap_or(inferred_return);
        let inferred_return_errors = self
            .compute_awaited_standard_type(inferred_return, true, &mut HashSet::new())
            .unwrap_or_else(|| self.intern_type(StaticType::Never));
        let error = self.inferred_rejection_type(
            [Some(inferred_return_errors), inferred_errors]
                .into_iter()
                .flatten(),
        );
        self.intern_type(StaticType::Promise { value, error })
    }

    pub(in crate::resolve) fn inferred_rejection_type(
        &mut self,
        errors: impl IntoIterator<Item = usize>,
    ) -> usize {
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        for error in errors {
            self.collect_promise_error_members(error, &mut members, &mut seen);
        }
        let mut retained = Vec::new();
        for member in members {
            if retained
                .iter()
                .any(|&existing| self.static_types_compatible(existing, member))
            {
                continue;
            }
            retained.retain(|&existing| !self.static_types_compatible(member, existing));
            retained.push(member);
        }
        self.intern_union(retained)
    }

    pub(in crate::resolve) fn collect_promise_error_members(
        &self,
        type_id: usize,
        members: &mut Vec<usize>,
        seen: &mut HashSet<usize>,
    ) {
        match self.types.get(type_id) {
            Some(StaticType::Union(nested)) => {
                for nested in nested {
                    self.collect_promise_error_members(*nested, members, seen);
                }
            }
            Some(StaticType::Never | StaticType::Unknown) | None => {}
            Some(_) if seen.insert(type_id) => members.push(type_id),
            Some(_) => {}
        }
    }

    pub(in crate::resolve) fn record_promise_errors(&mut self, type_id: usize, awaited: bool) {
        let mut pending = vec![type_id];
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        while let Some(type_id) = pending.pop() {
            match self.types.get(type_id) {
                Some(StaticType::Promise { value, error }) => {
                    self.collect_promise_error_members(*error, &mut errors, &mut seen);
                    pending.push(*value);
                }
                Some(StaticType::Union(members)) => pending.extend(members.iter().copied()),
                _ => {}
            }
        }
        if awaited {
            self.record_awaited_errors(errors);
        } else if let Some(frame) = self.promise_effects.last_mut() {
            frame.inferred_errors.extend(errors);
        }
    }

    pub(in crate::resolve) fn record_awaited_errors(&mut self, mut errors: Vec<usize>) {
        self.route_awaited_errors(&mut errors);
        if errors.is_empty() {
            return;
        }
        if self.has_pending_fallible_release() {
            errors.push(self.suppressed_release_error());
        }
        if let Some(frame) = self.promise_effects.last_mut() {
            frame.inferred_errors.extend(errors);
        }
    }

    pub(in crate::resolve) fn route_awaited_errors(&mut self, errors: &mut Vec<usize>) {
        let start = self
            .catch_scopes
            .len()
            .saturating_sub(self.context().catch_depth);
        errors.retain(|&error| {
            for index in (start..self.catch_scopes.len()).rev() {
                self.catch_scopes[index].seen_errors.push(error);
                if self.catch_scopes[index].handlers.iter().any(|handler| {
                    handler.catch_all
                        || handler
                            .types
                            .iter()
                            .any(|pattern| self.static_types_compatible(*pattern, error))
                }) {
                    return false;
                }
            }
            true
        });
    }

    pub(in crate::resolve) fn record_unknown_promise_error(&mut self) {
        let depth = self.context().catch_depth.min(self.catch_scopes.len());
        let start = self.catch_scopes.len().saturating_sub(depth);
        for scope in self.catch_scopes[start..].iter_mut().rev() {
            scope.unknown_errors = true;
            if scope.handlers.iter().any(|handler| handler.catch_all) {
                return;
            }
        }
        if let Some(frame) = self.promise_effects.last_mut() {
            frame.unknown_awaited_error = true;
        }
    }

    pub(in crate::resolve) fn has_pending_fallible_release(&self) -> bool {
        self.promise_effects
            .last()
            .is_some_and(|frame| !frame.pending_release_errors.is_empty())
    }

    pub(in crate::resolve) fn record_await_using_release_error(&mut self, error: usize) -> usize {
        let site_error = if self.has_pending_fallible_release() {
            let suppressed = self.suppressed_release_error();
            self.intern_union([error, suppressed])
        } else {
            error
        };
        if let Some(frame) = self.promise_effects.last_mut() {
            frame.pending_release_errors.push(site_error);
        }
        site_error
    }

    pub(in crate::resolve) fn suppressed_release_error(&mut self) -> usize {
        self.error_base_type()
    }

    pub(in crate::resolve) fn error_base_type(&mut self) -> usize {
        self.annotation_type_from_std("Error")
            .unwrap_or_else(|| self.intern_type(StaticType::Class("Error".to_owned())))
    }

    pub(in crate::resolve) fn annotation_type_from_std(&mut self, name: &str) -> Option<usize> {
        let type_node = TypeNode {
            span: Span::new(0, 0),
            kind: TypeNodeKind::Named {
                name: Identifier::new(Span::empty(0), name),
                arguments: Vec::new(),
            },
        };
        let type_id = self.static_type_for_annotation(&type_node)?;
        match self.types.get(type_id) {
            Some(StaticType::Class(actual) | StaticType::Interface(actual))
                if stdlib::export_by_name(actual).is_some_and(|export| export.name == name) =>
            {
                Some(type_id)
            }
            Some(
                StaticType::GenericClass { name: actual, .. }
                | StaticType::GenericInterface { name: actual, .. },
            ) if stdlib::export_by_name(actual).is_some_and(|export| export.name == name) => {
                Some(type_id)
            }
            _ => None,
        }
    }
}
