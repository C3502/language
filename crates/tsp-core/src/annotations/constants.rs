//! Annotations: constants.

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ConstantValue {
    Int(i64),
    Float(f64),
    String(String),
    UnpairedString(Utf16String),
    Boolean(bool),
    Null,
    Undefined,
    Array(EvalArray<ConstantValue>),
    Enum {
        name: String,
        member: String,
    },
    Annotation {
        name: String,
        arguments: Vec<ConstantValue>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Utf16String(Vec<u16>);

impl Utf16String {
    pub(crate) fn units(&self) -> &[u16] {
        &self.0
    }

    pub(crate) fn push_string(&mut self, value: &Self) {
        self.0.extend_from_slice(value.units());
    }

    pub(crate) fn push_str(&mut self, value: &str) {
        self.0.extend(value.encode_utf16());
    }

    pub(crate) fn to_utf8(&self) -> Result<String, std::string::FromUtf16Error> {
        String::from_utf16(self.units())
    }
}

impl From<&str> for Utf16String {
    fn from(value: &str) -> Self {
        value.encode_utf16().collect()
    }
}

impl From<String> for Utf16String {
    fn from(value: String) -> Self {
        value.as_str().into()
    }
}

impl FromIterator<u16> for Utf16String {
    fn from_iter<T: IntoIterator<Item = u16>>(units: T) -> Self {
        Self(units.into_iter().collect())
    }
}

impl crate::evaluation::CastValue for ConstantValue {
    fn array(&self) -> Option<&EvalArray<Self>> {
        self.as_array()
    }
    fn category(&self) -> &'static str {
        self.category()
    }
    fn matches_literal(&self, literal: &TypeLiteral) -> bool {
        constant_matches_literal(self, literal)
    }
    fn matches_named(&self, name: &str) -> Option<bool> {
        match name {
            "Object" => Some(matches!(self, Self::Array(_) | Self::Annotation { .. })),
            "Int" | "Float" | "String" | "Boolean" => Some(self.category() == name),
            _ => None,
        }
    }
}

impl ConstantValue {
    pub(crate) fn as_array(&self) -> Option<&EvalArray<Self>> {
        match self {
            Self::Array(array) => Some(array),
            _ => None,
        }
    }

    pub(crate) fn from_utf16_string(value: Utf16String) -> Self {
        match value.to_utf8() {
            Ok(text) => Self::String(text),
            Err(_) => Self::UnpairedString(value),
        }
    }

    pub(crate) fn string_units(&self) -> Option<impl Iterator<Item = u16> + Clone + '_> {
        let (text, units): (&str, &[u16]) = match self {
            Self::String(text) => (text, &[]),
            Self::UnpairedString(value) => ("", value.units()),
            _ => return None,
        };
        Some(text.encode_utf16().chain(units.iter().copied()))
    }

    pub(crate) fn is_string(&self) -> bool {
        matches!(self, Self::String(_) | Self::UnpairedString(_))
    }

    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::String(_) | Self::UnpairedString(_) => "String",
            Self::Boolean(_) => "Boolean",
            Self::Null => "null",
            Self::Undefined => "undefined",
            Self::Array(_) => "Array",
            Self::Enum { .. } => "constant enum",
            Self::Annotation { .. } => "nested annotation",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct EvaluatedConstant {
    pub(super) span: Span,
    pub(super) value: ConstantValue,
}

#[derive(Debug, Clone)]
pub(crate) struct ConstantEvaluationError {
    pub(crate) span: Span,
    pub(crate) message: String,
}

impl ConstantEvaluationError {
    pub(super) fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }

    pub(crate) fn new_with_code(
        span: Span,
        code: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self {
            span,
            message: format!("[{code}] {}", message.into()),
        }
    }
}

pub(crate) struct AnnotationValidation {
    pub metadata: ModuleAnnotations,
    pub diagnostics: Vec<Diagnostic>,
    pub semantics: AnnotationSemantics,
}

pub(crate) fn validate(source_file: &SourceFile) -> AnnotationValidation {
    let semantics = AnnotationSemantics::from_source(source_file, None);
    validate_with_semantics(source_file, &semantics)
}

pub(crate) fn validate_with_semantics(
    source_file: &SourceFile,
    semantics: &AnnotationSemantics,
) -> AnnotationValidation {
    validate_with_semantics_and_compile_time(source_file, semantics, None)
}

pub(crate) fn validate_with_semantics_and_compile_time(
    source_file: &SourceFile,
    semantics: &AnnotationSemantics,
    compile_time: Option<crate::compile_time::Context<'_>>,
) -> AnnotationValidation {
    let environment = TypeEnvironment::collect(&source_file.statements);
    let mut validator = AnnotationValidator {
        metadata: ModuleAnnotations::default(),
        semantics,
        environment: &environment,
        diagnostics: Vec::new(),
        constant_scopes: Vec::new(),
        evaluating_initializers: Vec::new(),
        compile_time,
    };
    validator.check_statements(&source_file.statements);
    AnnotationValidation {
        metadata: validator.metadata,
        diagnostics: validator.diagnostics,
        semantics: semantics.clone(),
    }
}

pub(crate) fn evaluate_module_initializer(
    statements: &[Statement],
    semantics: &AnnotationSemantics,
    context: crate::compile_time::Context<'_>,
    name: &str,
    initializer: &Expression,
    active: &[&Expression],
) -> Result<ConstantValue, ConstantEvaluationError> {
    let environment = TypeEnvironment::collect(statements);
    let mut validator = AnnotationValidator {
        metadata: ModuleAnnotations::default(),
        semantics,
        environment: &environment,
        diagnostics: Vec::new(),
        constant_scopes: vec![constant_scope_for_statements(statements)],
        evaluating_initializers: active.to_vec(),
        compile_time: Some(context),
    };
    validator.evaluate_constant_binding(name, initializer.span, 0, initializer)
}

/// Scalar module constants that can be linked without evaluating top-level
/// statements. References and mutable bindings remain opaque while folding.
pub(crate) fn link_time_scalar_constants(file: &SourceFile) -> HashSet<String> {
    let mut scope = constant_scope_for_statements(&file.statements);
    let mut initializers = Vec::new();
    for (name, binding) in &mut scope {
        if let ConstantBinding::Initializer(expr) = binding {
            initializers.push((expr.span.start, name.clone(), *expr));
            *binding = ConstantBinding::Runtime;
        }
    }
    initializers.sort_by_key(|(start, _, _)| *start);
    let semantics = AnnotationSemantics::from_source(file, None);
    let environment = TypeEnvironment::collect(&file.statements);
    let mut evaluator = AnnotationValidator {
        semantics: &semantics,
        environment: &environment,
        diagnostics: Vec::new(),
        constant_scopes: vec![scope],
        evaluating_initializers: Vec::new(),
        compile_time: None,
        metadata: Default::default(),
    };
    let mut constants = HashSet::new();
    for (_, name, expr) in initializers {
        if let Ok(value) = evaluator.evaluate_constant(expr) {
            if !matches!(
                value,
                ConstantValue::Array(_) | ConstantValue::Annotation { .. }
            ) {
                constants.insert(name.clone());
                evaluator.constant_scopes[0].insert(name, ConstantBinding::Value(value));
            }
        }
    }
    constants
}

pub(crate) fn conditional_macro_argument_diagnostics(
    annotation: &Annotation,
    builtin: BuiltinMacro,
    semantics: &AnnotationSemantics,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let name = builtin.display_name();
    if annotation.arguments.is_empty() {
        diagnostics.push(Diagnostic::error(
            annotation.span,
            format!("`@{name}` requires at least one target value"),
        ));
        return diagnostics;
    }

    let (std_enum, allowed) = match builtin {
        BuiltinMacro::Evaluation => (StdEnum::EvaluationTarget, &["CompileTime", "Runtime"][..]),
        BuiltinMacro::Platform => (
            StdEnum::PlatformTarget,
            &[
                "Windows",
                "MacOS",
                "Linux",
                "Android",
                "IOS",
                "HarmonyOS",
                "OpenHarmony",
                "FreeBSD",
            ][..],
        ),
        BuiltinMacro::Architecture => (
            StdEnum::ArchitectureTarget,
            &["X64", "ARM64", "X86", "ARM", "RISCV64", "WASM32", "WASM64"][..],
        ),
    };
    let enum_name = std_enum.display_name();

    for argument in &annotation.arguments {
        let expression = match argument {
            AnnotationArgument::Expression(expression) => expression,
            AnnotationArgument::Type(type_node) => {
                diagnostics.push(Diagnostic::error(
                    type_node.span,
                    format!("`@{name}` arguments must be `{enum_name}` enum values"),
                ));
                continue;
            }
            AnnotationArgument::Spread(spread) => {
                diagnostics.push(Diagnostic::error(
                    spread.span,
                    format!("`@{name}` arguments must be `{enum_name}` enum values"),
                ));
                continue;
            }
        };
        let valid = semantics
            .std_enum_member(expression, std_enum)
            .is_some_and(|member| allowed.contains(&member));
        if !valid {
            diagnostics.push(Diagnostic::error(
                expression.span,
                format!("`@{name}` arguments must be `{enum_name}` enum values"),
            ));
        }
    }
    diagnostics
}

pub(crate) fn collect_local_annotation_names(statements: &[Statement]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        collect_local_names_from_statement(statement, &mut names);
    }
    names
}

pub(super) fn collect_local_names_from_statement(
    statement: &Statement,
    names: &mut HashSet<String>,
) {
    match &statement.kind {
        StatementKind::Annotation(annotation) => {
            names.insert(annotation.name.name.clone());
        }
        StatementKind::Macro(macro_declaration) => {
            names.insert(macro_declaration.name.name.clone());
        }
        _ => {}
    }
    for child in statement_child_statements(statement) {
        collect_local_names_from_statement(child, names);
    }
}

pub(crate) fn parse_int_literal(text: &str) -> Option<i64> {
    let normalized = text.replace('_', "");
    let (negative, rest) = match normalized.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, normalized.as_str()),
    };
    let (radix, digits) = match rest.get(..2) {
        Some("0x" | "0X") => (16, &rest[2..]),
        Some("0o" | "0O") => (8, &rest[2..]),
        Some("0b" | "0B") => (2, &rest[2..]),
        _ => (10, rest),
    };
    if negative {
        let magnitude = u128::from_str_radix(digits, radix).ok()?;
        let limit = (i64::MAX as u128) + 1;
        if magnitude > limit {
            return None;
        }
        if magnitude == limit {
            return Some(i64::MIN);
        }
        Some(-(magnitude as i64))
    } else {
        i64::from_str_radix(digits, radix).ok()
    }
}

pub(crate) fn parse_float_literal(text: &str) -> Option<f64> {
    parse_numeric_text(text, true)
}

pub(crate) fn parse_number_literal(text: &str) -> Option<f64> {
    parse_numeric_text(text, true)
}

pub(super) fn split_constant_error(error: ConstantEvaluationError) -> (&'static str, String) {
    let message = error.message;
    match message.strip_prefix('[') {
        Some(rest) => match rest.split_once("] ") {
            Some((code, message)) if code == crate::compile_time::COMPILE_TIME_DIAGNOSTIC_CODE => (
                crate::compile_time::COMPILE_TIME_DIAGNOSTIC_CODE,
                message.to_owned(),
            ),
            _ => (ANNOTATION_PARAMETER_TYPE_CODE, message),
        },
        None => (ANNOTATION_PARAMETER_TYPE_CODE, message),
    }
}

pub(super) fn parse_numeric_text(text: &str, allow_separators: bool) -> Option<f64> {
    let normalized = if allow_separators {
        text.replace('_', "")
    } else {
        text.to_owned()
    };
    let Some(prefix) = normalized.get(..2) else {
        return normalized.parse::<f64>().ok();
    };
    let radix = match prefix {
        "0x" | "0X" => 16,
        "0o" | "0O" => 8,
        "0b" | "0B" => 2,
        _ => return normalized.parse::<f64>().ok(),
    };
    u128::from_str_radix(&normalized[2..], radix)
        .ok()
        .map(|value| value as f64)
}

pub(super) fn finite_float(
    value: f64,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if value.is_finite() {
        Ok(ConstantValue::Float(value))
    } else {
        Err(ConstantEvaluationError::new(
            span,
            "annotation constant expression produced a non-finite Float",
        ))
    }
}

pub(crate) fn constant_is_truthy(value: &ConstantValue) -> bool {
    match value {
        ConstantValue::Int(value) => *value != 0,
        ConstantValue::Float(value) => *value != 0.0 && !value.is_nan(),
        ConstantValue::String(value) => !value.is_empty(),
        ConstantValue::Boolean(value) => *value,
        ConstantValue::Null | ConstantValue::Undefined => false,
        ConstantValue::UnpairedString(_)
        | ConstantValue::Array(_)
        | ConstantValue::Enum { .. }
        | ConstantValue::Annotation { .. } => true,
    }
}

pub(super) fn annotation_constant(
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if let ConstantValue::Array(array) = &value {
        if !crate::evaluation::array_is_finite(array, ConstantValue::as_array) {
            return Err(ConstantEvaluationError::new_with_code(
                span,
                crate::compile_time::COMPILE_TIME_DIAGNOSTIC_CODE,
                "cyclic array cannot be materialized as an annotation constant",
            ));
        }
        array.freeze(ConstantValue::as_array);
    }
    Ok(value)
}

pub(crate) fn constant_to_string(value: &ConstantValue) -> Option<Utf16String> {
    if value
        .as_array()
        .is_some_and(|array| !crate::evaluation::array_is_finite(array, ConstantValue::as_array))
    {
        return None;
    }
    finite_constant_to_string(value)
}

pub(super) fn finite_constant_to_string(value: &ConstantValue) -> Option<Utf16String> {
    match value {
        ConstantValue::Int(value) => Some(value.to_string().into()),
        ConstantValue::Float(value) => Some(float_to_string(*value).into()),
        ConstantValue::String(value) => Some(value.as_str().into()),
        ConstantValue::UnpairedString(value) => Some(value.clone()),
        ConstantValue::Boolean(value) => Some(value.to_string().into()),
        ConstantValue::Null => Some("null".into()),
        ConstantValue::Undefined => Some("undefined".into()),
        ConstantValue::Array(elements) => {
            let mut value = Utf16String::default();
            for (index, element) in elements.snapshot().iter().enumerate() {
                if index != 0 {
                    value.push_str(",");
                }
                if !matches!(element, ConstantValue::Null | ConstantValue::Undefined) {
                    value.push_string(&finite_constant_to_string(element)?);
                }
            }
            Some(value)
        }
        ConstantValue::Enum { .. } | ConstantValue::Annotation { .. } => None,
    }
}

pub(super) fn float_to_string(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

pub(crate) fn apply_constant_unary(
    operator: UnaryOperator,
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match operator {
        UnaryOperator::Not => Ok(ConstantValue::Boolean(!constant_is_truthy(&value))),
        UnaryOperator::Negate => match value {
            ConstantValue::Int(value) => value
                .checked_neg()
                .map(ConstantValue::Int)
                .ok_or_else(|| ConstantEvaluationError::new(span, "Int negation overflow")),
            ConstantValue::Float(value) => finite_float(-value, span),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation unary negation requires an Int or Float, found `{}`",
                    value.category()
                ),
            )),
        },
        UnaryOperator::Positive => match value {
            ConstantValue::Int(value) => Ok(ConstantValue::Int(value)),
            ConstantValue::Float(value) => finite_float(value, span),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation unary plus requires an Int or Float, found `{}`",
                    value.category()
                ),
            )),
        },
        UnaryOperator::BitwiseNot => match value {
            ConstantValue::Int(value) => Ok(ConstantValue::Int(!value)),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation bitwise negation requires an Int, found `{}`",
                    value.category()
                ),
            )),
        },
    }
}

pub(crate) fn apply_constant_binary(
    operator: BinaryOperator,
    left: ConstantValue,
    right: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match operator {
        BinaryOperator::Add => match (left, right) {
            (ConstantValue::String(left), ConstantValue::String(right)) => {
                Ok(ConstantValue::String(left + &right))
            }
            (left, right) if left.is_string() || right.is_string() => {
                let Some(mut left) = constant_to_string(&left) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation string concatenation requires convertable constant operands",
                    ));
                };
                let Some(right) = constant_to_string(&right) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation string concatenation requires convertable constant operands",
                    ));
                };
                left.push_string(&right);
                Ok(ConstantValue::from_utf16_string(left))
            }
            (ConstantValue::Int(left), ConstantValue::Int(right)) => left
                .checked_add(right)
                .map(ConstantValue::Int)
                .ok_or_else(|| ConstantEvaluationError::new(span, "Int addition overflow")),
            (ConstantValue::Float(left), ConstantValue::Float(right)) => {
                finite_float(left + right, span)
            }
            (left, right) => numeric_operand_mismatch("addition", &left, &right, span),
        },
        BinaryOperator::Subtract => match (left, right) {
            (ConstantValue::Int(left), ConstantValue::Int(right)) => left
                .checked_sub(right)
                .map(ConstantValue::Int)
                .ok_or_else(|| ConstantEvaluationError::new(span, "Int subtraction overflow")),
            (ConstantValue::Float(left), ConstantValue::Float(right)) => {
                finite_float(left - right, span)
            }
            (left, right) => numeric_operand_mismatch("subtraction", &left, &right, span),
        },
        BinaryOperator::Multiply => match (left, right) {
            (ConstantValue::Int(left), ConstantValue::Int(right)) => left
                .checked_mul(right)
                .map(ConstantValue::Int)
                .ok_or_else(|| ConstantEvaluationError::new(span, "Int multiplication overflow")),
            (ConstantValue::Float(left), ConstantValue::Float(right)) => {
                finite_float(left * right, span)
            }
            (left, right) => numeric_operand_mismatch("multiplication", &left, &right, span),
        },
        BinaryOperator::Divide => match (left, right) {
            (ConstantValue::Int(left), ConstantValue::Int(right)) => {
                if right == 0 {
                    Err(ConstantEvaluationError::new(span, "Int division by zero"))
                } else {
                    left.checked_div(right)
                        .map(ConstantValue::Int)
                        .ok_or_else(|| ConstantEvaluationError::new(span, "Int division overflow"))
                }
            }
            (ConstantValue::Float(left), ConstantValue::Float(right)) => {
                if right == 0.0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    finite_float(left / right, span)
                }
            }
            (left, right) => numeric_operand_mismatch("division", &left, &right, span),
        },
        BinaryOperator::Remainder => match (left, right) {
            (ConstantValue::Int(left), ConstantValue::Int(right)) => {
                if right == 0 {
                    Err(ConstantEvaluationError::new(span, "Int remainder by zero"))
                } else {
                    left.checked_rem(right)
                        .map(ConstantValue::Int)
                        .ok_or_else(|| ConstantEvaluationError::new(span, "Int remainder overflow"))
                }
            }
            (ConstantValue::Float(left), ConstantValue::Float(right)) => {
                if right == 0.0 {
                    Err(ConstantEvaluationError::new(
                        span,
                        "annotation constant expression cannot divide by zero",
                    ))
                } else {
                    finite_float(left % right, span)
                }
            }
            (left, right) => numeric_operand_mismatch("remainder", &left, &right, span),
        },
        BinaryOperator::Exponent => match (left, right) {
            (ConstantValue::Int(left), ConstantValue::Int(right)) => {
                let Ok(exp) = u32::try_from(right) else {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "Int exponentiation requires a non-negative 32-bit exponent",
                    ));
                };
                left.checked_pow(exp)
                    .map(ConstantValue::Int)
                    .ok_or_else(|| {
                        ConstantEvaluationError::new(span, "Int exponentiation overflow")
                    })
            }
            (ConstantValue::Float(left), ConstantValue::Float(right)) => {
                finite_float(left.powf(right), span)
            }
            (left, right) => numeric_operand_mismatch("exponentiation", &left, &right, span),
        },
        BinaryOperator::Equal | BinaryOperator::StrictEqual => {
            Ok(ConstantValue::Boolean(constant_strict_equal(&left, &right)))
        }
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => Ok(ConstantValue::Boolean(
            !constant_strict_equal(&left, &right),
        )),
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => {
            let ordering = constant_ordering(&left, &right, span)?;
            let value = match operator {
                BinaryOperator::Less => ordering == std::cmp::Ordering::Less,
                BinaryOperator::LessEqual => ordering != std::cmp::Ordering::Greater,
                BinaryOperator::Greater => ordering == std::cmp::Ordering::Greater,
                BinaryOperator::GreaterEqual => ordering != std::cmp::Ordering::Less,
                _ => false,
            };
            Ok(ConstantValue::Boolean(value))
        }
        BinaryOperator::ShiftLeft
        | BinaryOperator::ShiftRight
        | BinaryOperator::UnsignedShiftRight
        | BinaryOperator::BitwiseAnd
        | BinaryOperator::BitwiseOr
        | BinaryOperator::BitwiseXor => apply_bitwise_binary(operator, left, right, span),
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => Err(ConstantEvaluationError::new(
            span,
            "annotation logical operators require compile-time evaluable branches",
        )),
    }
}

pub(super) fn numeric_operand_mismatch(
    operation: &str,
    left: &ConstantValue,
    right: &ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    Err(ConstantEvaluationError::new(
        span,
        format!(
            "annotation {operation} requires matching Int or Float operands, found `{}` and `{}`",
            left.category(),
            right.category()
        ),
    ))
}

pub(super) fn constant_strict_equal(left: &ConstantValue, right: &ConstantValue) -> bool {
    match (left, right) {
        (ConstantValue::Array(left), ConstantValue::Array(right)) => left.identical(right),
        _ => left == right,
    }
}

pub(super) fn constant_ordering(
    left: &ConstantValue,
    right: &ConstantValue,
    span: Span,
) -> Result<std::cmp::Ordering, ConstantEvaluationError> {
    match (left, right) {
        (ConstantValue::Int(left), ConstantValue::Int(right)) => Ok(left.cmp(right)),
        (ConstantValue::Float(left), ConstantValue::Float(right)) => {
            left.partial_cmp(right).ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation comparison is not deterministic for NaN",
                )
            })
        }
        (ConstantValue::Boolean(left), ConstantValue::Boolean(right)) => Ok(left.cmp(right)),
        _ => match (left.string_units(), right.string_units()) {
            (Some(left), Some(right)) => Ok(left.cmp(right)),
            _ => Err(ConstantEvaluationError::new(
                span,
                "annotation comparison requires two compatible primitive constants",
            )),
        },
    }
}

pub(super) fn apply_bitwise_binary(
    operator: BinaryOperator,
    left: ConstantValue,
    right: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match (left, right) {
        (ConstantValue::Int(left), ConstantValue::Int(right)) => {
            let shift = (right as u32) & 63;
            let value = match operator {
                BinaryOperator::ShiftLeft => left.wrapping_shl(shift),
                BinaryOperator::ShiftRight => left.wrapping_shr(shift),
                BinaryOperator::UnsignedShiftRight => ((left as u64).wrapping_shr(shift)) as i64,
                BinaryOperator::BitwiseAnd => left & right,
                BinaryOperator::BitwiseOr => left | right,
                BinaryOperator::BitwiseXor => left ^ right,
                _ => {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "unsupported annotation bitwise operator",
                    ));
                }
            };
            Ok(ConstantValue::Int(value))
        }
        (left, right) => Err(ConstantEvaluationError::new(
            span,
            format!(
                "annotation bitwise operation requires Int operands, found `{}` and `{}`",
                left.category(),
                right.category()
            ),
        )),
    }
}

pub(crate) enum ConstantConversion {
    Int,
    Float,
    String,
    Boolean,
}

impl ConstantConversion {
    pub(crate) fn from_std_name(name: &str) -> Option<Self> {
        match name {
            "Int" => Some(Self::Int),
            "Float" => Some(Self::Float),
            "String" => Some(Self::String),
            "Boolean" => Some(Self::Boolean),
            _ => None,
        }
    }
}

pub(crate) fn apply_constant_conversion(
    conversion: ConstantConversion,
    value: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    match conversion {
        ConstantConversion::Int => match value {
            ConstantValue::Int(value) => Ok(ConstantValue::Int(value)),
            ConstantValue::Float(value) if value.is_finite() && value.fract() == 0.0 => {
                const I64_UPPER_BOUND: f64 = 9_223_372_036_854_775_808.0;
                if value < i64::MIN as f64 || value >= I64_UPPER_BOUND {
                    return Err(ConstantEvaluationError::new(
                        span,
                        "annotation Int conversion requires a value in the 64-bit signed integer range",
                    ));
                }
                Ok(ConstantValue::Int(value as i64))
            }
            ConstantValue::Float(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation Int conversion requires a finite integer value",
            )),
            ConstantValue::String(value) => parse_int_literal(value.trim())
                .map(ConstantValue::Int)
                .ok_or_else(|| {
                    ConstantEvaluationError::new(
                        span,
                        "annotation Int conversion requires a valid integer String",
                    )
                }),
            ConstantValue::UnpairedString(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation Int conversion requires a valid integer String",
            )),
            ConstantValue::Boolean(value) => Ok(ConstantValue::Int(i64::from(value))),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation Int conversion does not accept `{}`",
                    value.category()
                ),
            )),
        },
        ConstantConversion::Float => match value {
            ConstantValue::Float(value) if value.is_finite() => Ok(ConstantValue::Float(value)),
            ConstantValue::Float(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation Float conversion produced a non-finite value",
            )),
            ConstantValue::Int(value) => Ok(ConstantValue::Float(value as f64)),
            ConstantValue::String(value) => {
                let text = value.trim();
                let value = if text.is_empty() {
                    0.0
                } else {
                    parse_numeric_text(text, false).ok_or_else(|| {
                        ConstantEvaluationError::new(
                            span,
                            "annotation Float conversion requires a valid numeric String",
                        )
                    })?
                };
                finite_float(value, span)
            }
            ConstantValue::UnpairedString(_) => Err(ConstantEvaluationError::new(
                span,
                "annotation Float conversion requires a valid numeric String",
            )),
            value => Err(ConstantEvaluationError::new(
                span,
                format!(
                    "annotation Float conversion does not accept `{}`",
                    value.category()
                ),
            )),
        },
        ConstantConversion::String => constant_to_string(&value)
            .map(ConstantValue::from_utf16_string)
            .ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    format!(
                        "annotation String conversion does not accept `{}`",
                        value.category()
                    ),
                )
            }),
        ConstantConversion::Boolean => Ok(ConstantValue::Boolean(constant_is_truthy(&value))),
    }
}

pub(crate) fn evaluate_constant_length(
    object: ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if let ConstantValue::Array(elements) = &object {
        return Ok(ConstantValue::Int(elements.len() as i64));
    }
    let Some(units) = object.string_units() else {
        return Err(ConstantEvaluationError::new(
            span,
            "length requires a constant String or array receiver",
        ));
    };
    Ok(ConstantValue::Int(units.count() as i64))
}

pub(crate) fn index_utf16_string(
    units: impl Iterator<Item = u16> + Clone,
    index: Option<i64>,
) -> Result<Utf16String, String> {
    let Some(index) = index.filter(|index| *index >= 0) else {
        return Err("string index must be a non-negative Int".to_owned());
    };
    let unit = usize::try_from(index)
        .ok()
        .and_then(|idx| units.clone().nth(idx))
        .ok_or_else(|| {
            format!(
                "string index {index} is out of bounds; the string has {} UTF-16 code unit(s)",
                units.count()
            )
        })?;
    Ok(Utf16String(vec![unit]))
}

pub(crate) fn evaluate_constant_index(
    object: &ConstantValue,
    index: &ConstantValue,
    span: Span,
) -> Result<ConstantValue, ConstantEvaluationError> {
    if let Some(units) = object.string_units() {
        let index = match index {
            ConstantValue::Int(index) => Some(*index),
            _ => None,
        };
        return index_utf16_string(units, index)
            .map(ConstantValue::from_utf16_string)
            .map_err(|message| ConstantEvaluationError::new(span, message));
    }
    let index = constant_index_value(index, span)?;
    match object {
        ConstantValue::Array(elements) => {
            elements.snapshot().get(index).cloned().ok_or_else(|| {
                ConstantEvaluationError::new(
                    span,
                    "annotation constant array index is out of bounds",
                )
            })
        }
        value => Err(ConstantEvaluationError::new(
            span,
            format!(
                "annotation constant indexing is not supported for `{}`",
                value.category()
            ),
        )),
    }
}

pub(crate) fn constant_index_value(
    index: &ConstantValue,
    span: Span,
) -> Result<usize, ConstantEvaluationError> {
    let ConstantValue::Int(index) = index else {
        return Err(ConstantEvaluationError::new(
            span,
            crate::evaluation::INVALID_ARRAY_INDEX,
        ));
    };
    crate::evaluation::array_index(*index)
        .map_err(|message| ConstantEvaluationError::new(span, message))
}

pub(super) fn constant_matches_literal(value: &ConstantValue, literal: &TypeLiteral) -> bool {
    match (value, literal) {
        (ConstantValue::Int(value), TypeLiteral::Int(text)) => {
            parse_int_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::Float(value), TypeLiteral::Float(text)) => {
            parse_float_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::String(value), TypeLiteral::String(literal)) => value == &literal.value,
        (ConstantValue::Boolean(value), TypeLiteral::Boolean(literal)) => value == literal,
        (ConstantValue::Null, TypeLiteral::Null) => true,
        (ConstantValue::Undefined, TypeLiteral::Undefined) => true,
        _ => false,
    }
}

pub(crate) fn constant_matches_pattern_literal(
    value: &ConstantValue,
    literal: &PatternLiteral,
) -> bool {
    match (value, literal) {
        (ConstantValue::Int(value), PatternLiteral::Int(text)) => {
            parse_int_literal(text).is_some_and(|literal| *value == literal)
        }
        (ConstantValue::Float(value), PatternLiteral::Float(text)) => parse_float_literal(text)
            .is_some_and(|literal| *value == literal || (value.is_nan() && literal.is_nan())),
        (ConstantValue::String(value), PatternLiteral::String(literal)) => value == &literal.value,
        (ConstantValue::Boolean(value), PatternLiteral::Boolean(literal)) => value == literal,
        (ConstantValue::Null, PatternLiteral::Null)
        | (ConstantValue::Undefined, PatternLiteral::Undefined) => true,
        _ => false,
    }
}

pub(crate) fn push_cooked_utf16_quasi(result: &mut Utf16String, raw: &str) {
    cook_template_quasi_with(raw, |value| {
        if let Ok(unit) = u16::try_from(value) {
            result.0.push(unit);
        } else if let Some(character) = char::from_u32(value) {
            result
                .0
                .extend_from_slice(character.encode_utf16(&mut [0; 2]));
        }
    });
}

pub(super) fn cook_template_quasi_with(raw: &str, mut push: impl FnMut(u32)) {
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\\' {
            push(u32::from(character));
            continue;
        }
        let Some(escaped) = chars.next() else {
            break;
        };
        let character = match escaped {
            'b' => '\u{0008}',
            'f' => '\u{000C}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\u{000B}',
            '0' => '\0',
            '\n' | '\u{2028}' | '\u{2029}' => continue,
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                continue;
            }
            'x' | 'u' => {
                let digits: String = if escaped == 'u' && chars.peek() == Some(&'{') {
                    chars.next();
                    chars.by_ref().take_while(|digit| *digit != '}').collect()
                } else {
                    chars
                        .by_ref()
                        .take(if escaped == 'x' { 2 } else { 4 })
                        .collect()
                };
                if let Ok(value) = u32::from_str_radix(&digits, 16) {
                    push(value);
                }
                continue;
            }
            other => other,
        };
        push(u32::from(character));
    }
}

pub(super) fn annotation_type_display(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            if arguments.is_empty() {
                name.name.clone()
            } else {
                format!(
                    "{}<{}>",
                    name.name,
                    arguments
                        .iter()
                        .map(annotation_type_display)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Qualified { name, arguments } => {
            let name = name
                .segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    arguments
                        .iter()
                        .map(annotation_type_display)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Literal(literal) => match literal {
            TypeLiteral::String(value) => format!("{:?}", value.value),
            TypeLiteral::Int(value) | TypeLiteral::Float(value) => value.clone(),
            TypeLiteral::Boolean(value) => value.to_string(),
            TypeLiteral::Null => "null".to_owned(),
            TypeLiteral::Undefined => "undefined".to_owned(),
        },
        TypeNodeKind::Array(inner) => format!("{}[]", annotation_type_display(inner)),
        TypeNodeKind::Readonly(inner) => {
            format!("readonly {}", annotation_type_display(inner))
        }
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(annotation_type_display)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Union(members) => members
            .iter()
            .map(annotation_type_display)
            .collect::<Vec<_>>()
            .join(" | "),
        TypeNodeKind::Intersection(members) => members
            .iter()
            .map(annotation_type_display)
            .collect::<Vec<_>>()
            .join(" & "),
        TypeNodeKind::Optional(inner) => format!("{}?", annotation_type_display(inner)),
        TypeNodeKind::Rest(inner) => format!("...{}", annotation_type_display(inner)),
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => format!(
            "{}{}: {}",
            name.name,
            if *optional { "?" } else { "" },
            annotation_type_display(type_node)
        ),
        TypeNodeKind::Parenthesized(inner) => {
            format!("({})", annotation_type_display(inner))
        }
        _ => "compile-time constant type".to_owned(),
    }
}

pub(super) fn annotation_parameter_modifier_is_allowed(modifier: ParameterModifier) -> bool {
    matches!(
        modifier,
        ParameterModifier::Public
            | ParameterModifier::Private
            | ParameterModifier::Protected
            | ParameterModifier::Readonly
    )
}

pub(super) fn is_allowed_annotation_primitive(name: &str) -> bool {
    matches!(
        name,
        "Int" | "Float" | "String" | "Boolean" | "null" | "undefined"
    )
}

pub(super) fn is_array_type_name(name: &str) -> bool {
    matches!(name, "Array" | "ReadonlyArray")
}

pub(super) fn is_builtin_constant_enum(name: &str) -> bool {
    matches!(
        name,
        "AnnotationTarget"
            | "EvaluationTarget"
            | "PlatformTarget"
            | "ArchitectureTarget"
            | "Ordering"
    )
}

pub(super) fn is_ast_node_name(name: &str) -> bool {
    is_ast_node_type_name(name)
}

pub(super) fn is_known_std_non_ast_type(name: &str) -> bool {
    matches!(
        name,
        "Optional"
            | "Nullable"
            | "Nullish"
            | "Constructor"
            | "InstanceType"
            | "ConstructorParameters"
            | "Awaited"
            | "AwaitedError"
            | "Awaitable"
            | "Iterator"
            | "Iterable"
            | "Generator"
            | "IteratorResult"
            | "ReadonlyArray"
            | "ReadonlyMap"
            | "ReadonlySet"
            | "Disposable"
            | "Cloneable"
            | "Hashable"
            | "TypeChecker"
            | "MacroContext"
    )
}

pub(super) fn annotation_name(annotation: &Annotation) -> String {
    annotation
        .name
        .segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

pub(crate) fn default_expression_spans(statements: &[Statement]) -> Vec<Span> {
    fn visit(statement: &Statement, spans: &mut Vec<Span>) {
        if let StatementKind::Annotation(declaration) = &statement.kind {
            for parameter in declaration
                .constructor
                .iter()
                .flat_map(|ctor| &ctor.parameters)
            {
                spans.extend(parameter.default_value.iter().map(|expr| expr.span));
            }
        }
        for child in statement_child_statements(statement) {
            visit(child, spans);
        }
    }
    let mut spans = Vec::new();
    for statement in statements {
        visit(statement, &mut spans);
    }
    spans
}

pub(super) fn statement_child_statements(statement: &Statement) -> Vec<&Statement> {
    let mut children = Vec::new();
    match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(inner) | ExportKind::DefaultDeclaration(inner) => {
                children.push(inner.as_ref());
            }
            ExportKind::DefaultExpression(_)
            | ExportKind::Named { .. }
            | ExportKind::All { .. } => {}
        },
        StatementKind::Function(function) => {
            children.extend(function.body.statements.iter());
        }
        StatementKind::Class(class) => {
            for member in &class.members {
                match &member.kind {
                    ClassMemberKind::Method(method) => {
                        children.extend(method.body.statements.iter());
                    }
                    ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                        if let Some(body) = &accessor.body {
                            children.extend(body.statements.iter());
                        }
                    }
                    ClassMemberKind::Constructor(constructor) => {
                        children.extend(constructor.body.statements.iter());
                    }
                    ClassMemberKind::StaticBlock(block) => {
                        children.extend(block.body.statements.iter());
                    }
                    ClassMemberKind::Field(_) | ClassMemberKind::IndexSignature(_) => {}
                }
            }
        }
        StatementKind::Interface(interface) => {
            for member in &interface.members {
                if let InterfaceMemberKind::Method(method)
                | InterfaceMemberKind::Getter(method)
                | InterfaceMemberKind::Setter(method) = &member.kind
                {
                    if let Some(body) = &method.body {
                        children.extend(body.statements.iter());
                    }
                }
            }
        }
        StatementKind::TypeAlias(_) => {}
        StatementKind::Namespace(namespace) => {
            children.extend(namespace.body.iter());
        }
        StatementKind::Macro(macro_declaration) => {
            children.extend(macro_declaration.body.statements.iter());
        }
        StatementKind::DeclareGlobal(declare_global) => {
            children.extend(declare_global.body.iter());
        }
        StatementKind::If(if_statement) => {
            children.push(&if_statement.then_branch);
            if let Some(else_branch) = &if_statement.else_branch {
                children.push(else_branch);
            }
        }
        StatementKind::While(while_statement) => {
            children.push(&while_statement.body);
        }
        StatementKind::DoWhile(do_while_statement) => {
            children.push(&do_while_statement.body);
        }
        StatementKind::For(for_statement) => {
            children.push(&for_statement.body);
        }
        StatementKind::ForIn(for_in_statement) => {
            children.push(&for_in_statement.body);
        }
        StatementKind::ForOf(for_of_statement) => {
            children.push(&for_of_statement.body);
        }
        StatementKind::Try(try_statement) => {
            children.extend(try_statement.body.statements.iter());
            for clause in &try_statement.catch_clauses {
                children.extend(clause.body.statements.iter());
            }
            if let Some(finally_body) = &try_statement.finally_body {
                children.extend(finally_body.statements.iter());
            }
        }
        StatementKind::Block(block) => {
            children.extend(block.statements.iter());
        }
        StatementKind::Import(_)
        | StatementKind::Enum(_)
        | StatementKind::Annotation(_)
        | StatementKind::Variable(_)
        | StatementKind::Return(_)
        | StatementKind::Break(_)
        | StatementKind::Continue(_)
        | StatementKind::Using(_)
        | StatementKind::Expression(_)
        | StatementKind::Empty => {}
    }
    children
}
