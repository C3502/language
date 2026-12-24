//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn resolve_export(&mut self, export: &ExportDeclaration) {
        match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                self.resolve_statement(inner, true);
            }
            ExportKind::DefaultExpression(expression) => {
                self.resolve_expression(expression);
                let type_id = self.static_type_for_expression(expression);
                self.capture_linked_value_type("default", type_id);
            }
            ExportKind::Named { .. } | ExportKind::All { .. } => {}
        }
    }

    pub(in crate::resolve) fn annotated_callable_binding_type(
        &mut self,
        declared: usize,
        initializer: &Expression,
    ) -> usize {
        let Some(StaticType::Function { signatures }) = self.types.get(declared) else {
            return declared;
        };
        let [signature] = signatures.as_slice() else {
            return declared;
        };
        if signature.type_parameters.is_empty() {
            return declared;
        }
        let mut signature = signature.clone();
        let Some(actual) = self.static_type_for_expression(initializer) else {
            return declared;
        };
        let Some(StaticType::Function { signatures }) = self.types.get(actual) else {
            return declared;
        };
        let [implementation] = signatures.as_slice() else {
            return declared;
        };
        if signature.type_parameters.len() != implementation.type_parameters.len()
            || !self.static_function_signature_assignable(&signature, implementation)
        {
            return declared;
        }
        // Keep the declared call surface, attaching each binder to the implementation's RTTI slot.
        let substitutions: HashMap<_, _> = signature
            .type_parameters
            .iter()
            .zip(&implementation.type_parameters)
            .map(|(formal, actual)| (formal.type_id, actual.type_id))
            .collect();
        self.substitute_signature_value_types(&mut signature, &substitutions);
        for formal in &mut signature.type_parameters {
            formal.type_id = substitutions[&formal.type_id];
            formal.constraint = formal.constraint.map(|ty| {
                self.resolve_static_type_parameters(ty, &substitutions, &mut HashSet::new())
            });
            formal.default = formal.default.map(|ty| {
                self.resolve_static_type_parameters(ty, &substitutions, &mut HashSet::new())
            });
        }
        self.intern_type(StaticType::Function {
            signatures: vec![signature],
        })
    }

    pub(in crate::resolve) fn resolve_initializer(
        &mut self,
        initializer: &Expression,
        declared_type: Option<usize>,
    ) {
        if let ExpressionKind::Arrow(arrow) = &initializer.kind {
            let contextual_function = declared_type.and_then(|type_id| {
                if matches!(self.types.get(type_id), Some(StaticType::Function { .. })) {
                    return Some(type_id);
                }
                if !matches!(
                    self.types.get(type_id),
                    Some(StaticType::Interface(_) | StaticType::GenericInterface { .. })
                ) {
                    return None;
                }
                let signatures = self.interface_function_signatures(type_id)?;
                Some(self.intern_type(StaticType::Function { signatures }))
            });
            self.resolve_arrow(arrow, contextual_function);
        } else {
            self.resolve_expression_with_expected(initializer, declared_type);
        }
        self.check_expression_assignable(
            declared_type,
            initializer,
            initializer.span,
            "initializer-type-mismatch",
            "initializer",
        );
    }

    pub(in crate::resolve) fn resolve_variable(
        &mut self,
        variable: &VariableStatement,
        ambient: bool,
    ) {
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
            }
            let declared_type = match &declaration.type_node {
                Some(type_node) => self.static_type_for_annotation(type_node),
                None => None,
            };
            if let Some(initializer) = &declaration.initializer {
                self.resolve_initializer(initializer, declared_type);
            } else {
                if !ambient && matches!(declaration.pattern, BindingPattern::Array(_)) {
                    self.diagnostics.push(Diagnostic::error(
                        declaration.span,
                        "array destructuring declarations require an initializer",
                    ));
                }
                if !ambient && variable.kind == VariableKind::Const {
                    self.diagnostics.push(Diagnostic::error(
                        declaration.span,
                        "`const` declarations require an initializer",
                    ));
                }
            }

            if let Some(identifier) = declaration.pattern.as_identifier() {
                let inferred_type = if declaration.type_node.is_none() {
                    declaration.initializer.as_ref().and_then(|initializer| {
                        let widened = self.static_type_for_expression(initializer);
                        if variable.kind == VariableKind::Const {
                            self.static_literal_type_for_expression(initializer)
                                .or(widened)
                        } else {
                            widened.map(|type_id| self.widen_literal_type(type_id))
                        }
                    })
                } else {
                    None
                };
                let binding_type = match (variable.kind, declared_type, &declaration.initializer) {
                    (VariableKind::Const, Some(declared), Some(initializer)) => {
                        Some(self.annotated_callable_binding_type(declared, initializer))
                    }
                    _ => declared_type.or(inferred_type),
                };
                self.set_binding_type(&identifier.name, binding_type);
                if declared_type.is_none() {
                    if let Some(type_node) = &declaration.type_node {
                        self.record_unresolved_value_type(identifier, type_node);
                    }
                }
            }
            if let BindingPattern::Array(array) = &declaration.pattern {
                if let Some(type_id) = declared_type {
                    self.apply_binding_pattern_type(&declaration.pattern, Some(type_id), false);
                } else if let Some(initializer) = &declaration.initializer {
                    if let Some(source) = self.destructuring_source_for_expression(initializer) {
                        self.apply_array_binding_pattern_types(
                            array,
                            &source,
                            variable.kind == VariableKind::Let,
                        );
                    }
                }
            }
            self.resolve_binding_pattern_defaults(&declaration.pattern);
        }
    }
}
