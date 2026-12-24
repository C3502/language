//! Macro evaluator: parameter binding and argument pattern binding.

use super::*;

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn annotation_node_expression(
        &self,
        expression: &Expression,
        array_param: bool,
    ) -> MacroValue {
        let node_expression = |expression: &Expression| {
            MacroValue::Node(MacroNode::Expression(Box::new(expression.clone())))
        };
        if array_param {
            if let ExpressionKind::ArrayLiteral(elements) = &expression.kind {
                let mut values = Vec::new();
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            values.push(node_expression(expression))
                        }
                        ArrayElement::Spread(spread) => {
                            values.push(node_expression(&spread.argument));
                        }
                        ArrayElement::Hole => values.push(MacroValue::Undefined),
                    }
                }
                return MacroValue::Array(values.into());
            }
        }
        node_expression(expression)
    }

    pub(in crate::macros) fn annotation_argument_values(
        &mut self,
        argument: &AnnotationArgument,
        node_syntax: bool,
        array_param: bool,
    ) -> MacroResult<Vec<MacroValue>> {
        match argument {
            AnnotationArgument::Expression(expression) if node_syntax => Ok(vec![
                self.annotation_node_expression(expression, array_param)
            ]),
            AnnotationArgument::Expression(expression) => {
                Ok(vec![self.evaluate_expression(expression)?])
            }
            AnnotationArgument::Type(type_node) => Ok(vec![MacroValue::Node(MacroNode::Type(
                Box::new(type_node.clone()),
            ))]),
            AnnotationArgument::Spread(spread) if node_syntax => {
                Ok(vec![self.annotation_node_expression(&spread.argument, true)])
            }
            AnnotationArgument::Spread(spread) => {
                match self.evaluate_expression(&spread.argument)? {
                    MacroValue::Array(values) => Ok(values.into_iter().collect()),
                    other => Err(MacroError::new(
                        spread.span,
                        "macro-argument-type",
                        format!(
                            "annotation spread arguments must be compile-time constant arrays, got {}",
                            other.type_description()
                        ),
                    )),
                }
            }
        }
    }

    pub(in crate::macros) fn bind_parameters(
        &mut self,
        parameters: &[Parameter],
        type_parameters: &[TypeParameter],
        values: Vec<MacroValue>,
        span: Span,
        from_macro_invocation: bool,
    ) -> MacroResult<()> {
        self.type_parameters
            .extend(type_parameters.iter().map(|p| p.name.name.clone()));
        let types =
            MacroParameterTypes::new(&self.world.modules[self.module].types, type_parameters);
        // All parameter names shadow outer bindings while their defaults run.
        let mut names = HashSet::new();
        for parameter in parameters {
            collect_binding_names(&parameter.pattern, &mut names);
        }
        self.scopes.push(
            names
                .into_iter()
                .map(|name| (name, MacroBinding::new(std::cell::RefCell::new(None))))
                .collect(),
        );

        let mut arguments = values.into_iter();
        for (index, parameter) in parameters.iter().enumerate() {
            let label = || {
                parameter.pattern.as_identifier().map_or_else(
                    || format!("#{}", index + 1),
                    |identifier| format!("`{}`", identifier.name),
                )
            };
            let value = if parameter.is_rest {
                MacroValue::Array(arguments.by_ref().collect())
            } else {
                let value = arguments.next();
                if value.is_none() && !parameter.optional && parameter.default_value.is_none() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("missing required macro argument {}", label()),
                    ));
                }
                self.binding_value(value, parameter.default_value.as_ref())?
            };
            if let Some(type_node) = &parameter.type_node {
                let optional_undefined =
                    parameter.optional && matches!(&value, MacroValue::Undefined);
                if !optional_undefined && !types.matches(&value, type_node) {
                    let expected = self.world.modules[self.module]
                        .types
                        .resolve(type_node)
                        .map_or_else(|| type_node_display_name(type_node), str::to_owned);
                    return Err(MacroError::new(
                        if from_macro_invocation {
                            span
                        } else {
                            parameter.span
                        },
                        "macro-argument-type",
                        format!(
                            "argument {} expects {expected}, got {}",
                            label(),
                            value.type_description()
                        ),
                    ));
                }
            }
            self.bind_parameter_pattern(&parameter.pattern, value)?;
        }
        if arguments.len() > 0 {
            return Err(MacroError::new(
                span,
                "macro-execution",
                format!("macro received {} extra argument(s)", arguments.len()),
            ));
        }
        Ok(())
    }

    pub(in crate::macros) fn binding_value(
        &mut self,
        value: Option<MacroValue>,
        default: Option<&Expression>,
    ) -> MacroResult<MacroValue> {
        match (value, default) {
            (Some(MacroValue::Undefined) | None, Some(default)) => {
                self.evaluate_expression(default)
            }
            (value, _) => Ok(value.unwrap_or(MacroValue::Undefined)),
        }
    }

    pub(in crate::macros) fn bind_parameter_pattern(
        &mut self,
        pattern: &BindingPattern,
        value: MacroValue,
    ) -> MacroResult<()> {
        match pattern {
            BindingPattern::Identifier(identifier) => self.bind(identifier.name.clone(), value),
            BindingPattern::Array(array) => {
                let MacroValue::Array(values) = value else {
                    return Err(MacroError::new(
                        array.span,
                        "macro-argument-type",
                        format!(
                            "array binding requires an array, got {}",
                            value.type_description()
                        ),
                    ));
                };
                let mut values = values.into_iter();
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Hole(_) => {
                            values.next();
                        }
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            let value =
                                self.binding_value(values.next(), default_value.as_ref())?;
                            self.bind_parameter_pattern(pattern, value)?;
                        }
                        ArrayBindingElement::Rest(rest) => {
                            return self.bind_parameter_pattern(
                                &rest.pattern,
                                MacroValue::Array(values.collect()),
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
