//! Macro evaluator: call dispatch, AST factories and prelude conversions.

use super::collections::{std_collection_class, CollectionArgs};
use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn evaluate_arguments(
        &mut self,
        arguments: &[CallArgument],
    ) -> MacroResult<Vec<MacroValue>> {
        let mut values = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expression) => {
                    values.push(self.evaluate_expression(expression)?);
                }
                CallArgument::Spread(spread) => {
                    let value = self.evaluate_expression(&spread.argument)?;
                    values.extend(self.iterable_values(&value, spread.span)?);
                }
            }
        }
        Ok(values)
    }

    pub(in crate::macros) fn evaluate_call_arguments(
        &mut self,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> MacroResult<Vec<MacroValue>> {
        let mut values = self.evaluate_arguments(arguments)?;
        if let Some(arrow) = trailing_closure {
            let closure =
                self.closure_from_arrow(arrow, self.this_value.clone(), self.super_value.clone());
            values.push(MacroValue::Closure(closure));
        }
        Ok(values)
    }

    fn call_target_from_value(&self, value: MacroValue) -> CallTarget<'static> {
        match value {
            MacroValue::PreludeClass(name) => {
                CallTarget::Binding(ImportBinding::PreludeClass(name))
            }
            MacroValue::Closure(closure) => CallTarget::Closure(closure),
            MacroValue::Opaque(text) => {
                if let Some(builtin) = BuiltinFunction::from_opaque_name(&text) {
                    CallTarget::Binding(ImportBinding::Builtin(builtin))
                } else if let Some(factory) = text
                    .strip_prefix("astfactorymethod:")
                    .and_then(ast_factory_name)
                {
                    CallTarget::Binding(ImportBinding::AstFactoryMethod(factory))
                } else if let Some(factory) =
                    text.strip_prefix("astfactory:").and_then(ast_factory_name)
                {
                    CallTarget::Binding(ImportBinding::Builtin(BuiltinFunction::AstFactory(
                        factory,
                    )))
                } else if let Some((class, name)) = text
                    .strip_prefix("prelude-static:")
                    .and_then(|rest| rest.split_once('.'))
                {
                    CallTarget::PreludeStatic(class.to_owned(), Cow::Owned(name.to_owned()))
                } else if let Some((class, name)) = text
                    .strip_prefix("stdstatic:")
                    .and_then(|rest| rest.split_once('.'))
                {
                    if let Some(class) = std_collection_class(class) {
                        CallTarget::StdStatic(class, Cow::Owned(name.to_owned()))
                    } else {
                        CallTarget::NotCallable(MacroValue::Opaque(text))
                    }
                } else if let Some((class, name)) = text
                    .strip_prefix("stdmethod:")
                    .and_then(|rest| rest.split_once('.'))
                {
                    CallTarget::ValueMethod(
                        MacroValue::Opaque(format!("stdclass:{class}")),
                        Cow::Owned(name.to_owned()),
                    )
                } else if let Some(name) = text.strip_prefix("stdmath:") {
                    super::math::function_name(name)
                        .map(CallTarget::StdFunction)
                        .unwrap_or_else(|| CallTarget::NotCallable(MacroValue::Opaque(text)))
                } else {
                    CallTarget::NotCallable(MacroValue::Opaque(text))
                }
            }
            other => CallTarget::NotCallable(other),
        }
    }

    fn resolve_member_call_target(
        &mut self,
        receiver: MacroValue,
        name: Cow<'_, str>,
        member_span: Span,
    ) -> MacroResult<CallTarget<'static>> {
        Ok(match receiver {
            MacroValue::Context => CallTarget::ContextMethod(Cow::Owned(name.into_owned())),
            MacroValue::SourceFile(module) => {
                CallTarget::SourceFileMethod(module, Cow::Owned(name.into_owned()))
            }
            MacroValue::TypeChecker(module) => {
                CallTarget::TypeCheckerMethod(module, Cow::Owned(name.into_owned()))
            }
            MacroValue::Node(node) => CallTarget::NodeMethod(node, Cow::Owned(name.into_owned())),
            MacroValue::SemanticObject(value) => CallTarget::SemanticMethod(
                MacroValue::SemanticObject(value),
                Cow::Owned(name.into_owned()),
            ),
            MacroValue::Diagnostic(diagnostic) => {
                CallTarget::DiagnosticMethod(diagnostic, Cow::Owned(name.into_owned()))
            }
            MacroValue::Array(values) => {
                CallTarget::ArrayMethod(values, Cow::Owned(name.into_owned()))
            }
            MacroValue::PreludeClass(class) => {
                CallTarget::PreludeStatic(class.to_owned(), Cow::Owned(name.into_owned()))
            }
            receiver @ (MacroValue::Float(_)
            | MacroValue::Int(_)
            | MacroValue::UInt(_)
            | MacroValue::String(_)
            | MacroValue::UnpairedString(_)
            | MacroValue::Boolean(_)) => {
                CallTarget::PrimitiveMethod(receiver, Cow::Owned(name.into_owned()))
            }
            receiver @ MacroValue::Opaque(_) => {
                let text = match &receiver {
                    MacroValue::Opaque(text) => text.clone(),
                    _ => unreachable!(),
                };
                if text == "super" {
                    CallTarget::SuperMethod(Cow::Owned(name.into_owned()))
                } else if let Some(class) = text
                    .strip_prefix("stdclass:")
                    .and_then(std_collection_class)
                {
                    CallTarget::StdStatic(class, Cow::Owned(name.into_owned()))
                } else if text.starts_with("namespace:")
                    || text.starts_with("builtin-ns:")
                    || text.starts_with("stdns:")
                {
                    let resolved =
                        self.read_member(member_span, receiver.clone(), name.as_ref())?;
                    match resolved {
                        MacroValue::Closure(closure) => CallTarget::Closure(closure),
                        MacroValue::PreludeClass(class) => CallTarget::PreludeStatic(
                            class.to_owned(),
                            Cow::Owned(name.into_owned()),
                        ),
                        MacroValue::Opaque(resolved_text) => {
                            if let Some(builtin) = BuiltinFunction::from_opaque_name(&resolved_text)
                            {
                                CallTarget::Binding(ImportBinding::Builtin(builtin))
                            } else if let Some(factory) = resolved_text
                                .strip_prefix("astfactorymethod:")
                                .and_then(ast_factory_name)
                            {
                                CallTarget::Binding(ImportBinding::AstFactoryMethod(factory))
                            } else if let Some(factory) = resolved_text
                                .strip_prefix("astfactory:")
                                .and_then(ast_factory_name)
                            {
                                CallTarget::Binding(ImportBinding::Builtin(
                                    BuiltinFunction::AstFactory(factory),
                                ))
                            } else if let Some((class, method)) = resolved_text
                                .strip_prefix("prelude-static:")
                                .and_then(|rest| rest.split_once('.'))
                            {
                                CallTarget::PreludeStatic(
                                    class.to_owned(),
                                    Cow::Owned(method.to_owned()),
                                )
                            } else if let Some((class, method)) = resolved_text
                                .strip_prefix("stdstatic:")
                                .and_then(|rest| rest.split_once('.'))
                            {
                                std_collection_class(class)
                                    .map(|class| {
                                        CallTarget::StdStatic(class, Cow::Owned(method.to_owned()))
                                    })
                                    .unwrap_or_else(|| {
                                        CallTarget::ValueMethod(
                                            MacroValue::Opaque(resolved_text),
                                            Cow::Owned(name.into_owned()),
                                        )
                                    })
                            } else if let Some(function) = resolved_text.strip_prefix("stdmath:") {
                                super::math::function_name(function)
                                    .map(CallTarget::StdFunction)
                                    .unwrap_or_else(|| {
                                        CallTarget::ValueMethod(
                                            MacroValue::Opaque(resolved_text),
                                            Cow::Owned(name.into_owned()),
                                        )
                                    })
                            } else {
                                CallTarget::ValueMethod(
                                    MacroValue::Opaque(resolved_text),
                                    Cow::Owned(name.into_owned()),
                                )
                            }
                        }
                        other => CallTarget::ValueMethod(other, Cow::Owned(name.into_owned())),
                    }
                } else {
                    CallTarget::ValueMethod(receiver, Cow::Owned(name.into_owned()))
                }
            }
            receiver => CallTarget::ValueMethod(receiver, Cow::Owned(name.into_owned())),
        })
    }

    pub(in crate::macros) fn evaluate_call<'e>(
        &mut self,
        span: Span,
        callee: &'e Expression,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
        optional: bool,
    ) -> MacroResult<ChainResult<'e>> {
        let inner_callee = crate::compile_time::strip_parenthesized(callee);
        let target = if matches!(inner_callee.kind, ExpressionKind::Super) {
            CallTarget::SuperConstructor
        } else if let Some(binding) = self.resolve_expression_binding(callee) {
            CallTarget::Binding(binding)
        } else {
            match self.evaluate_chain(callee)? {
                ChainResult::ShortCircuit => return Ok(ChainResult::ShortCircuit),
                ChainResult::Member(receiver, name, member_span) => {
                    self.resolve_member_call_target(receiver, name, member_span)?
                }
                result => {
                    let value = self.chain_value(result)?;
                    if matches!(value, MacroValue::Null | MacroValue::Undefined) && optional {
                        return Ok(ChainResult::ShortCircuit);
                    }
                    self.call_target_from_value(value)
                }
            }
        };

        let mut raw_arguments = arguments.to_vec();
        if let Some(arrow) = trailing_closure {
            raw_arguments.push(CallArgument::Expression(Expression {
                span: arrow.span,
                kind: ExpressionKind::Arrow(Box::new(arrow.clone())),
            }));
        }
        match &target {
            CallTarget::ArrayMethod(values, name) => {
                return self
                    .call_collection_method(
                        span,
                        MacroValue::Array(values.clone()),
                        name,
                        &CollectionArgs::Ast(&raw_arguments),
                    )
                    .map(ChainResult::Value);
            }
            CallTarget::ValueMethod(
                receiver @ (MacroValue::Map(_) | MacroValue::Set(_) | MacroValue::Iterator(_)),
                name,
            ) => {
                return self
                    .call_collection_method(
                        span,
                        receiver.clone(),
                        name,
                        &CollectionArgs::Ast(&raw_arguments),
                    )
                    .map(ChainResult::Value);
            }
            CallTarget::StdStatic(class, name) => {
                return self
                    .call_collection_static(span, class, name, &CollectionArgs::Ast(&raw_arguments))
                    .map(ChainResult::Value);
            }
            _ => {}
        }
        let arguments = self.evaluate_call_arguments(arguments, trailing_closure)?;
        match target {
            CallTarget::Binding(ImportBinding::Builtin(builtin)) => {
                self.call_builtin(span, builtin, arguments)
            }
            CallTarget::Binding(ImportBinding::AstFactoryMethod(node)) => {
                self.call_ast_factory(span, node, arguments)
            }
            CallTarget::Binding(ImportBinding::StdEnum(name)) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("enum `{name}` is not callable"),
            )),
            CallTarget::Binding(ImportBinding::StdFunction(name)) => {
                self.call_math_function(span, name, arguments)
            }
            CallTarget::Binding(ImportBinding::StdClass(class)) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("standard collection class `{class}` must be constructed with `new`"),
            )),
            CallTarget::Binding(ImportBinding::PreludeClass(name)) => {
                self.call_prelude_conversion(span, name, arguments)
            }
            CallTarget::Binding(ImportBinding::Function(reference)) => {
                let function = &self.world.modules[reference.module].functions[reference.name];
                self.call_user_function(reference.module, function, arguments, span)
            }
            CallTarget::Binding(ImportBinding::Class(_)) => Err(MacroError::new(
                span,
                "macro-execution",
                "classes must be constructed with `new`",
            )),
            CallTarget::Binding(ImportBinding::Enum(_)) => Err(MacroError::new(
                span,
                "macro-execution",
                "enums are not callable; access a member instead",
            )),
            CallTarget::Binding(ImportBinding::BuiltinNamespace(name)) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("namespace `{name}` is not callable"),
            )),
            CallTarget::Binding(
                ImportBinding::Namespace(_)
                | ImportBinding::StdNamespace(_)
                | ImportBinding::Unknown,
            ) => Err(MacroError::new(
                span,
                "macro-execution",
                "macro calls must target a callable macro value",
            )),
            CallTarget::Binding(ImportBinding::Macro(_)) => Err(MacroError::new(
                span,
                "macro-unsupported",
                "macros are invoked with `@Name`, not as ordinary functions",
            )),
            CallTarget::ContextMethod(name) => self.call_context_method(span, &name, arguments),
            CallTarget::SourceFileMethod(module, name) => {
                self.call_source_file_method(span, module, &name, arguments)
            }
            CallTarget::TypeCheckerMethod(module, name) => {
                self.call_type_checker_method(span, module, &name, arguments)
            }
            CallTarget::NodeMethod(node, name) => {
                let method = name.to_string();
                let value = self.call_node_method(span, node, &method, arguments)?;
                if method.starts_with("set") {
                    if let ExpressionKind::Member { object, .. } = &callee.kind {
                        if let Ok(place) = self.resolve_place(object) {
                            self.write_place(place, value.clone(), span)?;
                        }
                    }
                }
                Ok(value)
            }
            CallTarget::SemanticMethod(value, name) => {
                self.call_semantic_method(span, value, &name, arguments)
            }
            CallTarget::DiagnosticMethod(diagnostic, name) => {
                self.call_diagnostic_method(span, diagnostic, &name, arguments)
            }
            CallTarget::ArrayMethod(_, _) => Err(MacroError::new(
                span,
                "macro-execution",
                "array method call could not be resolved",
            )),
            CallTarget::StdStatic(class, name) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("`{class}.{name}` call could not be resolved"),
            )),
            CallTarget::StdFunction(name) => self.call_math_function(span, name, arguments),
            CallTarget::PrimitiveMethod(receiver, name) => {
                self.call_primitive_method(span, receiver, &name, &arguments)
            }
            CallTarget::PreludeStatic(class, name) => {
                self.call_prelude_static(span, &class, &name, arguments)
            }
            CallTarget::ValueMethod(receiver, name) => {
                self.call_value_method(span, receiver, &name, arguments)
            }
            CallTarget::Closure(closure) => self.invoke_closure(&closure, arguments, span),
            CallTarget::SuperConstructor => self.call_super_constructor(span, arguments),
            CallTarget::SuperMethod(name) => self.call_super_method(span, &name, arguments),
            CallTarget::NotCallable(value) => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "macro calls must target a callable macro value, got {}",
                    value.type_description()
                ),
            )),
        }
        .map(ChainResult::Value)
    }

    pub(in crate::macros) fn call_builtin(
        &mut self,
        span: Span,
        builtin: BuiltinFunction,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match builtin {
            BuiltinFunction::AstFactory(node) => self.call_ast_factory(span, node, arguments),
            BuiltinFunction::UseMacroContext => {
                if arguments.is_empty() {
                    Ok(MacroValue::Context)
                } else {
                    Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`useMacroContext` does not accept arguments",
                    ))
                }
            }
            BuiltinFunction::ConsoleInfo
            | BuiltinFunction::ConsoleWarn
            | BuiltinFunction::ConsoleError => {
                // The language server speaks JSON-RPC over stdout, so macro
                // console output must never touch stdout.
                let message = match arguments.first() {
                    Some(value) => macro_value_to_utf8_lossy(value, span)?,
                    None => String::new(),
                };
                eprintln!("{message}");
                Ok(MacroValue::Void)
            }
            BuiltinFunction::ProcessGetCurrentProcess => {
                if arguments.is_empty() {
                    Ok(MacroValue::Process)
                } else {
                    Err(MacroError::new(
                        span,
                        "macro-execution",
                        "`Process.getCurrentProcess` does not accept arguments",
                    ))
                }
            }
        }
    }

    pub(in crate::macros) fn call_ast_factory(
        &mut self,
        span: Span,
        node: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        if node == "Diagnostic" {
            let message = arguments
                .first()
                .and_then(|value| value.string_units())
                .map(|units| units.collect())
                .ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        "Diagnostic.create requires a String message",
                    )
                })?;
            let severity = arguments.get(1).map(enum_variant_number).unwrap_or(1);
            let code = match arguments.get(2) {
                None | Some(MacroValue::Undefined) => None,
                Some(value) => Some(
                    value
                        .string_units()
                        .map(|units| units.collect())
                        .ok_or_else(|| {
                            MacroError::new(
                                span,
                                "macro-argument-type",
                                "Diagnostic.create code must be a String",
                            )
                        })?,
                ),
            };
            let diagnostic_node = arguments.get(3).cloned().and_then(|value| match value {
                MacroValue::Node(node) => Some(node),
                _ => None,
            });
            return Ok(MacroValue::Diagnostic(std::rc::Rc::new(
                std::cell::RefCell::new(MacroDiagnostic {
                    message,
                    code,
                    severity,
                    node: diagnostic_node,
                }),
            )));
        }
        if node == "InferType" {
            let Some(MacroValue::Node(MacroNode::Identifier(name))) = arguments.first() else {
                return Err(MacroError::new(
                    span,
                    "macro-argument-type",
                    "InferType.create requires an identifier argument",
                ));
            };
            let constraint = match arguments.get(1) {
                Some(MacroValue::Node(MacroNode::Type(type_node))) => {
                    Some(Box::new((**type_node).clone()))
                }
                _ => None,
            };
            return Ok(MacroValue::Node(MacroNode::Type(Box::new(TypeNode {
                span,
                kind: TypeNodeKind::Infer {
                    name: name.clone(),
                    constraint,
                },
            }))));
        }
        if node == "Identifier" {
            let Some(value) = arguments.first() else {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "Identifier.create requires a name argument",
                ));
            };
            let mut identifier = identifier_from_value(value, span)?;
            if arguments.get(1).is_some_and(truthy) {
                identifier.name = format!(
                    "{}__hygiene{}",
                    identifier.name,
                    self.state.next_hygiene_id()
                );
            }
            return Ok(MacroValue::Node(MacroNode::Identifier(identifier)));
        }
        let source = synthesize_ast_factory_source(node, &arguments, span)?;
        let category = ast_factory_category(node);
        let parsed = crate::ast_parse_api::parse_ast_node(&source, category, span, |diagnostic| {
            if !self.state.diagnostics.contains(&diagnostic) {
                self.state.diagnostics.push(diagnostic);
            }
        });
        parsed.map(MacroValue::Node).ok_or_else(|| {
            MacroError::new(
                span,
                "macro-execution",
                format!("`{node}.create` could not build a node from `{source}`"),
            )
        })
    }

    pub(in crate::macros) fn call_prelude_conversion(
        &self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "String" => Ok(MacroValue::from_utf16_string(
                arguments
                    .first()
                    .map(|value| macro_value_to_string(value, span))
                    .transpose()?
                    .unwrap_or_default(),
            )),
            "Int" => {
                let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let number = match value {
                    MacroValue::Int(value) => value,
                    MacroValue::UInt(value) => i64::try_from(value).map_err(|_| {
                        MacroError::new(span, "macro-execution", "`Int` conversion overflowed")
                    })?,
                    MacroValue::Float(value) if value.is_finite() && value.fract() == 0.0 => {
                        value.to_i64().ok_or_else(|| {
                            MacroError::new(span, "macro-execution", "`Int` conversion overflowed")
                        })?
                    }
                    MacroValue::String(value) => value.parse::<i64>().map_err(|_| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            format!("`Int({value:?})` is not a valid macro integer"),
                        )
                    })?,
                    MacroValue::Boolean(value) => {
                        if value {
                            1
                        } else {
                            0
                        }
                    }
                    _ => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "`Int` cannot convert this macro value",
                        ));
                    }
                };
                Ok(MacroValue::Int(number))
            }
            "Float" => {
                let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
                let number = match value {
                    MacroValue::Float(value) => value,
                    MacroValue::Int(value) => value as f64,
                    MacroValue::UInt(value) => value as f64,
                    MacroValue::String(value) => value.parse::<f64>().map_err(|_| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            format!("`Float({value:?})` is not a valid macro float"),
                        )
                    })?,
                    _ => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "`Float` cannot convert this macro value",
                        ));
                    }
                };
                Ok(MacroValue::Float(number))
            }
            "Boolean" => Ok(MacroValue::Boolean(arguments.first().is_some_and(truthy))),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "macro calls must target a callable macro value, got Prelude class `{name}`"
                ),
            )),
        }
    }
}
