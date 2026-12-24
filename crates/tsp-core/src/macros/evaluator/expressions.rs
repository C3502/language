//! Macro evaluator: expression, chain and namespace evaluation.

use super::collections::std_collection_class;
use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn evaluate_expression(
        &mut self,
        expression: &Expression,
    ) -> MacroResult<MacroValue> {
        let result = self.evaluate_chain(expression)?;
        let value = self.chain_value(result)?;
        Ok(value)
    }

    pub(in crate::macros) fn chain_value(
        &mut self,
        result: ChainResult<'_>,
    ) -> MacroResult<MacroValue> {
        match result {
            ChainResult::ShortCircuit => Ok(MacroValue::Undefined),
            ChainResult::Value(value) => Ok(value),
            ChainResult::Member(object, name, span) => self.read_member(span, object, &name),
        }
    }

    pub(in crate::macros) fn chain_receiver(
        &mut self,
        object: &Expression,
        optional: bool,
    ) -> MacroResult<Option<MacroValue>> {
        let result = self.evaluate_chain(object)?;
        if matches!(result, ChainResult::ShortCircuit) {
            return Ok(None);
        }
        let value = self.chain_value(result)?;
        if optional && matches!(value, MacroValue::Null | MacroValue::Undefined) {
            Ok(None)
        } else {
            Ok(Some(value))
        }
    }

    pub(in crate::macros) fn evaluate_chain<'e>(
        &mut self,
        expression: &'e Expression,
    ) -> MacroResult<ChainResult<'e>> {
        self.state.tick(expression.span)?;
        match self.resolve_expression_binding(expression) {
            Some(ImportBinding::PreludeClass(name)) => {
                return Ok(ChainResult::Value(MacroValue::PreludeClass(name)));
            }
            Some(ImportBinding::Class(reference)) => {
                if let Some(class) = self.world.class_data(reference) {
                    return Ok(ChainResult::Value(MacroValue::Class(class)));
                }
            }
            Some(ImportBinding::Enum(reference)) => {
                if let Some(data) = self.world.enum_data(reference) {
                    return Ok(ChainResult::Value(MacroValue::Enum(data)));
                }
            }
            Some(ImportBinding::BuiltinNamespace(name)) => {
                return Ok(ChainResult::Value(MacroValue::PreludeClass(name)));
            }
            Some(ImportBinding::Builtin(builtin)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "builtin:{builtin:?}"
                ))));
            }
            Some(ImportBinding::StdEnum(name)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "enum:{name}"
                ))));
            }
            Some(ImportBinding::StdNamespace(source)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "stdns:{source}"
                ))));
            }
            Some(ImportBinding::StdClass(class)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "stdclass:{class}"
                ))));
            }
            Some(ImportBinding::StdFunction(name)) => {
                return Ok(ChainResult::Value(MacroValue::Opaque(format!(
                    "stdmath:{name}"
                ))));
            }
            _ => {}
        }
        match &expression.kind {
            ExpressionKind::Parenthesized(inner) => match self.evaluate_chain(inner)? {
                ChainResult::ShortCircuit => Ok(ChainResult::Value(MacroValue::Undefined)),
                result => Ok(result),
            },
            ExpressionKind::Member {
                object,
                property,
                optional,
            } => {
                let Some(receiver) = self.chain_receiver(object, *optional)? else {
                    return Ok(ChainResult::ShortCircuit);
                };
                Ok(ChainResult::Member(
                    receiver,
                    property.name.as_str().into(),
                    property.span,
                ))
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                let Some(receiver) = self.chain_receiver(object, *optional)? else {
                    return Ok(ChainResult::ShortCircuit);
                };
                let key = self.evaluate_expression(index)?;
                if matches!(
                    receiver,
                    MacroValue::Context | MacroValue::SourceFile(_) | MacroValue::TypeChecker(_)
                ) {
                    if let MacroValue::String(name) = key {
                        return Ok(ChainResult::Member(receiver, name.into(), expression.span));
                    }
                }
                self.read_index(expression.span, receiver, key)
                    .map(ChainResult::Value)
            }
            ExpressionKind::Call {
                callee,
                arguments,
                trailing_closure,
                optional,
                ..
            } => self.evaluate_call(
                expression.span,
                callee,
                arguments,
                trailing_closure.as_deref(),
                *optional,
            ),
            ExpressionKind::Await(inner) => {
                let value = self.evaluate_expression(inner)?;
                Ok(ChainResult::Value(
                    self.await_value(expression.span, value)?,
                ))
            }
            _ => self
                .evaluate_plain_expression(expression)
                .map(ChainResult::Value),
        }
    }

    pub(in crate::macros) fn evaluate_plain_expression(
        &mut self,
        expression: &Expression,
    ) -> MacroResult<MacroValue> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(value) = identifier
                    .quote_origin
                    .is_none()
                    .then(|| self.lookup(&identifier.name))
                    .flatten()
                {
                    return value.ok_or_else(|| {
                        MacroError::new(
                            identifier.span,
                            "macro-execution",
                            format!("macro binding `{}` is uninitialized", identifier.name),
                        )
                    });
                }
                if identifier.name == "Ordering" {
                    return Ok(MacroValue::Opaque("enum:Ordering".to_owned()));
                }
                if matches!(
                    identifier.name.as_str(),
                    "Promise"
                        | "Date"
                        | "Json"
                        | "Base64"
                        | "AbortController"
                        | "AbortSignal"
                        | "Timer"
                ) {
                    return Ok(MacroValue::Opaque(format!("stdclass:{}", identifier.name)));
                }
                if matches!(
                    identifier.name.as_str(),
                    "JsonValue" | "TextEncoding" | "Month" | "Weekday" | "SettleMode"
                ) {
                    return Ok(MacroValue::Opaque(format!("enum:{}", identifier.name)));
                }
                Err(MacroError::new(
                    identifier.span,
                    "macro-execution",
                    format!("unknown macro value `{}`", identifier.name),
                ))
            }
            ExpressionKind::IntLiteral(value) => {
                let parsed = crate::annotations::parse_int_literal(value).ok_or_else(|| {
                    MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!("invalid integer literal `{value}`"),
                    )
                })?;
                Ok(MacroValue::Int(parsed))
            }
            ExpressionKind::FloatLiteral(value) => {
                let parsed = crate::annotations::parse_float_literal(value)
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| {
                        MacroError::new(
                            expression.span,
                            "macro-execution",
                            format!("invalid float literal `{value}`"),
                        )
                    })?;
                Ok(MacroValue::Float(parsed))
            }
            ExpressionKind::StringLiteral(value) => Ok(MacroValue::String(value.value.clone())),
            ExpressionKind::BooleanLiteral(value) => Ok(MacroValue::Boolean(*value)),
            ExpressionKind::NullLiteral => Ok(MacroValue::Null),
            ExpressionKind::UndefinedLiteral => Ok(MacroValue::Undefined),
            ExpressionKind::This => self.this_value.clone().ok_or_else(|| {
                MacroError::new(
                    expression.span,
                    "macro-execution",
                    "`this` is not available outside a class method or constructor",
                )
            }),
            ExpressionKind::Super => Ok(MacroValue::Opaque("super".to_owned())),
            ExpressionKind::Arrow(arrow) => Ok(MacroValue::Closure(self.closure_from_arrow(
                arrow,
                self.this_value.clone(),
                self.super_value.clone(),
            ))),
            ExpressionKind::Function(function) => Ok(MacroValue::Closure(
                self.closure_from_function_expression(function),
            )),
            ExpressionKind::Class(class) => {
                let data = self.define_local_class_expression(class)?;
                if let Some(name) = &class.name {
                    self.bind(name.name.clone(), MacroValue::Class(data.clone()));
                }
                Ok(MacroValue::Class(data))
            }
            ExpressionKind::ArrayLiteral(elements) => {
                let mut values = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        ArrayElement::Spread(spread) => {
                            let value = self.evaluate_expression(&spread.argument)?;
                            values.extend(self.iterable_values(&value, spread.span)?);
                        }
                        ArrayElement::Hole => values.push(MacroValue::Undefined),
                    }
                }
                Ok(MacroValue::Array(values.into()))
            }
            ExpressionKind::Unary { operator, operand } => {
                let value = self.evaluate_expression(operand)?;
                match (operator, value) {
                    (UnaryOperator::Not, value) => Ok(MacroValue::Boolean(!truthy(&value))),
                    (UnaryOperator::Negate, MacroValue::Float(value)) => {
                        Ok(MacroValue::Float(-value))
                    }
                    (UnaryOperator::Negate, MacroValue::Int(value)) => {
                        value.checked_neg().map(MacroValue::Int).ok_or_else(|| {
                            MacroError::new(
                                expression.span,
                                "macro-execution",
                                "Int negation overflow",
                            )
                        })
                    }
                    (UnaryOperator::BitwiseNot, MacroValue::Int(value)) => {
                        Ok(MacroValue::Int(!value))
                    }
                    (UnaryOperator::Positive, MacroValue::Float(value)) => {
                        Ok(MacroValue::Float(value))
                    }
                    (operator, value) => Err(MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!(
                            "operator {operator:?} cannot be applied to {} in a macro",
                            value.type_description()
                        ),
                    )),
                }
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                if *operator == BinaryOperator::LogicalAnd {
                    let left_value = self.evaluate_expression(left)?;
                    return if truthy(&left_value) {
                        self.evaluate_expression(right)
                    } else {
                        Ok(left_value)
                    };
                }
                if *operator == BinaryOperator::LogicalOr {
                    let left_value = self.evaluate_expression(left)?;
                    return if truthy(&left_value) {
                        Ok(left_value)
                    } else {
                        self.evaluate_expression(right)
                    };
                }
                if *operator == BinaryOperator::NullishCoalescing {
                    let left_value = self.evaluate_expression(left)?;
                    return if matches!(left_value, MacroValue::Null | MacroValue::Undefined) {
                        self.evaluate_expression(right)
                    } else {
                        Ok(left_value)
                    };
                }
                let left_value = self.evaluate_expression(left)?;
                let right_value = self.evaluate_expression(right)?;
                evaluate_binary(expression.span, *operator, left_value, right_value)
            }
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                if truthy(&self.evaluate_expression(condition)?) {
                    self.evaluate_expression(when_true)
                } else {
                    self.evaluate_expression(when_false)
                }
            }
            ExpressionKind::Update {
                operator,
                prefix,
                operand,
            } => {
                let place = self.resolve_place(operand)?;
                let old_value = self.read_place_value(&place, expression.span)?;
                let new_value = match (operator, &old_value) {
                    (UpdateOperator::Increment, MacroValue::Float(value)) => {
                        MacroValue::Float(*value + 1.0)
                    }
                    (UpdateOperator::Decrement, MacroValue::Float(value)) => {
                        MacroValue::Float(*value - 1.0)
                    }
                    (UpdateOperator::Increment, MacroValue::Int(value)) => {
                        value.checked_add(1).map(MacroValue::Int).ok_or_else(|| {
                            MacroError::new(
                                expression.span,
                                "macro-execution",
                                "Int increment overflow",
                            )
                        })?
                    }
                    (UpdateOperator::Decrement, MacroValue::Int(value)) => {
                        value.checked_sub(1).map(MacroValue::Int).ok_or_else(|| {
                            MacroError::new(
                                expression.span,
                                "macro-execution",
                                "Int decrement overflow",
                            )
                        })?
                    }
                    (operator, value) => {
                        return Err(MacroError::new(
                            expression.span,
                            "macro-execution",
                            format!(
                                "operator {operator:?} cannot be applied to {} in a macro",
                                value.type_description()
                            ),
                        ));
                    }
                };
                self.write_place(place, new_value.clone(), operand.span)?;
                if *prefix {
                    Ok(new_value)
                } else {
                    Ok(old_value)
                }
            }
            ExpressionKind::Assignment {
                target,
                operator,
                value,
            } => {
                let place = self.resolve_place(target)?;
                match operator {
                    AssignmentOperator::Assign => {
                        let value = self.evaluate_expression(value)?;
                        self.write_place(place, value.clone(), target.span)?;
                        Ok(value)
                    }
                    AssignmentOperator::LogicalAndAssign
                    | AssignmentOperator::LogicalOrAssign
                    | AssignmentOperator::NullishAssign => {
                        let old_value = self.read_place_value(&place, target.span)?;
                        let short_circuit = match operator {
                            AssignmentOperator::LogicalAndAssign => !truthy(&old_value),
                            AssignmentOperator::LogicalOrAssign => truthy(&old_value),
                            AssignmentOperator::NullishAssign => {
                                !matches!(old_value, MacroValue::Null | MacroValue::Undefined)
                            }
                            _ => unreachable!(),
                        };
                        if short_circuit {
                            Ok(old_value)
                        } else {
                            let value = self.evaluate_expression(value)?;
                            self.write_place(place, value.clone(), target.span)?;
                            Ok(value)
                        }
                    }
                    _ => {
                        let old_value = self.read_place_value(&place, target.span)?;
                        let right = self.evaluate_expression(value)?;
                        let binary = match operator {
                            AssignmentOperator::AddAssign => BinaryOperator::Add,
                            AssignmentOperator::SubtractAssign => BinaryOperator::Subtract,
                            AssignmentOperator::MultiplyAssign => BinaryOperator::Multiply,
                            AssignmentOperator::DivideAssign => BinaryOperator::Divide,
                            AssignmentOperator::RemainderAssign => BinaryOperator::Remainder,
                            AssignmentOperator::ExponentAssign => BinaryOperator::Exponent,
                            AssignmentOperator::BitwiseAndAssign => BinaryOperator::BitwiseAnd,
                            AssignmentOperator::BitwiseOrAssign => BinaryOperator::BitwiseOr,
                            AssignmentOperator::BitwiseXorAssign => BinaryOperator::BitwiseXor,
                            AssignmentOperator::ShiftLeftAssign => BinaryOperator::ShiftLeft,
                            AssignmentOperator::ShiftRightAssign => BinaryOperator::ShiftRight,
                            AssignmentOperator::UnsignedShiftRightAssign => {
                                BinaryOperator::UnsignedShiftRight
                            }
                            _ => unreachable!(),
                        };
                        let new_value = evaluate_binary(expression.span, binary, old_value, right)?;
                        self.write_place(place, new_value.clone(), target.span)?;
                        Ok(new_value)
                    }
                }
            }
            ExpressionKind::InstanceOf { value, type_node } => {
                let value = self.evaluate_expression(value)?;
                let name = match &type_node.kind {
                    TypeNodeKind::Named { name, .. } => name.name.clone(),
                    TypeNodeKind::Qualified { name, .. } => name
                        .segments
                        .iter()
                        .map(|s| s.name.clone())
                        .collect::<Vec<_>>()
                        .join("."),
                    _ => type_node_display_name(type_node),
                };
                let mut result =
                    matches!(&value, MacroValue::Node(node) if node_matches_type_name(node, &name));
                if let MacroValue::SemanticObject(object) = &value {
                    result = semantic_matches_type_name(object, &name);
                }
                if name == "Type" {
                    result = matches!(value, MacroValue::SemanticObject(_));
                }
                if matches!(&value, MacroValue::Node(_)) && is_ast_type_name(&name) {
                    result = result
                        || node_matches_type_name(
                            match &value {
                                MacroValue::Node(n) => n,
                                _ => unreachable!(),
                            },
                            &name,
                        );
                }
                if name == "Node" {
                    result = matches!(value, MacroValue::Node(_) | MacroValue::SourceFile(_));
                }
                if name == "Expression" {
                    result = matches!(
                        &value,
                        MacroValue::Node(MacroNode::Expression(_))
                            | MacroValue::Node(MacroNode::Identifier(_))
                    );
                }
                if let MacroValue::Instance(instance) = &value {
                    result = result || instance.borrow().class.is_same_or_derived_from_name(&name);
                }
                Ok(MacroValue::Boolean(result))
            }
            ExpressionKind::As {
                expression: inner,
                type_node,
            } => {
                let value = self.evaluate_expression(inner)?;
                crate::evaluation::checked_cast(
                    value,
                    type_node,
                    &self.world.modules[self.module].types,
                    |name| self.type_parameters.contains(name),
                )
                .map_err(|message| MacroError::new(expression.span, "macro-execution", message))
            }
            ExpressionKind::Template(template) => {
                let mut value = Utf16String::default();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    push_cooked_utf16_quasi(&mut value, &quasi.raw);
                    if let Some(expression) = template.expressions.get(index) {
                        value.push_string(&macro_value_to_string(
                            &self.evaluate_expression(expression)?,
                            expression.span,
                        )?);
                    }
                }
                Ok(MacroValue::from_utf16_string(value))
            }
            ExpressionKind::Annotation(annotation) => {
                self.evaluate_diagnostic_annotation(annotation)
            }
            ExpressionKind::Match(match_expression) => self
                .evaluate_match(expression.span, match_expression)?
                .ok_or_else(|| {
                    MacroError::new(
                        expression.span,
                        "macro-execution",
                        "macro match arm must produce a value",
                    )
                }),
            ExpressionKind::Quote(quote) => self.evaluate_quote(quote),
            ExpressionKind::New {
                callee,
                arguments,
                trailing_closure,
                ..
            } => {
                let inner_callee = crate::compile_time::strip_parenthesized(callee);
                if let ExpressionKind::Identifier(identifier) = &inner_callee.kind {
                    if identifier.name == "Error" {
                        let values = self.evaluate_arguments(arguments)?;
                        return self.construct_error(expression.span, values);
                    }
                    if identifier.name == "RegExp" {
                        let values = self.evaluate_arguments(arguments)?;
                        return self.construct_regexp(expression.span, values);
                    }
                    if identifier.name == "MacroModuleError" {
                        let message = match arguments.first() {
                            Some(CallArgument::Expression(expression)) => {
                                let value = self.evaluate_expression(expression)?;
                                macro_value_to_string(&value, expression.span)?
                                    .to_utf8()
                                    .unwrap_or_default()
                            }
                            _ => String::new(),
                        };
                        return Ok(MacroValue::Opaque(format!("Error:{message}")));
                    }
                }
                let values =
                    self.evaluate_call_arguments(arguments, trailing_closure.as_deref())?;
                let value = self.evaluate_expression(callee)?;
                match value {
                    MacroValue::Class(class) => {
                        self.instantiate_class(class, values, expression.span)
                    }
                    MacroValue::Opaque(text) => {
                        if let Some(class) = text
                            .strip_prefix("stdclass:")
                            .and_then(std_collection_class)
                        {
                            self.construct_collection(expression.span, class, values)
                        } else if text == "stdclass:Promise" {
                            self.construct_promise(expression.span, values)
                        } else if text == "stdclass:AbortController" {
                            Ok(super::async_std::construct_abort_controller())
                        } else {
                            Err(MacroError::new(
                                expression.span,
                                "macro-execution",
                                format!(
                                    "{} is not constructible in a macro",
                                    MacroValue::Opaque(text).type_description()
                                ),
                            ))
                        }
                    }
                    other => Err(MacroError::new(
                        expression.span,
                        "macro-execution",
                        format!(
                            "{} is not constructible in a macro",
                            other.type_description()
                        ),
                    )),
                }
            }
            _ => Err(MacroError::new(
                expression.span,
                "macro-unsupported",
                format!(
                    "{} is not supported in the synchronous macro interpreter",
                    expression_kind_name(&expression.kind)
                ),
            )),
        }
    }

    pub(in crate::macros) fn evaluate_diagnostic_annotation(
        &mut self,
        annotation: &Annotation,
    ) -> MacroResult<MacroValue> {
        let name = annotation
            .name
            .segments
            .last()
            .map(|segment| segment.name.as_str())
            .unwrap_or_default();
        if name != "Diagnostic" {
            return Err(MacroError::new(
                annotation.span,
                "macro-argument-type",
                format!("nested annotation `{name}` cannot be used as a Diagnostic macro value"),
            ));
        }
        if annotation.arguments.is_empty() {
            return Err(MacroError::new(
                annotation.span,
                "macro-diagnostic",
                "`@Diagnostic` requires a String message and accepts an optional String code",
            ));
        }
        if annotation.arguments.len() > 2 {
            return Err(MacroError::new(
                annotation.span,
                "macro-diagnostic",
                "`@Diagnostic` accepts at most a message and a code",
            ));
        }
        let mut values = Vec::new();
        for argument in &annotation.arguments {
            let value = match argument {
                AnnotationArgument::Expression(expression) => {
                    self.evaluate_expression(expression)?
                }
                AnnotationArgument::Type(type_node) => {
                    return Err(MacroError::new(
                        type_node.span,
                        "macro-diagnostic",
                        "`@Diagnostic` message and code must be String values",
                    ));
                }
                AnnotationArgument::Spread(spread) => {
                    return Err(MacroError::new(
                        spread.span,
                        "macro-diagnostic",
                        "`@Diagnostic` does not accept spread arguments",
                    ));
                }
            };
            values.push(value);
        }
        let message = values[0]
            .string_units()
            .map(Iterator::collect)
            .ok_or_else(|| {
                MacroError::new(
                    annotation.span,
                    "macro-diagnostic",
                    format!(
                        "`@Diagnostic` message must be a String, got {}",
                        values[0].type_description()
                    ),
                )
            })?;
        let code = values
            .get(1)
            .map(|value| {
                value.string_units().map(Iterator::collect).ok_or_else(|| {
                    MacroError::new(
                        annotation.span,
                        "macro-diagnostic",
                        format!(
                            "`@Diagnostic` code must be a String, got {}",
                            value.type_description()
                        ),
                    )
                })
            })
            .transpose()?;
        Ok(MacroValue::Diagnostic(std::rc::Rc::new(
            std::cell::RefCell::new(MacroDiagnostic {
                message,
                code,
                severity: 1,
                node: None,
            }),
        )))
    }

    pub(in crate::macros) fn resolve_expression_binding(
        &self,
        expression: &Expression,
    ) -> Option<ImportBinding> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => {
                let name = &identifier.name;
                if let Some(origin) = identifier.quote_origin.as_deref() {
                    if origin.module == QuoteModule::Prelude {
                        return prelude_binding(name);
                    }
                    let index = self
                        .world
                        .quote_definition_module(origin, self.invocation_module)?;
                    let module = &self.world.modules[index];
                    return local_declaration_binding(index, module, name)
                        .or_else(|| module.imports.get(name).copied())
                        .or_else(|| prelude_binding(name));
                }
                if let Some(value) = self.lookup(name) {
                    return match value {
                        Some(MacroValue::PreludeClass(name)) => {
                            Some(ImportBinding::PreludeClass(name))
                        }
                        _ => None,
                    };
                }
                let module = &self.world.modules[self.module];
                local_declaration_binding(self.module, module, name)
                    .or_else(|| module.imports.get(name).copied())
                    .or_else(|| prelude_binding(name))
            }
            ExpressionKind::Parenthesized(inner) => self.resolve_expression_binding(inner),
            ExpressionKind::Member {
                object, property, ..
            } => self.resolve_namespace_member(object, &property.name),
            ExpressionKind::Index { object, index, .. } => {
                let ExpressionKind::StringLiteral(property) = &index.kind else {
                    return None;
                };
                self.resolve_namespace_member(object, &property.value)
            }
            _ => None,
        }
    }

    pub(in crate::macros) fn resolve_namespace_member(
        &self,
        object: &Expression,
        name: &str,
    ) -> Option<ImportBinding> {
        match self.resolve_expression_binding(object)? {
            ImportBinding::Namespace(target) => {
                self.world.modules[target].exports.get(name).copied()
            }
            ImportBinding::StdNamespace(source) => standard_export_binding(source, name),
            ImportBinding::Builtin(BuiltinFunction::AstFactory(node)) if name == "create" => {
                Some(ImportBinding::AstFactoryMethod(node))
            }
            _ => None,
        }
    }
}
