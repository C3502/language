//! Expression traversal and remaining member checks.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_prototype_api_call(&mut self, callee: &Expression) {
        let (object, property, span) = match &callee.kind {
            ExpressionKind::Member {
                object, property, ..
            } => (object.as_ref(), property.name.as_str(), property.span),
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return;
                };
                (object.as_ref(), property.value.as_str(), property.span)
            }
            _ => return,
        };
        if !matches!(property, "create" | "setPrototypeOf" | "getPrototypeOf") {
            return;
        }
        if self.prelude_value_name(object) != Some("Object") {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "prototype-api",
            format!(
                "`Object.{property}()` is not available because prototype-chain programming is not part of the language"
            ),
        ));
    }

    pub(in crate::resolve) fn record_expression_expected_type(
        &mut self,
        expression: &Expression,
        expected: usize,
    ) {
        self.expression_expected_types
            .insert((expression.span.start, expression.span.end), expected);
        if let ExpressionKind::Parenthesized(inner) = &expression.kind {
            self.record_expression_expected_type(inner, expected);
        }
    }

    pub(in crate::resolve) fn expected_type_for_expression(
        &self,
        expression: &Expression,
    ) -> Option<usize> {
        if let ExpressionKind::Parenthesized(inner) = &expression.kind {
            if let Some(expected) = self.expected_type_for_expression(inner) {
                return Some(expected);
            }
        }
        self.expression_expected_types
            .get(&(expression.span.start, expression.span.end))
            .copied()
    }

    pub(in crate::resolve) fn resolve_conditional_arm(&mut self, arm: &Expression) {
        self.flow_expression_types.remove(&std::ptr::from_ref(arm));
        self.resolve_expression(arm);
        if !self.nullish_refinements.is_empty() {
            if let Some(type_id) = self.static_type_for_expression(arm) {
                self.flow_expression_types.insert(arm, type_id);
            }
        }
    }

    pub(in crate::resolve) fn cache_flow_expression_type(&mut self, expression: &Expression) {
        if let Some(ty) = self.static_type_for_expression(expression) {
            self.flow_expression_types.insert(expression, ty);
        }
    }

    pub(in crate::resolve) fn flow_expression_type(
        &mut self,
        expression: &Expression,
    ) -> Option<usize> {
        self.flow_expression_types
            .get(&std::ptr::from_ref(expression))
            .copied()
            .or_else(|| self.static_type_for_expression(expression))
    }

    pub(in crate::resolve) fn resolve_expression_with_expected(
        &mut self,
        expression: &Expression,
        expected: Option<usize>,
    ) {
        if let Some(expected) = expected {
            self.record_expression_expected_type(expression, expected);
        }
        self.resolve_expression(expression);
    }

    pub(in crate::resolve) fn resolve_expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self.resolve_identifier(identifier),
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                self.check_forbidden_function_member(object, property);
                let namespace_member =
                    self.check_namespace_value_member(object, &property.name, property.span);
                let enum_member =
                    !namespace_member && self.check_enum_member_access(object, property);
                self.resolve_expression(object);
                if !namespace_member
                    && !enum_member
                    && self.check_access_receiver(object, *optional)
                {
                    self.check_member_access(object, &property.name, property.span, false);
                }
                if property.name == "prototype" || property.name == "__proto__" {
                    self.diagnostics.push(Diagnostic::error(
                        property.span,
                        format!(
                            "prototype access `{}` is not available at the value level",
                            property.name
                        ),
                    ));
                }
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                self.resolve_expression(object);
                let valid_receiver = self.check_access_receiver(object, *optional);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    if !self.check_namespace_value_member(object, &property.value, property.span)
                        && valid_receiver
                    {
                        if self.uses_index_operator(object, index) {
                            self.check_index_read(object, index, expression.span);
                        } else {
                            self.check_member_access(object, &property.value, property.span, true);
                        }
                    }
                    if property.value == "prototype" || property.value == "__proto__" {
                        self.diagnostics.push(Diagnostic::error(
                            property.span,
                            format!(
                                "prototype access `{}` is not available at the value level",
                                property.value
                            ),
                        ));
                    }
                } else if valid_receiver {
                    self.check_index_read(object, index, expression.span);
                }
                self.resolve_expression(index);
                if valid_receiver {
                    self.check_sequence_index(object, index);
                }
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => {
                let contextual_return_type = self.expected_type_for_expression(expression);
                self.mark_enum_constructor_callee(callee);
                self.check_callable_expression(callee, *optional);
                if matches!(&callee.kind, ExpressionKind::Super) {
                    self.check_super_constructor_access(callee.span);
                }
                self.check_prototype_api_call(callee);
                let mut unwrapped = callee.as_ref();
                while let ExpressionKind::Parenthesized(inner) = &unwrapped.kind {
                    unwrapped = inner;
                }
                let immediate_arrow = matches!(unwrapped.kind, ExpressionKind::Arrow(_));
                if immediate_arrow {
                    self.immediate_closure_writes
                        .push((self.scopes.len(), HashSet::new()));
                }
                if !self.resolve_direct_callee(callee, false) {
                    self.resolve_expression(callee);
                }
                let captured_writes = immediate_arrow.then(|| {
                    self.immediate_closure_writes
                        .pop()
                        .expect("immediate arrow scope")
                        .1
                });
                for type_argument in type_arguments {
                    self.resolve_type_node(type_argument);
                }
                self.check_generic_call_arguments(callee, type_arguments);
                self.check_enum_payload_arity(callee, arguments, trailing_closure.is_some());
                for (index, argument) in arguments.iter().enumerate() {
                    self.resolve_call_argument_with_context(
                        callee,
                        argument,
                        index,
                        false,
                        arguments,
                        type_arguments,
                    );
                }
                if let Some(closure) = trailing_closure {
                    let contextual_function = self.contextual_callback_function_type(
                        callee,
                        arguments.len(),
                        false,
                        arguments,
                        type_arguments,
                    );
                    self.resolve_arrow(closure, contextual_function);
                }
                self.check_call_argument_count(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    false,
                    contextual_return_type,
                );
                self.check_namespace_value_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    false,
                    contextual_return_type,
                );
                self.check_implicit_generic_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    contextual_return_type,
                );
                self.check_method_call_contracts(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    contextual_return_type,
                );
                self.check_interface_call_contracts(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    false,
                    contextual_return_type,
                );
                self.check_promise_static_call(callee, arguments);
                self.check_promise_method_call(callee, arguments, trailing_closure.as_deref());
                self.check_constructor_runtime_descriptors(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                );
                if let Some(writes) = captured_writes {
                    for key in writes {
                        self.invalidate_refinement(key);
                    }
                }
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let expected = self.expected_type_for_expression(expression);
                let element_expectation =
                    expected.and_then(|expected| self.array_literal_element_expectation(expected));
                let tuple_expectation = expected
                    .and_then(|expected| self.array_literal_tuple_expectation(expected))
                    .filter(|types| {
                        types.len() == elements.len()
                            && elements
                                .iter()
                                .all(|element| matches!(element, ArrayElement::Expression(_)))
                    });
                for (index, element) in elements.iter().enumerate() {
                    match element {
                        ArrayElement::Expression(expression) => {
                            let expected = element_expectation.or_else(|| {
                                tuple_expectation
                                    .as_ref()
                                    .and_then(|types| types.get(index).copied())
                            });
                            self.resolve_expression_with_expected(expression, expected);
                        }
                        ArrayElement::Spread(spread) => {
                            self.resolve_expression(&spread.argument);
                            self.check_spread_operand(spread);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Parenthesized(inner) => self.resolve_expression(inner),
            ExpressionKind::Unary { operand, operator } => {
                self.resolve_expression(operand);
                self.check_unary_operator(operand, *operator, expression.span);
            }
            ExpressionKind::Update {
                operator, operand, ..
            } => {
                self.check_assignment_target(operand);
                self.resolve_expression(operand);
                self.check_update_operator(operand, *operator, expression.span);
                self.invalidate_nullish_target(operand);
            }
            ExpressionKind::Binary {
                operator: BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr,
                ..
            } => {
                let (when_true, when_false) = self.resolve_nullish_condition(expression);
                self.nullish_refinements = when_true;
                self.join_nullish_refinements(when_false);
            }
            ExpressionKind::Binary {
                left,
                right,
                operator,
            } => {
                self.resolve_expression(left);
                self.resolve_expression(right);
                self.check_binary_operator(left, right, *operator, expression.span);
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                self.resolve_expression(value);
                self.resolve_type_node(type_node);
                self.check_runtime_target(type_node);
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let (positive, negative) = self.resolve_nullish_condition(condition);
                let truth = expression_boolean_literal(condition);
                self.nullish_refinements = positive;
                self.with_reachable_effects(truth != Some(false), |resolver| {
                    resolver.resolve_conditional_arm(when_true)
                });
                let positive = std::mem::replace(&mut self.nullish_refinements, negative);
                self.with_reachable_effects(truth != Some(true), |resolver| {
                    resolver.resolve_conditional_arm(when_false)
                });
                self.join_nullish_refinements(positive);
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                self.check_assignment_target(target);
                self.resolve_assignment_target_expression(target);
                let expected = self.assignment_target_type(target);
                self.resolve_expression_with_expected(value, expected);
                if *operator == AssignmentOperator::Assign {
                    if matches!(target.kind, ExpressionKind::ArrayLiteral(_)) {
                        self.check_destructuring_assignment(target, value);
                    } else if matches!(
                        &target.kind,
                        ExpressionKind::Index { object, index, .. }
                            if self.uses_index_operator(object, index)
                    ) {
                        self.check_index_write(target, Some(value), expression.span);
                    } else {
                        self.check_expression_assignable(
                            expected,
                            value,
                            value.span,
                            "assignment-type-mismatch",
                            "assignment",
                        );
                    }
                } else {
                    if *operator == AssignmentOperator::NullishAssign {
                        let present = expected.and_then(|expected| self.non_nullish_type(expected));
                        self.check_expression_assignable(
                            present,
                            value,
                            value.span,
                            "assignment-type-mismatch",
                            "nullish assignment",
                        );
                    }
                    self.check_compound_assignment(target, value, *operator, expression.span);
                }
                let assigned = match operator {
                    AssignmentOperator::Assign => self.assigned_binding_refinement(target, value),
                    AssignmentOperator::NullishAssign => {
                        self.nullish_assignment_refinement(target, value)
                    }
                    _ => None,
                };
                self.invalidate_nullish_target(target);
                if let Some((binding, actual)) = assigned {
                    self.nullish_refinements.insert(binding, actual);
                }
            }
            ExpressionKind::New {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
            } => {
                let contextual_return_type = self.expected_type_for_expression(expression);
                if let Some(name) = self.prelude_value_name(callee).filter(|name| {
                    !stdlib::export("std", name).is_some_and(|export| export.constructible)
                }) {
                    self.resolve_expression(callee);
                    let qualified = member_access_callee(callee).and_then(|(object, member, _)| {
                        Some(join_namespace_path(
                            &self.namespace_path_key(object)?,
                            member,
                        ))
                    });
                    let message = match (qualified, name) {
                        (Some(qualified), _) => {
                            format!("value `{qualified}` does not have a construct signature")
                        }
                        (None, "Int" | "String" | "Boolean" | "Float") => format!(
                            "`new {name}` is not allowed; primitive values cannot be constructed"
                        ),
                        _ => format!("value `{name}` does not have a construct signature"),
                    };
                    self.diagnostics.push(Diagnostic::error_with_code(
                        callee.span,
                        "not-constructible",
                        message,
                    ));
                } else if !self.resolve_direct_callee(callee, true) {
                    self.resolve_expression(callee);
                    self.check_expression_constructor(callee);
                }
                for type_argument in type_arguments {
                    self.resolve_type_node(type_argument);
                }
                self.check_generic_call_arguments(callee, type_arguments);
                self.check_std_constructor_type_arguments(callee, type_arguments, arguments);
                for (index, argument) in arguments.iter().enumerate() {
                    self.resolve_call_argument_with_context(
                        callee,
                        argument,
                        index,
                        true,
                        arguments,
                        type_arguments,
                    );
                }
                if let Some(closure) = trailing_closure {
                    let contextual_function = self.contextual_callback_function_type(
                        callee,
                        arguments.len(),
                        true,
                        arguments,
                        type_arguments,
                    );
                    self.resolve_arrow(closure, contextual_function);
                }
                self.check_call_argument_count(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    true,
                    contextual_return_type,
                );
                self.check_namespace_value_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    true,
                    contextual_return_type,
                );
                self.check_implicit_generic_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                    contextual_return_type,
                );
                self.check_interface_call_contracts(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    true,
                    contextual_return_type,
                );
                self.check_constructor_runtime_descriptors(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.is_some(),
                );
            }
            ExpressionKind::Await(inner) => {
                if !self.context().await_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`await` is only allowed at module top level or inside an async function",
                    ));
                }
                self.resolve_expression(inner);
                if let Some(type_id) = self.static_type_for_expression(inner) {
                    if let Some(error) =
                        self.compute_awaited_standard_type(type_id, true, &mut HashSet::new())
                    {
                        self.flow_rejections
                            .insert(RejectionSite::Await(expression), error);
                    }
                    self.record_promise_errors(type_id, true);
                } else {
                    let unknown = self.intern_type(StaticType::Unknown);
                    self.flow_rejections
                        .insert(RejectionSite::Await(expression), unknown);
                    self.record_unknown_promise_error();
                }
            }
            ExpressionKind::Arrow(arrow) => self.resolve_arrow(arrow, None),
            ExpressionKind::Yield(yield_expression) => {
                if let Some(argument) = &yield_expression.argument {
                    self.resolve_expression(argument);
                    if self.context().generator_yield.is_none() {
                        self.cache_flow_expression_type(argument);
                    }
                }
                if let Some(generator) = self.context().generator_yield {
                    self.resolve_generator_yield(generator, yield_expression);
                }
            }
            ExpressionKind::Function(function) => {
                let inferred_return = self.resolve_callable(
                    &function.type_parameters,
                    &function.parameters,
                    function.return_type.as_ref(),
                    Some((function.span, &function.body.statements)),
                    false,
                    function.is_async,
                    Some(function.span),
                    None,
                );
                if let Some(inferred_return) = inferred_return {
                    let type_id = self.callable_static_type(
                        &function.type_parameters,
                        &function.parameters,
                        function.return_type.as_ref(),
                        Some(inferred_return),
                        false,
                    );
                    self.expression_static_types
                        .insert((expression.span.start, expression.span.end), type_id);
                }
            }
            ExpressionKind::Class(class) => self.resolve_class_expression(class),
            ExpressionKind::Import(import) => {
                // A computed specifier is type-checked against the compile-time overload set.
                if self.target.evaluation == crate::EvaluationPhase::CompileTime
                    || self.module_expression_string(&import.argument).is_none()
                {
                    self.resolve_expression(&import.argument);
                }
            }
            ExpressionKind::As {
                expression,
                type_node,
            } => {
                self.resolve_expression(expression);
                self.resolve_type_node(type_node);
                let expected = self.static_type_for_annotation(type_node);
                if expected.is_some_and(|type_id| {
                    matches!(self.types.get(type_id), Some(StaticType::Unknown))
                }) {
                    return;
                }
                let source_type = self.static_type_for_expression(expression);
                if expected.is_none()
                    && source_type.is_none()
                    && self.cast_preserves_unresolved_type(expression, type_node)
                {
                    return;
                }
                if let (Some(expected), Some(source_type)) = (expected, source_type) {
                    let target_domain = self.expand_cast_domain(expected);
                    let source_domain = self.expand_cast_domain(source_type);
                    let safe = if self
                        .static_type_contains_parameter(target_domain, &mut HashSet::new())
                    {
                        matches!(self.types.get(source_domain), Some(StaticType::Never))
                            || self.static_types_with_parameter_renaming_compatible(
                                target_domain,
                                source_domain,
                                &HashMap::new(),
                                &mut HashSet::new(),
                            )
                    } else {
                        self.static_types_compatible(target_domain, source_domain)
                    };
                    if safe {
                        self.check_constructor_interface_static_members(
                            expected,
                            expression,
                            "impossible-cast",
                            "checked cast",
                        );
                        return;
                    }
                    if !self.static_types_castable(target_domain, source_domain) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            expression.span,
                            "impossible-cast",
                            format!(
                                "checked cast expects `{}`, but received `{}`",
                                self.display_static_type(expected),
                                self.display_static_type(source_type)
                            ),
                        ));
                        return;
                    }
                }
                // Macro expansion checks the actual value using the compile-time type bindings.
                if !self.in_macro_declaration {
                    self.check_runtime_target(type_node);
                }
            }
            ExpressionKind::Match(match_expression) => {
                self.resolve_expression(&match_expression.subject);
                let subject_type = self.static_type_for_expression(&match_expression.subject);
                if let Some(ty) = subject_type {
                    self.flow_expression_types
                        .insert(match_expression.subject.as_ref(), ty);
                }
                let subject_identifier = direct_identifier(&match_expression.subject);
                let subject_binding =
                    subject_identifier.and_then(|identifier| self.lookup(&identifier.name));
                let mut remaining_type = subject_type;
                let mut subject_may_have_changed = false;
                self.push_context(Context {
                    generator_yield: None,
                    ..self.context()
                });
                for arm in &match_expression.arms {
                    self.push_scope();
                    self.resolve_pattern_types(&arm.pattern);
                    self.declare_match_pattern_bindings(&arm.pattern);
                    let body_may_change_subject = !match_arm_is_simple_read(&arm.body);
                    subject_may_have_changed |= arm
                        .guard
                        .as_ref()
                        .is_some_and(|guard| !match_expression_is_simple_read(guard));
                    if let (Some(identifier), Some(binding)) = (subject_identifier, subject_binding)
                    {
                        let immutable =
                            !binding.kind.is_assignable() && binding.kind != BindingKind::Import;
                        if (immutable || !subject_may_have_changed)
                            && !match_pattern_binds_name(&arm.pattern, &identifier.name)
                        {
                            let narrowed_subject =
                                self.narrow_match_subject_type(remaining_type, &arm.pattern);
                            self.declare(identifier, binding.kind, true);
                            self.set_binding_type(&identifier.name, narrowed_subject);
                        }
                    }
                    self.apply_match_pattern_types(&arm.pattern, remaining_type);
                    if let Some(guard) = &arm.guard {
                        self.resolve_expression(guard);
                    } else {
                        remaining_type =
                            self.exclude_match_pattern_type(remaining_type, &arm.pattern);
                    }
                    match &arm.body {
                        MatchArmBody::Expression(expression) => {
                            self.resolve_expression(expression);
                            self.cache_flow_expression_type(expression);
                        }
                        MatchArmBody::Block(block) => self.resolve_match_arm_block(block),
                    }
                    subject_may_have_changed |= body_may_change_subject;
                    self.pop_scope();
                }
                self.pop_context();
                let analysis = self.match_value_info(match_expression);
                self.match_value_cache.insert(
                    (match_expression.span.start, match_expression.span.end),
                    analysis,
                );
                self.check_match_exhaustiveness(match_expression);
            }
            ExpressionKind::Template(template) => {
                for expression in &template.expressions {
                    self.resolve_expression(expression);
                }
            }
            ExpressionKind::Quote(quote) => {
                for item in &quote.body.items {
                    if let QuoteItem::Interpolation(interpolation) = item {
                        self.resolve_expression(&interpolation.expression);
                    }
                }
            }
            ExpressionKind::Annotation(annotation) => {
                self.resolve_annotation_types(annotation);
            }
            ExpressionKind::This => {
                if self.lexical_receiver().is_none() {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`this` is only available inside class or interface members or an arrow function that captures one",
                    ));
                }
            }
            ExpressionKind::Super => {
                if !self.context().super_allowed {
                    self.diagnostics.push(Diagnostic::error(
                        expression.span,
                        "`super` is only available inside class members or an arrow function that captures one",
                    ));
                }
            }
            ExpressionKind::IntLiteral(_)
            | ExpressionKind::FloatLiteral(_)
            | ExpressionKind::StringLiteral(_)
            | ExpressionKind::BooleanLiteral(_)
            | ExpressionKind::NullLiteral
            | ExpressionKind::UndefinedLiteral => {}
        }
        if matches!(
            expression.kind,
            ExpressionKind::Call { .. } | ExpressionKind::Await(_)
        ) {
            if let Some(ty) = self
                .static_type_for_expression(expression)
                .filter(|ty| matches!(self.types.get(*ty), Some(StaticType::Never)))
            {
                self.flow_expression_types.insert(expression, ty);
            }
        }
    }

    pub(in crate::resolve) fn mark_enum_constructor_callee(&mut self, callee: &Expression) {
        let mut callee = callee;
        while let ExpressionKind::Parenthesized(inner) = &callee.kind {
            callee = inner;
        }
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return;
        };
        if self
            .enums
            .get(&enum_name)
            .is_some_and(|info| info.category == EnumCategory::Tagged)
        {
            self.enum_constructor_callees.insert(property.span);
        }
    }

    pub(in crate::resolve) fn check_forbidden_function_member(
        &mut self,
        object: &Expression,
        property: &Identifier,
    ) {
        if !matches!(property.name.as_str(), "call" | "apply" | "bind") {
            return;
        }
        if self.is_function_value(object) {
            self.diagnostics.push(Diagnostic::error_with_code(
                property.span,
                "function-prototype-api",
                format!(
                    "`Function.prototype.{}` is not available; function values cannot be rebound",
                    property.name
                ),
            ));
        }
    }

    pub(in crate::resolve) fn is_function_value(&mut self, expression: &Expression) -> bool {
        let direct = match &expression.kind {
            ExpressionKind::Parenthesized(inner) => return self.is_function_value(inner),
            ExpressionKind::Arrow(_) | ExpressionKind::Function(_) => true,
            _ => false,
        };
        if direct {
            return true;
        }
        self.static_type_for_expression(expression)
            .and_then(|type_id| self.types.get(type_id).cloned())
            .is_some_and(|static_type| matches!(static_type, StaticType::Function { .. }))
            || match &expression.kind {
                ExpressionKind::Identifier(identifier) => self
                    .lookup(&identifier.name)
                    .is_some_and(|binding| binding.kind == BindingKind::Function),
                _ => false,
            }
    }

    pub(in crate::resolve) fn check_callable_expression(
        &mut self,
        callee: &Expression,
        optional: bool,
    ) {
        if !self.check_access_receiver(callee, optional) {
            return;
        }
        let callee = match &callee.kind {
            ExpressionKind::Parenthesized(inner) => inner.as_ref(),
            _ => callee,
        };
        if let Some(identifier) = direct_identifier(callee) {
            if matches!(identifier.name.as_str(), "Int" | "Float") {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "not-callable",
                    format!("value `{}` is not callable", identifier.name),
                ));
                return;
            }
        }
        if matches!(callee.kind, ExpressionKind::Super) {
            return;
        }
        let type_id = self
            .property_callee_type(callee)
            .map(|(_, type_id, _)| type_id)
            .or_else(|| {
                if matches!(callee.kind, ExpressionKind::Member { .. }) {
                    None
                } else {
                    self.static_type_during_chain(callee)
                }
            });
        let Some(type_id) = type_id.and_then(|type_id| self.non_nullish_type(type_id)) else {
            return;
        };
        let Some(static_type) = self.types.get(type_id) else {
            return;
        };
        let non_callable = matches!(
            static_type,
            StaticType::Void
                | StaticType::Null
                | StaticType::Undefined
                | StaticType::Object
                | StaticType::Namespace(_)
                | StaticType::Tuple(_)
                | StaticType::ReadonlyTuple(_)
                | StaticType::Array(_)
                | StaticType::ReadonlyArray(_)
                | StaticType::Promise { .. }
                | StaticType::Class(_)
                | StaticType::GenericClass { .. }
                | StaticType::Boolean
                | StaticType::Int
                | StaticType::String
                | StaticType::Float
                | StaticType::Symbol
                | StaticType::Literal(_)
                | StaticType::Enum(_)
                | StaticType::GenericEnum { .. }
        ) || matches!(static_type, StaticType::Function { signatures } if signatures.is_empty());
        if non_callable {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "not-callable",
                format!(
                    "value of type `{}` is not callable",
                    self.display_static_type(type_id)
                ),
            ));
        }
    }

    pub(in crate::resolve) fn check_namespace_value_member(
        &mut self,
        object: &Expression,
        member: &str,
        span: Span,
    ) -> bool {
        if direct_identifier(object).is_some_and(|identifier| {
            matches!(identifier.name.as_str(), "Int" | "Float" | "RegExp")
        }) {
            return false;
        }
        let Some(base) = self.namespace_path_key(object) else {
            return false;
        };
        let root = base.split('.').next().unwrap_or(base.as_str());
        if self.type_only_namespaces.contains(root) {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "type-only-namespace-value",
                format!(
                    "namespace import `{root}` is type-only and cannot access `{member}` as a value"
                ),
            ));
            return true;
        }
        if let Some(namespace) = self.std_namespaces.get(&base).cloned() {
            self.check_std_namespace_value_access(&namespace, member, span);
            return true;
        }
        if let Some((_, _, value)) = self.namespace_member_entry(&base, member) {
            if value.kind == BindingKind::Macro {
                self.report_macro_as_value(span, member);
            }
            return true;
        }
        if self.namespace_has_private_value(&base, member) {
            self.report_private_namespace_member(&base, member, span);
            return true;
        }
        let backed_by_value = self.namespace_member_backing_value_kind(&base).or_else(|| {
            let identifier = direct_identifier(object)?;
            self.lookup(&identifier.name).map(|binding| binding.kind)
        });
        if matches!(
            backed_by_value,
            Some(BindingKind::Class | BindingKind::Function | BindingKind::Enum)
        ) {
            return false;
        }
        if let Some(identifier) = direct_identifier(object) {
            if let Some(binding) = self.lookup(&identifier.name) {
                let backed_by_class = self.binding_constructor_owner(binding).is_some();
                let backed_by_enum = matches!(
                    self.binding_static_type(binding),
                    Some(StaticType::Enum(_) | StaticType::GenericEnum { .. })
                );
                if backed_by_class || backed_by_enum {
                    return false;
                }
            }
        }
        let namespace = display_namespace_path(&base);
        let qualified = join_namespace_path(&namespace, member);
        if self.unavailable_functions.contains(&qualified) {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "conditional-implementation-unavailable",
                format!(
                    "no conditional implementation of `{qualified}` is available for target `{}`",
                    self.target
                ),
            ));
            return true;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "namespace-member-missing",
            format!("namespace `{namespace}` has no member `{member}`"),
        ));
        true
    }

    pub(in crate::resolve) fn report_private_namespace_member(
        &mut self,
        namespace: &str,
        member: &str,
        span: Span,
    ) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "namespace-member-not-exported",
            format!(
                "namespace member `{}.{member}` is not exported",
                display_namespace_path(namespace)
            ),
        ));
    }

    pub(in crate::resolve) fn report_macro_as_value(&mut self, span: Span, name: &str) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "macro-runtime-value",
            format!("macro `{name}` can only be invoked with `@`"),
        ));
    }

    pub(in crate::resolve) fn namespace_member_backing_value_kind(
        &self,
        path: &str,
    ) -> Option<BindingKind> {
        let (parent, name) = path.rsplit_once('.')?;
        let (_, _, member) = self.namespace_member_entry(parent, name)?;
        (member.namespace && member.kind != BindingKind::Namespace).then_some(member.kind)
    }

    pub(in crate::resolve) fn check_std_namespace_value_access(
        &mut self,
        namespace: &StdNamespaceImport,
        member: &str,
        span: Span,
    ) {
        let Some(export) = namespace
            .exports
            .iter()
            .find(|export| export.name == member)
        else {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "unknown-std-export",
                format!(
                    "standard module `{}` does not export `{member}`",
                    namespace.specifier
                ),
            ));
            return;
        };
        if export.kind.is_builtin_macro() {
            self.report_macro_as_value(span, member);
        } else if export.kind == stdlib::StdExportKind::Type {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "std-type-only-access",
                format!(
                    "`{member}` is a type-only export of `{}` and cannot be used as a value",
                    namespace.specifier
                ),
            ));
        }
    }

    pub(in crate::resolve) fn check_expression_constructor(&mut self, callee: &Expression) {
        match &callee.kind {
            ExpressionKind::Parenthesized(inner) => {
                return self.check_expression_constructor(inner);
            }
            ExpressionKind::Conditional {
                when_true,
                when_false,
                ..
            } => {
                self.check_expression_constructor(when_true);
                self.check_expression_constructor(when_false);
                return;
            }
            _ => {}
        }
        if self.check_qualified_constructor(callee) {
            return;
        }
        let Some(type_id) = self.static_type_for_expression(callee) else {
            return;
        };
        if !self.has_construct_signature(type_id) {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "not-constructible",
                format!(
                    "value of type `{}` does not have a construct signature",
                    self.display_static_type(type_id)
                ),
            ));
        } else if let Some(owner) = self.constructor_owner_for_static_type(type_id) {
            self.check_constructor_access(&owner, false, callee.span);
        }
    }

    pub(in crate::resolve) fn check_qualified_constructor(&mut self, callee: &Expression) -> bool {
        let Some((object, property, span)) = member_access_callee(callee) else {
            return false;
        };
        let Some(base) = self.namespace_path_key(object) else {
            return false;
        };
        if let Some(namespace) = self.std_namespaces.get(&base) {
            let Some(export) = namespace
                .exports
                .iter()
                .find(|export| export.name == property)
            else {
                return true;
            };
            if export.kind != stdlib::StdExportKind::Type
                && !export.kind.is_builtin_macro()
                && !export.constructible
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "not-constructible",
                    format!("value `{base}.{property}` does not have a construct signature"),
                ));
            }
            return true;
        }
        let Some(member) = self
            .namespace_member_entry(&base, property)
            .map(|(_, _, member)| member.clone())
        else {
            return false;
        };
        if member.kind == BindingKind::Macro {
            return true;
        }
        if member.kind != BindingKind::Class || !member.constructible {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "not-constructible",
                format!("value `{base}.{property}` does not have a construct signature"),
            ));
            return true;
        }
        let class_name = match member.declaration.as_ref() {
            Some(NamespaceValueDeclaration::Class { canonical }) => canonical.clone(),
            _ => join_namespace_path(&base, property),
        };
        self.check_constructor_access(&class_name, false, span);
        true
    }

    pub(in crate::resolve) fn resolve_pattern_types(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => self.resolve_type_node(type_node),
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.resolve_pattern_types(alternative);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.resolve_pattern_types(element);
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                if let Some(enum_name) = self.enum_key_for_entity_name(name) {
                    if let Some(info) = self.enums.get(&enum_name) {
                        if !info.members.contains(&member.name) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "unknown-enum-member",
                                format!("enum `{enum_name}` has no member `{}`", member.name),
                            ));
                        } else if let (Some(payload), Some(expected)) = (
                            payload.as_deref(),
                            info.payload_arities.get(&member.name).copied(),
                        ) {
                            if payload.len() != expected {
                                self.diagnostics.push(Diagnostic::error_with_code(
                                    member.span,
                                    "enum-payload-arity",
                                    format!(
                                        "enum member `{enum_name}.{}` expects {expected} payload value(s), but {} were provided",
                                        member.name,
                                        payload.len()
                                    ),
                                ));
                            }
                        }
                    }
                }
                if let Some(payload) = payload {
                    for element in payload {
                        self.resolve_pattern_types(element);
                    }
                }
            }
            PatternKind::Rest(inner) => self.resolve_pattern_types(inner),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
        }
    }

    pub(in crate::resolve) fn resolve_annotation_types(&mut self, annotation: &Annotation) {
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Type(type_node) => self.resolve_type_node(type_node),
                AnnotationArgument::Expression(expression) => self.resolve_expression(expression),
                AnnotationArgument::Spread(spread) => self.resolve_expression(&spread.argument),
            }
        }
    }

    pub(in crate::resolve) fn resolve_export_lists(&mut self, statements: &[Statement]) {
        for statement in statements {
            let StatementKind::Export(export) = &statement.kind else {
                continue;
            };
            match &export.kind {
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source: Some(source),
                } => self.resolve_std_named_reexport(*is_type_only, specifiers, source),
                ExportKind::Named {
                    is_type_only,
                    specifiers,
                    source: None,
                } => {
                    for specifier in specifiers {
                        let Some(local) = specifier.local.as_identifier() else {
                            continue;
                        };
                        let is_type_only = *is_type_only || specifier.is_type_only;
                        let exists = if is_type_only {
                            self.lookup_type_name(&local.name)
                        } else {
                            self.lookup(&local.name).is_some() || self.lookup_type_name(&local.name)
                        };
                        if !exists {
                            self.diagnostics.push(Diagnostic::error(
                                local.span,
                                if is_type_only {
                                    format!("cannot find exported type `{}`", local.name)
                                } else {
                                    format!("cannot find exported name `{}`", local.name)
                                },
                            ));
                        }
                    }
                }
                ExportKind::All { source, .. } => {
                    self.resolve_std_reexport_source(source);
                }
                _ => {}
            }
        }
    }

    pub(in crate::resolve) fn resolve_std_named_reexport(
        &mut self,
        export_is_type_only: bool,
        specifiers: &[ExportSpecifier],
        source: &StringLiteral,
    ) {
        let Some(exports) = self.resolve_std_reexport_source(source) else {
            return;
        };
        for specifier in specifiers {
            let imported = module_export_name(&specifier.local);
            let Some(export) = exports.iter().find(|export| export.name == imported) else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    specifier.local.span(),
                    "unknown-std-export",
                    format!(
                        "standard module `{}` does not export `{imported}`",
                        source.value
                    ),
                ));
                continue;
            };
            if (export_is_type_only || specifier.is_type_only)
                && export.kind == stdlib::StdExportKind::Value
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    specifier.local.span(),
                    "std-value-only-type-export",
                    format!(
                        "`{imported}` is a value-only export of `{}` and cannot be re-exported with `type`",
                        source.value
                    ),
                ));
            }
        }
    }

    pub(in crate::resolve) fn resolve_std_reexport_source(
        &mut self,
        source: &StringLiteral,
    ) -> Option<&'static [stdlib::StdExport]> {
        if !stdlib::is_std_specifier(&source.value) {
            return None;
        }
        let exports = stdlib::module_exports(&source.value);
        if exports.is_none() {
            self.diagnostics.push(Diagnostic::error_with_code(
                source.span,
                "unknown-std-module",
                format!("unknown standard module `{}`", source.value),
            ));
        }
        exports
    }
}
