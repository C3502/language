//! Annotations: validator submodule.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn evaluate_annotation_call_with_rule(
        &mut self,
        annotation: &'a Annotation,
        rule: &UserAnnotationRule,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let name = annotation_name(annotation);
        let arguments = self.evaluate_annotation_arguments(annotation)?;
        let identity = self.annotation_identity(annotation, rule);
        let parameter_scope = self
            .declaration_scope()
            .map(|scope| scope.for_identity(&identity));
        let rest_index = rule
            .parameters
            .iter()
            .position(|parameter| parameter.is_rest);
        let positional_parameters = rest_index.unwrap_or(rule.parameters.len());
        if arguments.len() < rule.required_parameters {
            return Err(ConstantEvaluationError::new(
                annotation.span,
                format!(
                    "annotation `@{name}` received {} argument(s), which does not match its constructor parameters",
                    arguments.len()
                ),
            ));
        }
        if rest_index.is_none()
            && rule
                .maximum_parameters
                .is_some_and(|maximum| arguments.len() > maximum)
        {
            return Err(ConstantEvaluationError::new(
                annotation.span,
                format!(
                    "annotation `@{name}` received {} argument(s), which does not match its constructor parameters",
                    arguments.len()
                ),
            ));
        }

        let mut bound_arguments = Vec::with_capacity(arguments.len());
        for (index, parameter) in rule
            .parameters
            .iter()
            .enumerate()
            .take(positional_parameters)
        {
            let type_node = parameter.type_node.as_ref().ok_or_else(|| {
                ConstantEvaluationError::new(
                    annotation.span,
                    "annotation constructor parameters must declare a compile-time type",
                )
            })?;
            let argument = arguments.get(index);
            if argument.is_none_or(|argument| matches!(argument.value, ConstantValue::Undefined)) {
                if let Some(default) = &parameter.default_value {
                    let value = match default {
                        AnnotationDefault::Value(value) => value.clone(),
                        AnnotationDefault::Deferred(expression) => self
                            .compile_time
                            .as_ref()
                            .and_then(|context| {
                                context.annotation_default(
                                    &identity,
                                    expression,
                                    &self.evaluating_initializers,
                                )
                            })
                            .ok_or_else(|| {
                                ConstantEvaluationError::new(
                                annotation.span,
                                "annotation default requires its compile-time definition context",
                            )
                            })?
                            .map_err(|mut error| {
                                error.span = annotation.span;
                                error
                            })?,
                    };
                    bound_arguments.push(annotation_constant(value, annotation.span)?);
                    continue;
                }
                if parameter.is_optional {
                    bound_arguments.push(ConstantValue::Undefined);
                    continue;
                }
            }
            let Some(argument) = argument else {
                return Err(ConstantEvaluationError::new(
                    annotation.span,
                    format!("annotation `@{name}` received {} argument(s), which does not match its constructor parameters", arguments.len()),
                ));
            };
            if !self.annotation_type_accepts(type_node, Some(&argument.value), parameter_scope) {
                return Err(ConstantEvaluationError::new(
                    argument.span,
                    format!(
                        "annotation argument type `{}` is not assignable to parameter type `{}`",
                        argument.value.category(),
                        annotation_type_display(type_node)
                    ),
                ));
            }
            bound_arguments.push(argument.value.clone());
        }
        if let Some(rest_index) = rest_index {
            let parameter = &rule.parameters[rest_index];
            let type_node = parameter.type_node.as_ref().ok_or_else(|| {
                ConstantEvaluationError::new(
                    annotation.span,
                    "annotation constructor parameters must declare a compile-time type",
                )
            })?;
            let element_type = match &type_node.kind {
                TypeNodeKind::Array(inner)
                | TypeNodeKind::Readonly(inner)
                | TypeNodeKind::Rest(inner) => inner.as_ref(),
                _ => type_node,
            };
            for argument in arguments.get(rest_index..).unwrap_or_default() {
                if !self.annotation_type_accepts(
                    element_type,
                    Some(&argument.value),
                    parameter_scope,
                ) {
                    return Err(ConstantEvaluationError::new(
                        argument.span,
                        format!(
                            "annotation argument type `{}` is not assignable to rest parameter type `{}`",
                            argument.value.category(),
                            annotation_type_display(element_type)
                        ),
                    ));
                }
            }
            bound_arguments.push(ConstantValue::Array(
                arguments
                    .get(rest_index..)
                    .unwrap_or_default()
                    .iter()
                    .map(|argument| argument.value.clone())
                    .collect::<Vec<_>>()
                    .into(),
            ));
        }

        Ok(ConstantValue::Annotation {
            name: identity,
            arguments: bound_arguments,
        })
    }

    pub(crate) fn evaluate_annotation_arguments(
        &mut self,
        annotation: &'a Annotation,
    ) -> Result<Vec<EvaluatedConstant>, ConstantEvaluationError> {
        let mut values = Vec::new();
        for argument in &annotation.arguments {
            match argument {
                AnnotationArgument::Type(type_node) => {
                    return Err(ConstantEvaluationError::new(
                        type_node.span,
                        "ordinary annotations cannot accept type-syntax arguments",
                    ));
                }
                AnnotationArgument::Expression(expression) => {
                    values.push(EvaluatedConstant {
                        span: expression.span,
                        value: self.evaluate_annotation_constant(expression)?,
                    });
                }
                AnnotationArgument::Spread(spread) => {
                    let value = self.evaluate_annotation_constant(&spread.argument)?;
                    let ConstantValue::Array(elements) = value else {
                        return Err(ConstantEvaluationError::new(
                            spread.span,
                            "annotation spread arguments must be compile-time constant arrays",
                        ));
                    };
                    values.extend(elements.snapshot().iter().cloned().map(|value| {
                        EvaluatedConstant {
                            span: spread.span,
                            value,
                        }
                    }));
                }
            }
        }
        Ok(values)
    }

    pub(crate) fn evaluate_annotation_constant(
        &mut self,
        expression: &'a Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        annotation_constant(self.evaluate_constant(expression)?, expression.span)
    }

    pub(crate) fn constant_binding(&self, name: &str) -> Option<(usize, &ConstantBinding<'a>)> {
        self.constant_scopes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, scope)| scope.get(name).map(|binding| (index, binding)))
    }

    pub(crate) fn identifier_constant_binding(
        &self,
        identifier: &Identifier,
    ) -> Option<(usize, &ConstantBinding<'a>)> {
        match identifier
            .quote_origin
            .as_deref()
            .map(|origin| &origin.module)
        {
            None => self.constant_binding(&identifier.name),
            Some(QuoteModule::Local) => {
                Some((0, self.constant_scopes.first()?.get(&identifier.name)?))
            }
            Some(_) => None,
        }
    }

    pub(crate) fn evaluate_constant_identifier(
        &mut self,
        identifier: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if let Some(origin) = identifier.quote_origin.as_deref() {
            if origin.module != QuoteModule::Local {
                return self.compile_time.as_ref().map_or_else(
                    || {
                        Err(ConstantEvaluationError::new(
                            origin.invocation,
                            format!(
                                "cannot find quoted constant `{}` in its definition scope",
                                identifier.name
                            ),
                        ))
                    },
                    |context| {
                        context
                            .quoted_constant(identifier, origin)
                            .map_err(crate::compile_time::into_constant_error)
                    },
                );
            }
        }
        match self.identifier_constant_binding(identifier) {
            Some((_, ConstantBinding::Value(value))) => Ok(value.clone()),
            Some((scope_index, &ConstantBinding::Initializer(initializer))) => {
                self.evaluate_constant_binding(&identifier.name, span, scope_index, initializer)
            }
            binding => {
                if binding.is_none() {
                    if let Some(result) = self.compile_time.as_ref().and_then(|context| {
                        context.imported_constant(
                            None,
                            identifier,
                            span,
                            &self.evaluating_initializers,
                        )
                    }) {
                        return result;
                    }
                }
                Err(ConstantEvaluationError::new(
                    span,
                    if identifier.name == "Symbol" {
                        "annotation values cannot contain Symbol values"
                    } else {
                        "annotation values must be compile-time constants; runtime variables and function values are not allowed"
                    },
                ))
            }
        }
    }

    pub(crate) fn evaluate_constant_binding(
        &mut self,
        name: &str,
        span: Span,
        scope_index: usize,
        initializer: &'a Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if self
            .evaluating_initializers
            .iter()
            .any(|&active| std::ptr::eq(active, initializer))
        {
            return Err(ConstantEvaluationError::new(
                span,
                format!("cyclic annotation constant dependency through `{name}`"),
            ));
        }
        if self.evaluating_initializers.len() >= 64 {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation constant initializer recursion limit exceeded",
            ));
        }

        // An initializer can see its declaration scope and its ancestors.
        let inner_scopes = self.constant_scopes.split_off(scope_index + 1);
        self.evaluating_initializers.push(initializer);
        let mut result = self.evaluate_constant(initializer);
        self.evaluating_initializers.pop();
        self.constant_scopes.extend(inner_scopes);
        if let Ok(value) = &mut result {
            if scope_index == 0 {
                if let Some(context) = &self.compile_time {
                    context.share_constant_array(name, initializer.span, value);
                }
            }
            self.constant_scopes[scope_index]
                .insert(name.to_owned(), ConstantBinding::Value(value.clone()));
        }
        result
    }

    pub(crate) fn evaluate_constant(
        &mut self,
        expression: &'a Expression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        Ok(self
            .evaluate_chain(expression)?
            .unwrap_or(ConstantValue::Undefined))
    }

    pub(crate) fn evaluate_chain(
        &mut self,
        expression: &'a Expression,
    ) -> Result<ChainValue, ConstantEvaluationError> {
        let value = match &expression.kind {
            ExpressionKind::IntLiteral(text) => parse_int_literal(text)
                .map(ConstantValue::Int)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        expression.span,
                        "annotation Int literal is out of 64-bit signed integer range",
                    )
                }),
            ExpressionKind::FloatLiteral(text) => parse_float_literal(text)
                .filter(|value| value.is_finite())
                .map(ConstantValue::Float)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        expression.span,
                        "annotation Float literal is not a finite constant",
                    )
                }),
            ExpressionKind::StringLiteral(string) => {
                Ok(ConstantValue::String(string.value.clone()))
            }
            ExpressionKind::BooleanLiteral(value) => Ok(ConstantValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(ConstantValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(ConstantValue::Undefined),
            ExpressionKind::Parenthesized(inner) => self.evaluate_constant(inner),
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.evaluate_constant(inner)?;
                crate::evaluation::checked_cast(
                    value,
                    type_node,
                    self.compile_time
                        .as_ref()
                        .and_then(|context| context.cast_types())
                        .unwrap_or(&self.environment.cast_types),
                    |_| false,
                )
                .map_err(|message| ConstantEvaluationError::new(expression.span, message))
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::with_capacity(elements.len());
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_constant(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            let value = self.evaluate_constant(&spread.argument)?;
                            let ConstantValue::Array(elements) = value else {
                                return Err(ConstantEvaluationError::new(
                                    spread.span,
                                    "annotation array spreads must be compile-time constant arrays",
                                ));
                            };
                            values.extend(elements.snapshot().iter().cloned());
                        }
                        ArrayElement::Hole => values.push(ConstantValue::Undefined),
                    }
                }
                Ok(ConstantValue::Array(values.into()))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.evaluate_constant(operand)?;
                self.evaluate_unary(*operator, value, expression.span)
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => self.evaluate_binary(*operator, left, right, expression.span),
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                let condition = self.evaluate_constant(condition)?;
                if constant_is_truthy(&condition) {
                    self.evaluate_constant(when_true)
                } else {
                    self.evaluate_constant(when_false)
                }
            }
            ExpressionKind::Call {
                callee,
                type_arguments,
                arguments,
                trailing_closure,
                optional,
            } => {
                return self.evaluate_call(
                    callee,
                    type_arguments,
                    arguments,
                    trailing_closure.as_deref(),
                    *optional,
                    expression.span,
                )
            }
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                return self.evaluate_constant_member(object, property, *optional, expression.span);
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let Some(object) = chain_receiver(self.evaluate_chain(object)?, *optional) else {
                    return Ok(None);
                };
                let index = self.evaluate_constant(index)?;
                evaluate_constant_index(&object, &index, expression.span)
            }
            ExpressionKind::Template(template) => self.evaluate_template(template),
            ExpressionKind::Annotation(annotation) => {
                let name = annotation_name(annotation);
                let AnnotationSymbol::UserAnnotation(rule) =
                    self.semantics.resolve_annotation(&annotation.name)
                else {
                    return Err(ConstantEvaluationError::new(
                        annotation.span,
                        format!("unknown nested annotation `@{name}`"),
                    ));
                };
                self.evaluate_annotation_call_with_rule(annotation, &rule)
            }
            ExpressionKind::Identifier(identifier) => {
                self.evaluate_constant_identifier(identifier, expression.span)
            }
            ExpressionKind::Arrow(_) | ExpressionKind::Function(_) | ExpressionKind::Class(_) => {
                Err(ConstantEvaluationError::new(
                    expression.span,
                    "annotation values cannot contain functions, closures, or class values",
                ))
            }
            ExpressionKind::New { .. } => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain class instances",
            )),
            ExpressionKind::Await(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain asynchronous expressions",
            )),
            ExpressionKind::Yield(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain yield expressions",
            )),
            ExpressionKind::Import(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain dynamic imports or Promise values",
            )),
            ExpressionKind::Update { .. } | ExpressionKind::Assignment { .. } => {
                Err(ConstantEvaluationError::new(
                    expression.span,
                    "annotation values cannot contain assignments or update expressions",
                ))
            }
            ExpressionKind::InstanceOf { .. } => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot depend on runtime `instanceof` checks",
            )),
            ExpressionKind::Match(match_expression) => {
                self.evaluate_constant_match(match_expression)
            }
            ExpressionKind::Quote(_) => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot contain quote expressions",
            )),
            ExpressionKind::This | ExpressionKind::Super => Err(ConstantEvaluationError::new(
                expression.span,
                "annotation values cannot use `this` or `super`",
            )),
        }?;
        Ok(Some(value))
    }

    pub(crate) fn evaluate_constant_match(
        &mut self,
        expression: &'a MatchExpression,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        let subject = self.evaluate_constant(&expression.subject)?;
        for arm in &expression.arms {
            let mut scope = ConstantScope::new();
            if !self.constant_pattern_matches(&arm.pattern, &subject, &mut scope)? {
                continue;
            }
            let value = self.with_constant_scope(scope, |evaluator| {
                if let Some(guard) = &arm.guard {
                    match evaluator.evaluate_constant(guard)? {
                        ConstantValue::Boolean(true) => {}
                        ConstantValue::Boolean(false) => return Ok(None),
                        _ => {
                            return Err(ConstantEvaluationError::new(
                                guard.span,
                                "annotation constant match guard must be Boolean",
                            ))
                        }
                    }
                }
                let value = match &arm.body {
                    MatchArmBody::Expression(result) => evaluator.evaluate_constant(result)?,
                    MatchArmBody::Block(block) => evaluator
                        .evaluate_constant_match_block(block)?
                        .ok_or_else(|| {
                        ConstantEvaluationError::new(
                            block.span,
                            "an annotation constant match arm must produce a value",
                        )
                    })?,
                };
                Ok(Some(value))
            })?;
            if let Some(value) = value {
                return Ok(value);
            }
        }
        Err(ConstantEvaluationError::new(
            expression.span,
            "annotation constant match has no matching arm",
        ))
    }

    pub(crate) fn evaluate_constant_match_block(
        &mut self,
        block: &'a BlockStatement,
    ) -> Result<Option<ConstantValue>, ConstantEvaluationError> {
        self.with_constant_scope(
            constant_scope_for_statements(&block.statements),
            |evaluator| {
                for (index, statement) in block.statements.iter().enumerate() {
                    let tail = index + 1 == block.statements.len();
                    if let Some(value) =
                        evaluator.evaluate_constant_match_statement(statement, tail)?
                    {
                        return Ok(Some(value));
                    }
                }
                Ok(None)
            },
        )
    }

    pub(crate) fn evaluate_constant_match_statement(
        &mut self,
        statement: &'a Statement,
        tail: bool,
    ) -> Result<Option<ConstantValue>, ConstantEvaluationError> {
        match &statement.kind {
            StatementKind::Expression(statement) => {
                if let ExpressionKind::Yield(yield_expression) = &statement.expression.kind {
                    if yield_expression.delegate {
                        return Err(ConstantEvaluationError::new(
                            yield_expression.span,
                            "annotation constant match cannot delegate yield",
                        ));
                    }
                    return match &yield_expression.argument {
                        Some(value) => self.evaluate_constant(value).map(Some),
                        None => Ok(Some(ConstantValue::Undefined)),
                    };
                }
                let value = self.evaluate_constant(&statement.expression)?;
                Ok((tail && !statement.has_semicolon).then_some(value))
            }
            StatementKind::Variable(variable) if variable.kind == VariableKind::Const => {
                for declaration in &variable.declarations {
                    if let Some(initializer) = &declaration.initializer {
                        if let Some(name) = declaration.pattern.as_identifier() {
                            self.evaluate_constant_identifier(name, name.span)?;
                        } else {
                            self.evaluate_constant(initializer)?;
                        }
                    }
                }
                Ok(None)
            }
            StatementKind::Block(block) => self.evaluate_constant_match_block(block),
            StatementKind::If(statement) => {
                let branch = match self.evaluate_constant(&statement.condition)? {
                    ConstantValue::Boolean(true) => Some(statement.then_branch.as_ref()),
                    ConstantValue::Boolean(false) => statement.else_branch.as_deref(),
                    _ => {
                        return Err(ConstantEvaluationError::new(
                            statement.condition.span,
                            "annotation constant match condition must be Boolean",
                        ))
                    }
                };
                match branch {
                    Some(branch) => self.evaluate_constant_match_statement(branch, false),
                    None => Ok(None),
                }
            }
            StatementKind::Empty => Ok(None),
            _ => Err(ConstantEvaluationError::new(
                statement.span,
                "statement cannot be evaluated in an annotation constant match",
            )),
        }
    }

    pub(crate) fn constant_pattern_matches(
        &self,
        pattern: &Pattern,
        value: &ConstantValue,
        scope: &mut ConstantScope<'_>,
    ) -> Result<bool, ConstantEvaluationError> {
        self.constant_pattern_matches_inner(pattern, value, scope)
    }

    pub(crate) fn constant_pattern_matches_inner(
        &self,
        pattern: &Pattern,
        value: &ConstantValue,
        scope: &mut ConstantScope<'_>,
    ) -> Result<bool, ConstantEvaluationError> {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Hole => Ok(true),
            PatternKind::Binding(name) => {
                scope.insert(name.name.clone(), ConstantBinding::Value(value.clone()));
                Ok(true)
            }
            PatternKind::Literal(literal) => Ok(constant_matches_pattern_literal(value, literal)),
            PatternKind::FloatConstant(name) => Ok(match (&*name.name, value) {
                (name, ConstantValue::Float(value)) => {
                    crate::pattern_values::matches_special_number(name, *value)
                }
                _ => false,
            }),
            PatternKind::Type { binding, type_node } => {
                let matches =
                    self.annotation_type_accepts(type_node, Some(value), self.declaration_scope());
                if matches {
                    if let Some(name) = binding {
                        scope.insert(name.name.clone(), ConstantBinding::Value(value.clone()));
                    }
                }
                Ok(matches)
            }
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    let mut bindings = ConstantScope::new();
                    if self.constant_pattern_matches_inner(pattern, value, &mut bindings)? {
                        scope.extend(bindings);
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Array(array) => {
                let ConstantValue::Array(values) = value else {
                    return Ok(false);
                };
                let (elements, rest) = match array.elements.split_last() {
                    Some((
                        Pattern {
                            kind: PatternKind::Rest(rest),
                            ..
                        },
                        elements,
                    )) => (elements, Some(rest.as_ref())),
                    _ => (array.elements.as_slice(), None),
                };
                if values.len() < elements.len()
                    || (rest.is_none() && values.len() != elements.len())
                {
                    return Ok(false);
                }
                for (element, value) in elements.iter().zip(values.snapshot().iter()) {
                    if !self.constant_pattern_matches_inner(element, value, scope)? {
                        return Ok(false);
                    }
                }
                match rest {
                    Some(rest) => self.constant_pattern_matches_inner(
                        rest,
                        &ConstantValue::Array(values.snapshot()[elements.len()..].to_vec().into()),
                        scope,
                    ),
                    None => Ok(true),
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload: None,
            } => {
                if let Some(LinkedType::Enum {
                    declaration,
                    canonical,
                }) = self
                    .declaration_scope()
                    .and_then(|scope| scope.lookup(&name.segments, name.span, true))
                {
                    nominal::enum_constant(&declaration, &canonical, member)?;
                    return Ok(
                        matches!(value, ConstantValue::Enum { name: owner, member: actual }
                        if *owner == nominal::enum_identity(&canonical, &declaration) && crate::pattern_values::same_enum_member(&declaration, actual, &member.name)),
                    );
                }
                let [identifier] = name.segments.as_slice() else {
                    return Ok(false);
                };
                let expected = self.constant_enum_member(identifier, member, pattern.span)?;
                if let (
                    ConstantValue::Enum {
                        name: owner,
                        member: actual,
                    },
                    Some((_, ConstantBinding::Enum(decl))),
                ) = (value, self.identifier_constant_binding(identifier))
                {
                    return Ok(*owner == identifier.name
                        && crate::pattern_values::same_enum_member(decl, actual, &member.name));
                }
                Ok(constant_strict_equal(value, &expected))
            }
            PatternKind::Enum { .. } => Ok(false),
            PatternKind::Rest(inner) => self.constant_pattern_matches_inner(inner, value, scope),
        }
    }
}
