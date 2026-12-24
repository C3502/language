//! Resolver call-checking submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn signature_compatibility(
        &mut self,
        signature: &FunctionSignature,
        arguments: &[CallArgument],
        trailing_closure: Option<&ArrowFunctionExpression>,
    ) -> SignatureCompatibility {
        let mut unknown = false;
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            let Some(expanded) = self.expanded_argument_types(arguments) else {
                return SignatureCompatibility::Unknown;
            };
            for (index, actual) in expanded.iter().copied().enumerate() {
                let Some(parameter) = signature.parameters.get(index).or_else(|| {
                    signature
                        .parameters
                        .last()
                        .filter(|parameter| parameter.is_rest)
                }) else {
                    return SignatureCompatibility::Mismatch(index);
                };
                match self.signature_parameter_accepts_static_type(parameter, actual) {
                    Some(true) => {}
                    Some(false) => return SignatureCompatibility::Mismatch(index),
                    None => unknown = true,
                }
            }
            if let Some(arrow) = trailing_closure {
                let index = expanded.len();
                let Some(parameter) = signature.parameters.get(index).or_else(|| {
                    signature
                        .parameters
                        .last()
                        .filter(|parameter| parameter.is_rest)
                }) else {
                    return SignatureCompatibility::Mismatch(index);
                };
                let Some(function_type) = parameter
                    .type_node
                    .as_ref()
                    .and_then(function_type_signature)
                else {
                    return SignatureCompatibility::Unknown;
                };
                match self.arrow_signature_compatibility(arrow, function_type) {
                    Some(true) => {}
                    Some(false) => return SignatureCompatibility::Mismatch(index),
                    None => unknown = true,
                }
            }
            return if unknown {
                SignatureCompatibility::Unknown
            } else {
                SignatureCompatibility::Accepted
            };
        }
        for (index, argument) in arguments.iter().enumerate() {
            let CallArgument::Expression(expression) = argument else {
                return SignatureCompatibility::Unknown;
            };
            let Some(parameter) = signature.parameters.get(index) else {
                if signature
                    .parameters
                    .last()
                    .is_some_and(|parameter| parameter.is_rest)
                {
                    unknown = true;
                    continue;
                }
                return SignatureCompatibility::Mismatch(index);
            };
            if parameter.is_rest {
                unknown = true;
                continue;
            }
            if let ExpressionKind::Arrow(arrow) = &expression.kind {
                let Some(function_type) = parameter
                    .type_node
                    .as_ref()
                    .and_then(function_type_signature)
                else {
                    unknown = true;
                    continue;
                };
                match self.arrow_signature_compatibility(arrow, function_type) {
                    Some(true) => {}
                    Some(false) => return SignatureCompatibility::Mismatch(index),
                    None => unknown = true,
                }
                continue;
            }
            let Some(static_type) = self.static_type_for_expression(expression) else {
                unknown = true;
                continue;
            };
            let Some(static_type) = self.provided_argument_type(static_type, parameter.optional)
            else {
                continue;
            };
            let compatibility = if let Some(type_node) = &parameter.type_node {
                self.static_type_for_annotation(type_node).map(|expected| {
                    self.call_types_compatible(expected, static_type)
                        || self.static_array_literal_accepts_type(expected, expression)
                })
            } else {
                self.parameter_accepts_static_type(
                    &parameter.type_kind,
                    self.types
                        .get(static_type)
                        .expect("interned static type must exist"),
                )
            };
            match compatibility {
                Some(true) => {}
                Some(false) => return SignatureCompatibility::Mismatch(index),
                None => unknown = true,
            }
        }
        if let Some(arrow) = trailing_closure {
            let index = arguments.len();
            let Some(parameter) = signature.parameters.get(index) else {
                return SignatureCompatibility::Mismatch(index);
            };
            if parameter.is_rest {
                return SignatureCompatibility::Unknown;
            }
            let Some(function_type) = parameter
                .type_node
                .as_ref()
                .and_then(function_type_signature)
            else {
                return SignatureCompatibility::Unknown;
            };
            match self.arrow_signature_compatibility(arrow, function_type) {
                Some(true) => {}
                Some(false) => return SignatureCompatibility::Mismatch(index),
                None => unknown = true,
            }
        }
        if unknown {
            SignatureCompatibility::Unknown
        } else {
            SignatureCompatibility::Accepted
        }
    }

    pub(in crate::resolve) fn signature_more_specific_for_arguments(
        &mut self,
        candidate: &FunctionSignature,
        other: &FunctionSignature,
    ) -> bool {
        let mut specificity = |signature: &FunctionSignature| {
            OverloadSpecificity::new(
                signature.type_parameters.len(),
                signature.parameters.iter().map(|parameter| {
                    let ty = parameter
                        .type_node
                        .as_ref()
                        .and_then(|node| {
                            let node = if parameter.is_rest {
                                rest_element_type_node(node).unwrap_or(node)
                            } else {
                                node
                            };
                            self.static_type_for_annotation(node)
                        })
                        .map(|ty| self.call_parameter_domain(ty, parameter.optional));
                    (ty, parameter.optional, parameter.is_rest)
                }),
            )
        };
        let candidate = specificity(candidate);
        let other = specificity(other);
        self.overload_more_specific(&candidate, &other)
    }

    pub(in crate::resolve) fn signature_parameter_accepts_static_type(
        &mut self,
        parameter: &ParameterSignature,
        actual: usize,
    ) -> Option<bool> {
        let Some(actual) = self.provided_argument_type(actual, parameter.optional) else {
            return Some(true);
        };
        if parameter.is_rest {
            if let Some(type_node) = &parameter.type_node {
                let type_node = rest_element_type_node(type_node).unwrap_or(type_node);
                if let Some(expected) = self.static_type_for_annotation(type_node) {
                    return Some(self.call_types_compatible(expected, actual));
                }
            }
            let parameter = match &parameter.type_kind {
                ParameterTypeKind::Array(element) | ParameterTypeKind::ReadonlyArray(element) => {
                    element.as_ref()
                }
                parameter => parameter,
            };
            return self.parameter_accepts_static_type(parameter, self.types.get(actual)?);
        }
        if let Some(type_node) = &parameter.type_node {
            let expected = self.static_type_for_annotation(type_node)?;
            return Some(self.call_types_compatible(expected, actual));
        }
        self.parameter_accepts_static_type(&parameter.type_kind, self.types.get(actual)?)
    }

    pub(in crate::resolve) fn arrow_signature_compatibility(
        &mut self,
        arrow: &ArrowFunctionExpression,
        function_type: &TypeFunction,
    ) -> Option<bool> {
        if function_type.is_construct {
            return Some(false);
        }
        let expected_node = TypeNode {
            span: arrow.span,
            kind: TypeNodeKind::Function(function_type.clone()),
        };
        let expected = self.static_type_for_annotation(&expected_node)?;
        let actual = self
            .expression_static_types
            .get(&(arrow.span.start, arrow.span.end))
            .copied()
            .or_else(|| self.arrow_function_static_type(arrow, None))?;
        Some(self.contextual_function_compatible(expected, actual))
    }

    pub(in crate::resolve) fn parameter_accepts_static_type(
        &self,
        parameter: &ParameterTypeKind,
        argument: &StaticType,
    ) -> Option<bool> {
        match parameter {
            ParameterTypeKind::Any => None,
            ParameterTypeKind::Int => Some(matches!(
                argument,
                StaticType::Int | StaticType::Literal(StaticLiteral::Int(_))
            )),
            ParameterTypeKind::String => Some(matches!(
                argument,
                StaticType::String | StaticType::Literal(StaticLiteral::String(_))
            )),
            ParameterTypeKind::Boolean => Some(matches!(
                argument,
                StaticType::Boolean | StaticType::Literal(StaticLiteral::Boolean(_))
            )),
            ParameterTypeKind::Float => Some(matches!(
                argument,
                StaticType::Float | StaticType::Literal(StaticLiteral::Float(_))
            )),
            ParameterTypeKind::Symbol => Some(matches!(argument, StaticType::Symbol)),
            ParameterTypeKind::Array(element) => {
                let StaticType::Array(actual) = argument else {
                    return Some(false);
                };
                self.parameter_accepts_static_type(
                    element,
                    self.types.get(*actual).expect("interned array element"),
                )
            }
            ParameterTypeKind::ReadonlyArray(element) => {
                let (StaticType::Array(actual) | StaticType::ReadonlyArray(actual)) = argument
                else {
                    return Some(false);
                };
                self.parameter_accepts_static_type(
                    element,
                    self.types.get(*actual).expect("interned array element"),
                )
            }
            ParameterTypeKind::Intersection(members) => {
                let mut unknown = false;
                for member in members {
                    match self.parameter_accepts_static_type(member, argument) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => unknown = true,
                    }
                }
                if unknown {
                    None
                } else {
                    Some(true)
                }
            }
            ParameterTypeKind::Promise { value, error } => {
                let StaticType::Promise {
                    value: actual_value,
                    error: actual_error,
                } = argument
                else {
                    return Some(false);
                };
                let value_match = self.parameter_accepts_static_type(
                    value,
                    self.types
                        .get(*actual_value)
                        .expect("interned promise value"),
                )?;
                let error_match = self.parameter_accepts_static_type(
                    error,
                    self.types
                        .get(*actual_error)
                        .expect("interned promise error"),
                )?;
                Some(value_match && error_match)
            }
            ParameterTypeKind::Tuple(elements) => {
                let (StaticType::Tuple(actual) | StaticType::ReadonlyTuple(actual)) = argument
                else {
                    return Some(false);
                };
                if elements.len() != actual.len() {
                    return Some(false);
                }
                let mut unknown = false;
                for (expected, actual) in elements.iter().zip(actual) {
                    match self.parameter_accepts_static_type(
                        expected,
                        self.types.get(*actual).expect("interned tuple element"),
                    ) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => unknown = true,
                    }
                }
                if unknown {
                    None
                } else {
                    Some(true)
                }
            }
            ParameterTypeKind::Named(name) if name == "null" => {
                Some(matches!(argument, StaticType::Null))
            }
            ParameterTypeKind::Named(name) if name == "undefined" => {
                Some(matches!(argument, StaticType::Undefined))
            }
            ParameterTypeKind::Named(name) if self.enums.contains_key(name) => Some(matches!(
                argument,
                StaticType::Enum(actual) | StaticType::GenericEnum { name: actual, .. }
                    if actual == name
            )),
            ParameterTypeKind::Named(name) if self.interfaces.contains_key(name) => {
                Some(match argument {
                    StaticType::Interface(actual) => actual == name,
                    StaticType::Class(actual) => self.class_implements(actual, name),
                    StaticType::GenericClass { name: actual, .. } => {
                        self.class_implements(actual, name)
                    }
                    StaticType::Null | StaticType::Undefined => false,
                    _ => false,
                })
            }
            ParameterTypeKind::Named(name) if self.classes.contains_key(name) => {
                Some(match argument {
                    StaticType::Class(actual) => self.class_derives_from(actual, name),
                    StaticType::GenericClass { name: actual, .. } => {
                        self.class_derives_from(actual, name)
                    }
                    StaticType::Null | StaticType::Undefined => false,
                    _ => false,
                })
            }
            ParameterTypeKind::Named(_) => None,
        }
    }
}
