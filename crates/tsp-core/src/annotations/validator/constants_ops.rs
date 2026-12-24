//! Annotations: validator submodule.

use super::*;

impl<'a> AnnotationValidator<'a> {
    pub(crate) fn evaluate_unary(
        &self,
        operator: UnaryOperator,
        value: ConstantValue,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        apply_constant_unary(operator, value, span)
    }

    pub(crate) fn evaluate_binary(
        &mut self,
        operator: BinaryOperator,
        left: &'a Expression,
        right: &'a Expression,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if matches!(
            operator,
            BinaryOperator::LogicalAnd
                | BinaryOperator::LogicalOr
                | BinaryOperator::NullishCoalescing
        ) {
            let left = self.evaluate_constant(left)?;
            let left_truthy = constant_is_truthy(&left);
            return match operator {
                BinaryOperator::LogicalAnd if !left_truthy => Ok(left),
                BinaryOperator::LogicalOr if left_truthy => Ok(left),
                BinaryOperator::NullishCoalescing
                    if !matches!(left, ConstantValue::Null | ConstantValue::Undefined) =>
                {
                    Ok(left)
                }
                _ => self.evaluate_constant(right),
            };
        }

        let left = self.evaluate_constant(left)?;
        let right = self.evaluate_constant(right)?;
        apply_constant_binary(operator, left, right, span)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn evaluate_call(
        &mut self,
        callee: &'a Expression,
        type_arguments: &[TypeNode],
        arguments: &'a [CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, ConstantEvaluationError> {
        let mut members = Vec::new();
        let quote_origin = callee_path(callee, &mut members).and_then(|root| {
            root.quote_origin
                .as_deref()
                .map(|origin| (&root.name, origin))
        });
        if let Some((name, origin)) = quote_origin {
            if !matches!(origin.module, QuoteModule::Local | QuoteModule::Prelude) {
                return Err(ConstantEvaluationError::new(
                    origin.invocation,
                    format!(
                        "cannot evaluate quoted annotation callee `{name}` in its definition scope"
                    ),
                ));
            }
        }
        let standard = self
            .semantics
            .prelude_callee(callee, |name| match quote_origin {
                Some((_, origin)) if origin.module == QuoteModule::Local => self
                    .constant_scopes
                    .first()
                    .is_some_and(|scope| scope.contains_key(name)),
                Some(_) => false,
                None => self.constant_binding(name).is_some(),
            });
        let Some(conversion) = standard.and_then(ConstantConversion::from_std_name) else {
            if standard.is_none()
                && quote_origin.is_none_or(|(_, origin)| origin.module != QuoteModule::Prelude)
            {
                if let Some(compile_time) = &self.compile_time {
                    if let Some(callee_name) =
                        compile_time.compile_time_callee_name(callee, |name| {
                            quote_origin.is_none()
                                && self
                                    .constant_binding(name)
                                    .is_some_and(|(index, _)| index != 0)
                        })
                    {
                        let local_bindings = self
                            .constant_scopes
                            .iter()
                            .skip(1)
                            .flat_map(|scope| scope.keys().cloned())
                            .collect();
                        return compile_time
                            .call_named(
                                &callee_name,
                                arguments,
                                type_arguments,
                                span,
                                local_bindings,
                            )
                            .map(Some)
                            .map_err(crate::compile_time::into_constant_error);
                    }
                }
            }
            if optional || callee_contains_optional_link(callee) {
                if chain_receiver(self.evaluate_chain(callee)?, optional).is_none() {
                    return Ok(None);
                }
                self.evaluate_call_arguments(arguments)?;
            }
            let message = match &strip_parenthesized(callee).kind {
                ExpressionKind::Identifier(identifier) if identifier.name == "Promise" => {
                    "annotation values cannot contain Promise values"
                }
                ExpressionKind::Identifier(identifier)
                    if self.environment.imports.get(&identifier.name)
                        .is_none_or(|imported| imported.module == "std") =>
                {
                    "annotation values may only call the deterministic Int, Float, String, or Boolean conversions"
                }
                _ => "annotation values cannot contain ordinary function calls or Promise values",
            };
            return Err(ConstantEvaluationError::new(span, message));
        };
        if trailing_closure.is_some() || !type_arguments.is_empty() {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation conversion expressions cannot use generics or closures",
            ));
        }
        let values = self.evaluate_call_arguments(arguments)?;
        let [value] = values.as_slice() else {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation conversion expressions require exactly one argument",
            ));
        };
        apply_constant_conversion(conversion, value.clone(), span).map(Some)
    }

    pub(crate) fn evaluate_call_arguments(
        &mut self,
        arguments: &'a [CallArgument],
    ) -> Result<Vec<ConstantValue>, ConstantEvaluationError> {
        evaluate_call_arguments(
            arguments,
            |expr| self.evaluate_constant(expr),
            |span| {
                ConstantEvaluationError::new(
                    span,
                    "annotation spread arguments must be compile-time constant arrays",
                )
            },
        )
    }

    pub(crate) fn evaluate_constant_member(
        &mut self,
        object: &'a Expression,
        property: &Identifier,
        optional: bool,
        span: Span,
    ) -> Result<ChainValue, ConstantEvaluationError> {
        if let Some(path) = nominal::member_path(object) {
            let root = &path[0];
            if matches!(
                self.identifier_constant_binding(root),
                None | Some((_, ConstantBinding::Enum(_)))
            ) {
                if let Some(LinkedType::Enum {
                    declaration,
                    canonical,
                }) = self
                    .declaration_scope()
                    .and_then(|scope| scope.lookup(&path, object.span, true))
                {
                    return nominal::enum_constant(&declaration, &canonical, property).map(Some);
                }
            }
        }
        if let ExpressionKind::Identifier(identifier) = &strip_parenthesized(object).kind {
            let binding = self.identifier_constant_binding(identifier);
            let imported_value = binding.is_none()
                && identifier
                    .quote_origin
                    .as_deref()
                    .is_none_or(|origin| origin.module == QuoteModule::Local)
                && self
                    .compile_time
                    .as_ref()
                    .is_some_and(|context| context.has_named_constant_import(&identifier.name));
            if !imported_value
                && !matches!(
                    binding,
                    Some((
                        _,
                        ConstantBinding::Initializer(_) | ConstantBinding::Value(_)
                    ))
                )
            {
                if binding.is_none()
                    && identifier
                        .quote_origin
                        .as_deref()
                        .is_none_or(|origin| origin.module == QuoteModule::Local)
                {
                    if let Some(result) = self.compile_time.as_ref().and_then(|context| {
                        context.imported_constant(
                            Some(&identifier.name),
                            property,
                            span,
                            &self.evaluating_initializers,
                        )
                    }) {
                        return result.map(Some);
                    }
                }
                return self
                    .constant_enum_member(identifier, property, span)
                    .map(Some);
            }
        }
        let Some(value) = chain_receiver(self.evaluate_chain(object)?, optional) else {
            return Ok(None);
        };
        if property.name == "length" {
            return evaluate_constant_length(value, span).map(Some);
        }
        Err(ConstantEvaluationError::new(
            span,
            "annotation values must be compile-time constants; runtime member access is not allowed",
        ))
    }

    pub(crate) fn constant_enum_member(
        &self,
        identifier: &Identifier,
        property: &Identifier,
        span: Span,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if let Some(origin) = identifier.quote_origin.as_deref() {
            if origin.module != QuoteModule::Local {
                return Err(ConstantEvaluationError::new(
                    origin.invocation,
                    format!(
                        "cannot evaluate quoted annotation member `{}.{}` in its definition scope",
                        identifier.name, property.name
                    ),
                ));
            }
        }
        if identifier.name == "Promise" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Promise values",
            ));
        }
        if identifier.name == "Symbol" {
            return Err(ConstantEvaluationError::new(
                span,
                "annotation values cannot contain Symbol values",
            ));
        }
        if let Some((_, binding)) = self.identifier_constant_binding(identifier) {
            let ConstantBinding::Enum(declaration) = binding else {
                return Err(ConstantEvaluationError::new(
                    span,
                    "annotation values must be compile-time constants; runtime member access is not allowed",
                ));
            };
            if declaration
                .members
                .iter()
                .any(|member| member.fields.is_some())
            {
                return Err(ConstantEvaluationError::new(
                    span,
                    "annotation values cannot reference data-carrying enum variants",
                ));
            }
            if !declaration
                .members
                .iter()
                .any(|member| member.name.name == property.name)
            {
                return Err(ConstantEvaluationError::new(
                    span,
                    format!(
                        "unknown enum member `{}.{}`",
                        identifier.name, property.name
                    ),
                ));
            }
            return Ok(ConstantValue::Enum {
                name: identifier.name.clone(),
                member: property.name.clone(),
            });
        }

        let imported = self.environment.imports.get(&identifier.name);
        let canonical = imported.map_or(identifier.name.as_str(), |imported| {
            imported.canonical.as_str()
        });
        if imported.is_some_and(|imported| imported.module == "std")
            && stdlib::has_enum_member("std", canonical, &property.name)
        {
            return Ok(ConstantValue::Enum {
                name: canonical.to_owned(),
                member: property.name.clone(),
            });
        }
        if is_builtin_constant_enum(canonical) {
            return Err(ConstantEvaluationError::new(
                span,
                format!("unknown enum member `{}.{}`", canonical, property.name),
            ));
        }
        Err(ConstantEvaluationError::new(
            span,
            "annotation values must be compile-time constants; runtime member access is not allowed",
        ))
    }

    pub(crate) fn evaluate_template(
        &mut self,
        template: &'a TemplateLiteral,
    ) -> Result<ConstantValue, ConstantEvaluationError> {
        if template.quasis.len() != template.expressions.len() + 1 {
            return Err(ConstantEvaluationError::new(
                template.span,
                "malformed template literal in annotation constant expression",
            ));
        }
        let mut value = Utf16String::default();
        for (index, quasi) in template.quasis.iter().enumerate() {
            push_cooked_utf16_quasi(&mut value, &quasi.raw);
            if let Some(expression) = template.expressions.get(index) {
                let expression_value = self.evaluate_constant(expression)?;
                let Some(expression_string) = constant_to_string(&expression_value) else {
                    return Err(ConstantEvaluationError::new(
                        expression.span,
                        format!(
                            "annotation template interpolation cannot convert `{}` to String",
                            expression_value.category()
                        ),
                    ));
                };
                value.push_string(&expression_string);
            }
        }
        Ok(ConstantValue::from_utf16_string(value))
    }
}
