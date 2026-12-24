//! Assignment checks, runtime descriptors, and casts.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_expression_assignable(
        &mut self,
        expected: Option<usize>,
        expression: &Expression,
        span: Span,
        code: &str,
        subject: &str,
    ) {
        let Some(expected) = expected else {
            return;
        };
        self.check_constructor_interface_static_members(expected, expression, code, subject);
        if self
            .check_tagged_enum_constructor_against_type(expected, expression, span, code, subject)
        {
            return;
        }
        if self.expression_satisfies_callable_interface(expected, expression) {
            return;
        }
        if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
            if self.check_array_literal_against_type(expected, elements, span, code, subject) {
                return;
            }
        }
        if let ExpressionKind::Match(match_expression) = &expression.kind {
            let cache_key = (match_expression.span.start, match_expression.span.end);
            let Some(info) = self.match_value_cache.get(&cache_key).cloned() else {
                return;
            };
            if info.missing_span.is_some() {
                self.report_match_missing_value(&info);
                return;
            }
            if let Some(actual) = self.first_incompatible_match_value(expected, None, &info) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects `{}`, but a match arm receives `{}`",
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            return;
        }
        let Some(actual) = self.static_type_for_expression(expression) else {
            return;
        };
        if self.contextual_function_compatible(expected, actual) {
            self.record_callback_instantiation(expected, actual, expression.span);
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            code,
            format!(
                "{subject} expects `{}`, but received `{}`",
                self.display_static_type(expected),
                self.display_static_type(actual)
            ),
        ));
    }

    pub(in crate::resolve) fn resolve_generator_yield(
        &mut self,
        generator: GeneratorYield,
        yield_expression: &YieldExpression,
    ) {
        let argument = yield_expression.argument.as_deref();
        let delegate = yield_expression.delegate;
        let span = argument.map_or(yield_expression.span, |argument| argument.span);
        if let (false, Some(argument), GeneratorYield::Annotated(expected)) =
            (delegate, argument, generator)
        {
            self.check_expression_assignable(
                expected,
                argument,
                span,
                "yield-type-mismatch",
                "yield value",
            );
            return;
        }

        let mut yielded_type = match argument {
            Some(argument) => self.static_type_for_expression(argument),
            None => Some(self.intern_type(StaticType::Undefined)),
        };
        if let (true, Some(source_type)) = (delegate, yielded_type) {
            let Some(element) = self.generator_iteration_element(source_type, &mut HashSet::new())
            else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "yield-delegate-not-iterable",
                    format!(
                        "`yield*` requires an Iterable or Iterator, but received `{}`",
                        self.display_static_type(source_type)
                    ),
                ));
                return;
            };
            if !self.context().await_allowed && element.semantics != IterationSemantics::Sync {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "yield-delegate-async",
                    "`yield*` with asynchronous iterator steps requires an async generator",
                ));
                return;
            }
            yielded_type = Some(element.element_type);
        }

        match (generator, yielded_type) {
            (GeneratorYield::Inferred, yielded_type) => self
                .inferred_generator_yields
                .last_mut()
                .expect("generator yield inference frame exists")
                .push(yielded_type),
            (GeneratorYield::Annotated(Some(expected)), Some(actual))
                if !self.static_types_compatible(expected, actual) =>
            {
                let subject = if delegate {
                    "delegated yield element"
                } else {
                    "yield value"
                };
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "yield-type-mismatch",
                    format!(
                        "{subject} expects `{}`, but received `{}`",
                        self.display_static_type(expected),
                        self.display_static_type(actual)
                    ),
                ));
            }
            (GeneratorYield::Annotated(_), _) => {}
        }
    }

    pub(in crate::resolve) fn generator_iteration_element(
        &mut self,
        source_type: usize,
        visited_parameters: &mut HashSet<usize>,
    ) -> Option<IterationElement> {
        match self.types.get(source_type).cloned()? {
            StaticType::Union(members) => {
                let mut members = members.into_iter();
                let first =
                    self.generator_iteration_element(members.next()?, visited_parameters)?;
                members.try_fold(first, |previous, member| {
                    let next = self.generator_iteration_element(member, visited_parameters)?;
                    Some(self.combine_iteration_elements(previous, next))
                })
            }
            StaticType::TypeParameter { .. } => {
                let constraint = self.type_parameter_constraints.get(&source_type).copied()?;
                if !visited_parameters.insert(source_type) {
                    return None;
                }
                let result = self.generator_iteration_element(constraint, visited_parameters);
                visited_parameters.remove(&source_type);
                result
            }
            StaticType::Never => Some(IterationElement {
                element_type: source_type,
                semantics: IterationSemantics::Sync,
                error_type: None,
            }),
            _ => self
                .iteration_source_element(source_type, &mut HashSet::new())
                .or_else(|| self.iteration_iterator_element(source_type, &mut HashSet::new())),
        }
    }

    pub(in crate::resolve) fn static_array_literal_accepts_type(
        &mut self,
        expected: usize,
        expression: &Expression,
    ) -> bool {
        let ExpressionKind::ArrayLiteral(elements) = &expression.kind else {
            return false;
        };
        let diagnostic_start = self.diagnostics.len();
        let accepted = self.check_array_literal_against_type(
            expected,
            elements,
            expression.span,
            "argument-type",
            "argument",
        );
        let clean = self.diagnostics.len() == diagnostic_start;
        self.diagnostics.truncate(diagnostic_start);
        accepted && clean
    }

    pub(in crate::resolve) fn expression_satisfies_callable_interface(
        &mut self,
        expected: usize,
        expression: &Expression,
    ) -> bool {
        let ExpressionKind::Identifier(identifier) = &expression.kind else {
            return false;
        };
        let Some(binding) = self.lookup(&identifier.name) else {
            return false;
        };
        let Some(contracts) = self.lookup_function_contracts(&identifier.name) else {
            return false;
        };
        if binding.kind != BindingKind::Function {
            return false;
        }
        self.interface_accepts_function_contracts(expected, &contracts)
    }

    pub(in crate::resolve) fn check_return_assignable(&mut self, expression: &Expression) {
        let context = self.context();
        let Some(expected) = context.return_type else {
            return;
        };
        self.check_constructor_interface_static_members(
            expected,
            expression,
            "return-type-mismatch",
            "return value",
        );
        if self.check_tagged_enum_constructor_against_type(
            expected,
            expression,
            expression.span,
            "return-type-mismatch",
            "return value",
        ) {
            return;
        }
        if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
            if self.check_array_literal_against_type(
                expected,
                elements,
                expression.span,
                "return-type-mismatch",
                "return value",
            ) {
                return;
            }
        }
        if let ExpressionKind::Match(match_expression) = &expression.kind {
            let cache_key = (match_expression.span.start, match_expression.span.end);
            let Some(info) = self.match_value_cache.get(&cache_key).cloned() else {
                return;
            };
            if info.missing_span.is_some() {
                self.report_match_missing_value(&info);
                return;
            }
            if let Some(actual) =
                self.first_incompatible_match_value(expected, context.return_promise_type, &info)
            {
                let mut expected_display = self.display_static_type(expected);
                if let Some(promise) = context.return_promise_type {
                    expected_display = format!(
                        "{expected_display} or {}",
                        self.display_static_type(promise)
                    );
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    expression.span,
                    "return-type-mismatch",
                    format!(
                        "return value expects `{expected_display}`, but a match arm receives `{}`",
                        self.display_static_type(actual)
                    ),
                ));
            }
            return;
        }
        let Some(actual) = self.static_type_for_expression(expression) else {
            return;
        };
        if self.return_value_compatible(expected, context.return_promise_type, actual) {
            return;
        }
        let mut expected_display = self.display_static_type(expected);
        if let Some(promise) = context.return_promise_type {
            expected_display = format!(
                "{expected_display} or {}",
                self.display_static_type(promise)
            );
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            expression.span,
            "return-type-mismatch",
            format!(
                "return value expects `{expected_display}`, but received `{}`",
                self.display_static_type(actual)
            ),
        ));
    }

    pub(in crate::resolve) fn check_array_literal_against_type(
        &mut self,
        expected: usize,
        elements: &[ArrayElement],
        span: Span,
        code: &str,
        subject: &str,
    ) -> bool {
        let Some(expected_type) = self.types.get(expected).cloned() else {
            return false;
        };
        match expected_type {
            StaticType::Union(members) => {
                let diagnostic_start = self.diagnostics.len();
                for member in members {
                    if self.check_array_literal_against_type(member, elements, span, code, subject)
                        && self.diagnostics.len() == diagnostic_start
                    {
                        return true;
                    }
                    self.diagnostics.truncate(diagnostic_start);
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects `{}`, but received an array literal with {} element(s)",
                        self.display_static_type(expected),
                        elements.len()
                    ),
                ));
                true
            }
            StaticType::Array(element_type) | StaticType::ReadonlyArray(element_type) => {
                self.check_array_literal_elements(element_type, elements, span, code, subject);
                true
            }
            StaticType::GenericInterface { .. } => {
                let Some(element_type) = self.array_literal_element_expectation(expected) else {
                    return false;
                };
                self.check_array_literal_elements(element_type, elements, span, code, subject);
                true
            }
            StaticType::Tuple(element_types) | StaticType::ReadonlyTuple(element_types) => {
                let mut entries = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            entries.push(ArrayLiteralEntry::Expression(expression));
                        }
                        ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                            SpreadExpansion::Exact(elements) => {
                                entries.extend(elements.into_iter().map(|type_id| {
                                    ArrayLiteralEntry::Type {
                                        type_id,
                                        span: spread.span,
                                    }
                                }));
                            }
                            SpreadExpansion::Invalid(_) | SpreadExpansion::Unknown => return true,
                            SpreadExpansion::Sequence(_) => return false,
                        },
                        ArrayElement::Hole => {
                            entries.push(ArrayLiteralEntry::Hole(span));
                        }
                    }
                }
                if element_types.len() != entries.len() {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        code,
                        format!(
                            "{subject} expects `{}`, but received an array literal with {} element(s)",
                            self.display_static_type(expected),
                            entries.len()
                        ),
                    ));
                    return true;
                }
                for (expected_element, entry) in element_types.into_iter().zip(entries) {
                    match entry {
                        ArrayLiteralEntry::Expression(expression) => self
                            .check_expression_assignable(
                                Some(expected_element),
                                expression,
                                expression.span,
                                code,
                                subject,
                            ),
                        ArrayLiteralEntry::Type { type_id, span } => {
                            self.check_spread_element_assignable(
                                expected_element,
                                type_id,
                                span,
                                code,
                                subject,
                            );
                        }
                        ArrayLiteralEntry::Hole(hole_span) => {
                            let undefined = self.intern_type(StaticType::Undefined);
                            if !self.static_types_compatible(expected_element, undefined) {
                                self.diagnostics.push(Diagnostic::error_with_code(
                                    hole_span,
                                    code,
                                    format!(
                                        "{subject} expects `{}`, but received a sparse array hole",
                                        self.display_static_type(expected_element)
                                    ),
                                ));
                            }
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub(in crate::resolve) fn check_array_literal_elements(
        &mut self,
        element_type: usize,
        elements: &[ArrayElement],
        span: Span,
        code: &str,
        subject: &str,
    ) {
        for element in elements {
            match element {
                ArrayElement::Expression(expression) => self.check_expression_assignable(
                    Some(element_type),
                    expression,
                    expression.span,
                    code,
                    subject,
                ),
                ArrayElement::Spread(spread) => match self.spread_expansion(spread) {
                    SpreadExpansion::Exact(elements) => {
                        for actual in elements {
                            self.check_spread_element_assignable(
                                element_type,
                                actual,
                                spread.span,
                                code,
                                subject,
                            );
                        }
                    }
                    SpreadExpansion::Sequence(actual) => self.check_spread_element_assignable(
                        element_type,
                        actual,
                        spread.span,
                        code,
                        subject,
                    ),
                    SpreadExpansion::Unknown => {}
                    SpreadExpansion::Invalid(_) => {}
                },
                ArrayElement::Hole => {
                    let undefined = self.intern_type(StaticType::Undefined);
                    if !self.static_types_compatible(element_type, undefined) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            code,
                            format!(
                                "{subject} expects `{}`, but received a sparse array hole",
                                self.display_static_type(element_type)
                            ),
                        ));
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn array_literal_element_expectation(
        &self,
        expected: usize,
    ) -> Option<usize> {
        match self.types.get(expected)? {
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => Some(*element),
            StaticType::GenericInterface { name, arguments } if self.is_std_iterable_name(name) => {
                arguments.first().copied()
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn array_literal_tuple_expectation(
        &self,
        expected: usize,
    ) -> Option<Vec<usize>> {
        match self.types.get(expected)? {
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                Some(elements.clone())
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn is_std_iterable_name(&self, name: &str) -> bool {
        name == "Iterable"
            || self.std_nominal_origin("Iterable").is_some_and(|iterable| {
                self.std_nominal_origin(name).as_deref() == Some(iterable.as_str())
            })
    }

    pub(in crate::resolve) fn check_spread_element_assignable(
        &mut self,
        expected: usize,
        actual: usize,
        span: Span,
        code: &str,
        subject: &str,
    ) {
        if self.static_types_compatible(expected, actual) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            code,
            format!(
                "{subject} expects `{}`, but a spread element receives `{}`",
                self.display_static_type(expected),
                self.display_static_type(actual)
            ),
        ));
    }

    pub(in crate::resolve) fn check_constructor_interface_static_members(
        &mut self,
        expected: usize,
        expression: &Expression,
        code: &str,
        subject: &str,
    ) -> bool {
        let class_name = direct_identifier(expression)
            .and_then(|identifier| self.value_class_name(&identifier.name))
            .or_else(|| {
                let type_id = self.static_type_for_expression(expression)?;
                let StaticType::Function { signatures } = self.types.get(type_id)? else {
                    return None;
                };
                signatures.first()?.constructor_owner.clone()
            });
        let Some(class_name) = class_name else {
            return true;
        };
        self.check_constructor_interface_static_contract(
            expected,
            &class_name,
            expression.span,
            code,
            subject,
        )
    }

    pub(in crate::resolve) fn check_constructor_interface_static_contract(
        &mut self,
        expected: usize,
        class_name: &str,
        span: Span,
        code: &str,
        subject: &str,
    ) -> bool {
        let Some(expected_type) = self.types.get(expected).cloned() else {
            return true;
        };
        let Some((contract, substitutions)) = self.interface_contract_instance(&expected_type)
        else {
            return true;
        };
        if contract.construct_signatures.is_empty()
            || (contract.static_properties.is_empty() && contract.static_methods.is_empty())
        {
            return true;
        }
        if !self.classes.contains_key(class_name) {
            return true;
        }

        for (member_name, expected_property) in &contract.static_properties {
            if member_name == "prototype" {
                continue;
            }
            let actual = self.class_member_contract_in_position(
                class_name,
                member_name,
                true,
                &mut HashSet::new(),
            );
            let Some(actual) = actual else {
                if expected_property.optional {
                    continue;
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects static member `{class_name}.{member_name}` from `{}`, but it is missing",
                        self.display_static_type(expected)
                    ),
                ));
                continue;
            };
            let access = self
                .find_member_with_position(class_name, member_name, true)
                .map(|(_, _, access)| access)
                .unwrap_or(MemberAccess::Private);
            if !access.is_public() {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects static member `{class_name}.{member_name}` to be public"
                    ),
                ));
                continue;
            }
            let ClassMemberContract::Property(actual_property) = actual else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects static member `{class_name}.{member_name}` to be a property"
                    ),
                ));
                continue;
            };
            if !expected_property.optional && actual_property.optional {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects required static member `{class_name}.{member_name}`"
                    ),
                ));
                continue;
            }
            if !expected_property.readonly && actual_property.readonly {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!("{subject} expects mutable static member `{class_name}.{member_name}`"),
                ));
                continue;
            }
            let Some(expected_type) = expected_property.type_node.as_ref().and_then(|type_node| {
                self.static_type_for_annotation_inner(
                    type_node,
                    &substitutions,
                    &mut HashSet::new(),
                )
            }) else {
                continue;
            };
            let actual_type = self.property_contract_static_type(&actual_property, &HashMap::new());
            let Some(actual_type) = actual_type else {
                continue;
            };
            if self.static_types_compatible(expected_type, actual_type)
                && (expected_property.readonly
                    || self.static_types_compatible(actual_type, expected_type))
            {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                code,
                format!(
                    "{subject} expects static member `{class_name}.{member_name}` of type `{}`, but received `{}`",
                    self.display_static_type(expected_type),
                    self.display_static_type(actual_type)
                ),
            ));
        }

        for (member_name, expected_methods) in &contract.static_methods {
            let actual = self.class_member_contract_in_position(
                class_name,
                member_name,
                true,
                &mut HashSet::new(),
            );
            let Some(actual) = actual else {
                if expected_methods.iter().all(|method| method.optional) {
                    continue;
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects static method `{class_name}.{member_name}` from `{}`, but it is missing",
                        self.display_static_type(expected)
                    ),
                ));
                continue;
            };
            let access = self
                .find_member_with_position(class_name, member_name, true)
                .map(|(_, _, access)| access)
                .unwrap_or(MemberAccess::Private);
            if !access.is_public() {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!(
                        "{subject} expects static method `{class_name}.{member_name}` to be public"
                    ),
                ));
                continue;
            }
            let ClassMemberContract::Method(actual_methods) = actual else {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    code,
                    format!("{subject} expects static method `{class_name}.{member_name}`"),
                ));
                continue;
            };
            for expected_method in expected_methods {
                let expected_signature = self
                    .static_function_signature_for_contract_with_substitutions(
                        expected_method,
                        &substitutions,
                    );
                let actual_signatures = actual_methods
                    .iter()
                    .map(|actual_method| {
                        (
                            actual_method.optional,
                            self.static_function_signature_for_contract(actual_method),
                        )
                    })
                    .collect::<Vec<_>>();
                let compatible = actual_signatures.iter().any(|(optional, signature)| {
                    (!*optional || expected_method.optional)
                        && self.static_function_signature_assignable(&expected_signature, signature)
                });
                if !compatible {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        code,
                        format!(
                            "{subject} expects static method `{class_name}.{member_name}` to satisfy `{}`",
                            self.display_static_type(expected)
                        ),
                    ));
                }
            }
        }
        true
    }

    pub(in crate::resolve) fn return_value_compatible(
        &mut self,
        expected: usize,
        promise: Option<usize>,
        actual: usize,
    ) -> bool {
        if self.static_types_compatible(expected, actual) {
            return true;
        }
        let Some(promise) = promise else {
            return false;
        };
        let (value, error) = self.promise_awaitable_components(actual);
        let adopted = self.intern_type(StaticType::Promise { value, error });
        self.static_types_compatible(promise, adopted)
    }

    pub(in crate::resolve) fn first_incompatible_match_value(
        &mut self,
        expected: usize,
        alternate: Option<usize>,
        info: &MatchValueInfo,
    ) -> Option<usize> {
        info.values.iter().copied().find(|actual| {
            !matches!(self.types.get(*actual), Some(StaticType::Never))
                && !self.return_value_compatible(expected, alternate, *actual)
        })
    }

    pub(in crate::resolve) fn report_match_missing_value(&mut self, info: &MatchValueInfo) {
        let Some(span) = info.missing_span else {
            return;
        };
        if self
            .reported_match_value_errors
            .insert((span.start, span.end))
        {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "match-missing-value",
                "a match arm that can complete normally does not produce a value",
            ));
        }
    }
}
