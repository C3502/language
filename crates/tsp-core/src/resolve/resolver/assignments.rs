//! Assignment targets, destructuring, and index writes.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn assignment_target_type(
        &mut self,
        target: &Expression,
    ) -> Option<usize> {
        match &target.kind {
            ExpressionKind::Identifier(identifier) => self
                .declared_binding(&identifier.name)
                .and_then(|binding| binding.type_id),
            ExpressionKind::Member {
                object, property, ..
            } => {
                if let Some(namespace) = self.namespace_path_key(object) {
                    if let Some(type_id) =
                        self.namespace_member_static_type(&namespace, &property.name)
                    {
                        return Some(type_id);
                    }
                }
                let receiver = self.known_receiver(object)?;
                self.receiver_property_type(&receiver, &property.name)
            }
            ExpressionKind::Index { object, index, .. } => {
                let object_type = self.static_type_for_expression(object)?;
                self.index_storage_type(object_type, index)
            }
            ExpressionKind::Parenthesized(inner) => self.assignment_target_type(inner),
            _ => None,
        }
    }

    pub(in crate::resolve) fn destructuring_source_for_expression(
        &mut self,
        expression: &Expression,
    ) -> Option<DestructuringSource> {
        if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
            return match self.array_literal_spread_expansion(elements) {
                SpreadExpansion::Exact(elements) => Some(DestructuringSource::Tuple(elements)),
                SpreadExpansion::Sequence(element) => Some(DestructuringSource::Array(element)),
                SpreadExpansion::Unknown | SpreadExpansion::Invalid(_) => None,
            };
        }
        let type_id = self.static_type_for_expression(expression)?;
        self.destructuring_source_for_type(type_id)
    }

    pub(in crate::resolve) fn destructuring_source_for_type(
        &mut self,
        type_id: usize,
    ) -> Option<DestructuringSource> {
        match self.types.get(type_id).cloned()? {
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                Some(DestructuringSource::Tuple(elements))
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                Some(DestructuringSource::Array(element))
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn check_destructuring_assignment(
        &mut self,
        target: &Expression,
        value: &Expression,
    ) {
        let Some(source) = self.destructuring_source_for_expression(value) else {
            return;
        };
        self.check_array_destructuring_elements(target, &source);
    }

    pub(in crate::resolve) fn check_array_destructuring_elements(
        &mut self,
        target: &Expression,
        source: &DestructuringSource,
    ) {
        let ExpressionKind::ArrayLiteral(elements) = &target.kind else {
            return;
        };
        for (index, element) in elements.iter().enumerate() {
            match element {
                ArrayElement::Expression(expression) => {
                    let expected = self.destructuring_element_type(source, index);
                    self.check_destructuring_element_target(expression, expected);
                }
                ArrayElement::Spread(spread) => {
                    let expected = self.destructuring_rest_type(source, index, true);
                    self.check_destructuring_element_target(&spread.argument, expected);
                }
                ArrayElement::Hole => {}
            }
        }
    }

    pub(in crate::resolve) fn destructuring_element_type(
        &mut self,
        source: &DestructuringSource,
        index: usize,
    ) -> Option<usize> {
        match source {
            DestructuringSource::Tuple(elements) => Some(
                elements
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| self.intern_type(StaticType::Undefined)),
            ),
            DestructuringSource::Array(element) => Some(*element),
        }
    }

    pub(in crate::resolve) fn destructuring_rest_type(
        &mut self,
        source: &DestructuringSource,
        index: usize,
        widen_literals: bool,
    ) -> Option<usize> {
        match source {
            DestructuringSource::Tuple(elements) => {
                let remaining = elements
                    .iter()
                    .skip(index)
                    .map(|element| {
                        if widen_literals {
                            self.widen_literal_type(*element)
                        } else {
                            *element
                        }
                    })
                    .collect::<Vec<_>>();
                let element = if remaining.is_empty() {
                    self.intern_type(StaticType::Never)
                } else {
                    self.intern_union(remaining)
                };
                Some(self.intern_type(StaticType::Array(element)))
            }
            DestructuringSource::Array(element) => {
                let element = if widen_literals {
                    self.widen_literal_type(*element)
                } else {
                    *element
                };
                Some(self.intern_type(StaticType::Array(element)))
            }
        }
    }

    pub(in crate::resolve) fn remove_undefined_type(&mut self, type_id: usize) -> Option<usize> {
        match self.types.get(type_id).cloned()? {
            StaticType::Undefined => None,
            StaticType::Union(members) => {
                let remaining = members
                    .into_iter()
                    .filter(|member| {
                        !matches!(self.types.get(*member), Some(StaticType::Undefined))
                    })
                    .collect::<Vec<_>>();
                if remaining.is_empty() {
                    None
                } else {
                    Some(self.intern_union(remaining))
                }
            }
            _ => Some(type_id),
        }
    }

    pub(in crate::resolve) fn apply_binding_pattern_type(
        &mut self,
        pattern: &BindingPattern,
        type_id: Option<usize>,
        widen_literals: bool,
    ) {
        let Some(type_id) = type_id else {
            return;
        };
        match pattern {
            BindingPattern::Identifier(identifier) => {
                let type_id = if widen_literals {
                    self.widen_literal_type(type_id)
                } else {
                    type_id
                };
                self.set_binding_type(&identifier.name, Some(type_id));
            }
            BindingPattern::Array(array) => {
                let Some(source) = self.destructuring_source_for_type(type_id) else {
                    return;
                };
                self.apply_array_binding_pattern_types(array, &source, widen_literals);
            }
        }
    }

    pub(in crate::resolve) fn apply_array_binding_pattern_types(
        &mut self,
        pattern: &ArrayBindingPattern,
        source: &DestructuringSource,
        widen_literals: bool,
    ) {
        for (index, element) in pattern.elements.iter().enumerate() {
            match element {
                ArrayBindingElement::Binding {
                    pattern,
                    default_value,
                    ..
                } => {
                    let mut type_id = self.destructuring_element_type(source, index);
                    if let Some(default_value) = default_value {
                        if let Some(default_type) = self.static_type_for_expression(default_value) {
                            type_id = match type_id {
                                Some(source_type) => {
                                    let undefined = self.intern_type(StaticType::Undefined);
                                    if self.static_types_compatible(undefined, source_type) {
                                        match self.remove_undefined_type(source_type) {
                                            Some(source_type) => {
                                                Some(self.intern_union([source_type, default_type]))
                                            }
                                            None => Some(default_type),
                                        }
                                    } else {
                                        Some(source_type)
                                    }
                                }
                                None => Some(default_type),
                            };
                        }
                    }
                    if widen_literals {
                        type_id = type_id.map(|type_id| self.widen_literal_type(type_id));
                    }
                    self.apply_binding_pattern_type(pattern, type_id, false);
                }
                ArrayBindingElement::Rest(rest) => {
                    let type_id = self.destructuring_rest_type(source, index, true);
                    self.apply_binding_pattern_type(&rest.pattern, type_id, false);
                }
                ArrayBindingElement::Hole(_) => {}
            }
        }
    }

    pub(in crate::resolve) fn check_destructuring_element_target(
        &mut self,
        target: &Expression,
        expected: Option<usize>,
    ) {
        match &target.kind {
            ExpressionKind::ArrayLiteral(_) => {
                let Some(expected) = expected else {
                    return;
                };
                let Some(source) = self.destructuring_source_for_type(expected) else {
                    return;
                };
                self.check_array_destructuring_elements(target, &source);
            }
            ExpressionKind::Parenthesized(inner) => {
                self.check_destructuring_element_target(inner, expected);
            }
            _ => {
                if matches!(target.kind, ExpressionKind::Index { .. }) {
                    self.check_destructuring_index_write(target);
                }
                let Some(expected) = expected else {
                    return;
                };
                let Some(target_type) = self.assignment_target_type(target) else {
                    return;
                };
                if self.static_types_compatible(target_type, expected) {
                    return;
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    target.span,
                    "assignment-type-mismatch",
                    format!(
                        "destructured assignment receives `{}`, but target accepts `{}`",
                        self.display_static_type(expected),
                        self.display_static_type(target_type)
                    ),
                ));
            }
        }
    }

    pub(in crate::resolve) fn check_destructuring_index_write(&mut self, target: &Expression) {
        let ExpressionKind::Index { object, index, .. } = &target.kind else {
            return;
        };
        let Some(object_type) = self.static_type_for_expression(object) else {
            return;
        };

        if self.module_namespace_types.contains_key(&object_type) {
            return;
        }
        match self.types.get(object_type).cloned() {
            Some(
                StaticType::ReadonlyArray(_) | StaticType::ReadonlyTuple(_) | StaticType::String,
            ) => {
                self.report_operator_protocol(target.span, "IndexWritable", "set");
            }
            Some(
                StaticType::Unknown
                | StaticType::Never
                | StaticType::Array(_)
                | StaticType::Tuple(_),
            )
            | None => {}
            Some(_) => self.check_protocol_index_write(object_type, index, None, target.span),
        }
    }

    pub(in crate::resolve) fn check_index_write(
        &mut self,
        target: &Expression,
        value: Option<&Expression>,
        span: Span,
    ) {
        let ExpressionKind::Index { object, index, .. } = &target.kind else {
            return;
        };
        if !self.uses_index_operator(object, index) {
            return;
        }
        let Some(object_type) = self.static_type_for_expression(object) else {
            return;
        };

        if self.module_namespace_types.contains_key(&object_type) {
            return;
        }
        if self.static_type_may_be_nullish(object_type) {
            return;
        }
        let Some(object_type_value) = self.types.get(object_type).cloned() else {
            return;
        };
        match object_type_value {
            StaticType::Array(element) => {
                if let Some(value) = value {
                    self.check_expression_assignable(
                        Some(element),
                        value,
                        value.span,
                        "assignment-type-mismatch",
                        "indexed assignment",
                    );
                }
            }
            StaticType::ReadonlyArray(_) => {
                self.report_operator_protocol(span, "IndexWritable", "set");
            }
            StaticType::Tuple(elements) => {
                let Some(value) = value else {
                    return;
                };
                let expected = self.tuple_index_storage_type(&elements, index);
                if let Some(expected) = expected {
                    self.check_expression_assignable(
                        Some(expected),
                        value,
                        value.span,
                        "assignment-type-mismatch",
                        "indexed assignment",
                    );
                }
            }
            StaticType::ReadonlyTuple(_) => {
                self.report_operator_protocol(span, "IndexWritable", "set");
            }
            StaticType::String => {
                self.report_operator_protocol(span, "IndexWritable", "set");
            }
            StaticType::Unknown | StaticType::Never => {}
            StaticType::Class(name) => self.check_named_index_signature_write(
                &name,
                &[],
                false,
                object_type,
                index,
                value,
                span,
            ),
            StaticType::GenericClass { name, arguments } => self.check_named_index_signature_write(
                &name,
                &arguments,
                false,
                object_type,
                index,
                value,
                span,
            ),
            StaticType::Interface(name) => self.check_named_index_signature_write(
                &name,
                &[],
                true,
                object_type,
                index,
                value,
                span,
            ),
            StaticType::GenericInterface { name, arguments } => self
                .check_named_index_signature_write(
                    &name,
                    &arguments,
                    true,
                    object_type,
                    index,
                    value,
                    span,
                ),
            StaticType::Structural(object_index) => {
                let Some(key_type) = self.static_type_for_expression(index) else {
                    return;
                };
                let Some(signature) = self.structural_index_signature(object_index, key_type)
                else {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-member-missing",
                        "mapped type has no matching index signature for this key",
                    );
                    return;
                };
                if signature.readonly {
                    return;
                }
                let expected = signature.value_type;
                if let Some(value) = value {
                    self.check_expression_assignable(
                        Some(expected),
                        value,
                        value.span,
                        "assignment-type-mismatch",
                        "indexed assignment",
                    );
                }
            }
            _ => self.check_protocol_index_write(object_type, index, value, span),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn check_named_index_signature_write(
        &mut self,
        name: &str,
        arguments: &[usize],
        is_interface: bool,
        receiver: usize,
        index: &Expression,
        value: Option<&Expression>,
        span: Span,
    ) {
        if let Some(key_type) = self.static_type_for_expression(index) {
            if let Some((expected, readonly)) = self.named_index_signature_type(
                name,
                arguments,
                key_type,
                is_interface,
                &mut HashSet::new(),
            ) {
                if readonly {
                    return;
                }
                if let Some(value) = value {
                    self.check_expression_assignable(
                        Some(expected),
                        value,
                        value.span,
                        "assignment-type-mismatch",
                        "indexed assignment",
                    );
                }
                return;
            }
        }
        self.check_protocol_index_write(receiver, index, value, span);
    }

    pub(in crate::resolve) fn check_protocol_index_write(
        &mut self,
        receiver: usize,
        index: &Expression,
        value: Option<&Expression>,
        span: Span,
    ) {
        if !self.protocol_method_available(receiver, "IndexWritable", "set") {
            self.report_operator_protocol(span, "IndexWritable", "set");
            return;
        }
        if let Some(value) = value {
            let arguments = [
                CallArgument::Expression(index.clone()),
                CallArgument::Expression(value.clone()),
            ];
            if let Some(result) = self.operator_method_call_return(receiver, "set", &arguments) {
                if !self.is_void_type(result) {
                    self.report_operator_protocol(span, "IndexWritable", "set");
                }
                return;
            }
        }
        if !self.protocol_method_returns_void(receiver, "IndexWritable", "set") {
            self.report_operator_protocol(span, "IndexWritable", "set");
            return;
        }
        if let Some(expected) =
            self.protocol_method_parameter_type(receiver, "IndexWritable", "set", 0)
        {
            self.check_expression_assignable(
                Some(expected),
                index,
                index.span,
                "argument-type",
                "index",
            );
        }
        if let Some(value) = value {
            if let Some(expected) =
                self.protocol_method_parameter_type(receiver, "IndexWritable", "set", 1)
            {
                self.check_expression_assignable(
                    Some(expected),
                    value,
                    value.span,
                    "assignment-type-mismatch",
                    "indexed assignment",
                );
            }
        }
    }

    pub(in crate::resolve) fn check_compound_assignment(
        &mut self,
        target: &Expression,
        value: &Expression,
        operator: AssignmentOperator,
        span: Span,
    ) {
        let Some(binary) = compound_assignment_binary_operator(operator) else {
            if matches!(
                operator,
                AssignmentOperator::LogicalAndAssign | AssignmentOperator::LogicalOrAssign
            ) {
                let target_type = self.static_type_for_expression(target);
                let value_type = self.static_type_for_expression(value);
                let invalid_target = !target_type.is_some_and(|type_id| {
                    matches!(self.types.get(type_id), Some(StaticType::Boolean))
                });
                let invalid_value = !value_type.is_some_and(|type_id| {
                    matches!(self.types.get(type_id), Some(StaticType::Boolean))
                });
                if (invalid_target || invalid_value)
                    && self.reported_operator_errors.insert((span.start, span.end))
                {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "logical-operand-type",
                        "logical assignment operators require Boolean operands",
                    ));
                }
            }
            self.check_index_write(target, Some(value), span);
            return;
        };
        match self.binary_operator_resolution(target, value, binary) {
            OperatorTypeResolution::Known(result_type) => {
                if let Some(storage_type) = self.assignment_target_type(target) {
                    if !self.static_types_compatible(storage_type, result_type) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "assignment-type-mismatch",
                            format!(
                                "compound assignment writes `{}` into storage of type `{}`",
                                self.display_static_type(result_type),
                                self.display_static_type(storage_type)
                            ),
                        ));
                    }
                }
            }
            OperatorTypeResolution::Unsupported => {
                let Some((protocol, method)) = binary_operator_protocol(binary) else {
                    return;
                };
                self.report_operator_protocol(span, protocol, method);
            }
            OperatorTypeResolution::Unknown => {}
        }
        self.check_index_write(target, None, span);
    }

    pub(in crate::resolve) fn update_operation_resolution(
        &mut self,
        operand: &Expression,
        operator: UpdateOperator,
    ) -> OperatorTypeResolution {
        let one = Expression {
            span: operand.span,
            kind: ExpressionKind::IntLiteral("1".to_owned()),
        };
        let binary = match operator {
            UpdateOperator::Increment => BinaryOperator::Add,
            UpdateOperator::Decrement => BinaryOperator::Subtract,
        };
        self.binary_operator_resolution(operand, &one, binary)
    }

    pub(in crate::resolve) fn check_update_operator(
        &mut self,
        operand: &Expression,
        operator: UpdateOperator,
        span: Span,
    ) {
        match self.update_operation_resolution(operand, operator) {
            OperatorTypeResolution::Known(new_type) => {
                if let Some(storage_type) = self.assignment_target_type(operand) {
                    if !self.static_types_compatible(storage_type, new_type) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "assignment-type-mismatch",
                            format!(
                                "update writes `{}` into storage of type `{}`",
                                self.display_static_type(new_type),
                                self.display_static_type(storage_type)
                            ),
                        ));
                    }
                }
            }
            OperatorTypeResolution::Unsupported => {
                let binary = match operator {
                    UpdateOperator::Increment => BinaryOperator::Add,
                    UpdateOperator::Decrement => BinaryOperator::Subtract,
                };
                if let Some((protocol, method)) = binary_operator_protocol(binary) {
                    self.report_operator_protocol(span, protocol, method);
                }
            }
            OperatorTypeResolution::Unknown => {}
        }
        self.check_index_write(operand, None, span);
    }
}
