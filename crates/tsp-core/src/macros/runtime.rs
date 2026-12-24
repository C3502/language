//! Macros: runtime.

use super::*;

pub(super) fn module_ast_summary(module: &ModuleInfo) -> String {
    format!(
        "{}: {} statements, {} macros, {} functions",
        module.source_path(),
        module.source_file.statements.len(),
        module.macros.len(),
        module.functions.len()
    )
}

pub(super) fn truthy(value: &MacroValue) -> bool {
    match value {
        MacroValue::Undefined | MacroValue::Void | MacroValue::Null => false,
        MacroValue::Boolean(value) => *value,
        MacroValue::Float(value) => *value != 0.0 && !value.is_nan(),
        MacroValue::String(value) => !value.is_empty(),
        MacroValue::Int(value) => *value != 0,
        MacroValue::UInt(value) => *value != 0,
        MacroValue::UnpairedString(_)
        | MacroValue::Array(_)
        | MacroValue::Node(_)
        | MacroValue::PreludeClass(_)
        | MacroValue::Context
        | MacroValue::SourceFile(_)
        | MacroValue::TypeChecker(_)
        | MacroValue::Diagnostic(_)
        | MacroValue::SemanticObject(_)
        | MacroValue::Promise(_)
        | MacroValue::Date(_)
        | MacroValue::NativeObject(_)
        | MacroValue::Opaque(_)
        | MacroValue::Closure(_)
        | MacroValue::Class(_)
        | MacroValue::Instance(_)
        | MacroValue::Enum(_)
        | MacroValue::EnumValue(_)
        | MacroValue::Error(_)
        | MacroValue::RegExp(_)
        | MacroValue::RegExpMatch(_)
        | MacroValue::Process
        | MacroValue::Map(_)
        | MacroValue::Set(_)
        | MacroValue::Iterator(_) => true,
    }
}

pub(super) fn macro_number(value: &MacroValue) -> Option<f64> {
    match value {
        MacroValue::Float(value) => Some(*value),
        MacroValue::Int(value) => Some(*value as f64),
        MacroValue::UInt(value) => Some(*value as f64),
        MacroValue::Boolean(value) => Some(if *value { 1.0 } else { 0.0 }),
        _ => None,
    }
}

pub(super) fn evaluate_binary(
    span: Span,
    operator: BinaryOperator,
    left: MacroValue,
    right: MacroValue,
) -> MacroResult<MacroValue> {
    if let (MacroValue::Int(left), MacroValue::Int(right)) = (&left, &right) {
        if crate::operator::is_arithmetic_operator(operator)
            || crate::operator::is_bitwise_operator(operator)
        {
            use BinaryOperator::*;
            let overflow = || MacroError::new(span, "macro-execution", "Int arithmetic overflow");
            let divide_by_zero =
                || MacroError::new(span, "macro-execution", "Int cannot divide by zero");
            let result = match operator {
                Add => left.checked_add(*right).ok_or_else(overflow)?,
                Subtract => left.checked_sub(*right).ok_or_else(overflow)?,
                Multiply => left.checked_mul(*right).ok_or_else(overflow)?,
                Divide | Remainder if *right == 0 => return Err(divide_by_zero()),
                Divide => left.checked_div(*right).ok_or_else(overflow)?,
                Remainder => left.checked_rem(*right).ok_or_else(overflow)?,
                Exponent if *right < 0 => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Int exponent must be non-negative",
                    ))
                }
                Exponent => {
                    let exponent = u32::try_from(*right).map_err(|_| overflow())?;
                    left.checked_pow(exponent).ok_or_else(overflow)?
                }
                ShiftLeft | ShiftRight | UnsignedShiftRight if *right < 0 || *right >= 64 => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "Int shift count must be between 0 and 63",
                    ))
                }
                ShiftLeft => left << (*right as u32),
                ShiftRight => left >> (*right as u32),
                UnsignedShiftRight => ((*left as u64) >> (*right as u32)) as i64,
                BitwiseAnd => left & right,
                BitwiseOr => left | right,
                BitwiseXor => left ^ right,
                _ => {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "unsupported Int binary operator",
                    ))
                }
            };
            return Ok(MacroValue::Int(result));
        }
    }
    match operator {
        BinaryOperator::Add => match (left, right) {
            (MacroValue::Float(left), MacroValue::Float(right)) => {
                Ok(MacroValue::Float(left + right))
            }
            (MacroValue::String(left), MacroValue::String(right)) => {
                Ok(MacroValue::String(left + &right))
            }
            (left, right) => {
                let (Some(left_units), Some(right_units)) =
                    (left.string_units(), right.string_units())
                else {
                    return Err(binary_type_error(span, "+", &left, &right));
                };
                Ok(MacroValue::from_utf16_string(
                    left_units.chain(right_units).collect(),
                ))
            }
        },
        BinaryOperator::Subtract
        | BinaryOperator::Multiply
        | BinaryOperator::Divide
        | BinaryOperator::Remainder
        | BinaryOperator::Exponent
        | BinaryOperator::ShiftLeft
        | BinaryOperator::ShiftRight
        | BinaryOperator::UnsignedShiftRight
        | BinaryOperator::BitwiseAnd
        | BinaryOperator::BitwiseOr
        | BinaryOperator::BitwiseXor => {
            let Some(left_number) = macro_number(&left) else {
                return Err(binary_type_error(span, "numeric", &left, &right));
            };
            let Some(right_number) = macro_number(&right) else {
                return Err(binary_type_error(span, "numeric", &left, &right));
            };
            let result = match operator {
                BinaryOperator::Subtract => left_number - right_number,
                BinaryOperator::Multiply => left_number * right_number,
                BinaryOperator::Divide => left_number / right_number,
                BinaryOperator::Remainder => left_number % right_number,
                BinaryOperator::Exponent => left_number.powf(right_number),
                BinaryOperator::ShiftLeft => ((left_number as i64) << (right_number as u32)) as f64,
                BinaryOperator::ShiftRight => {
                    ((left_number as i64) >> (right_number as u32)) as f64
                }
                BinaryOperator::UnsignedShiftRight => {
                    ((left_number as u64) >> (right_number as u32)) as f64
                }
                BinaryOperator::BitwiseAnd => ((left_number as i64) & (right_number as i64)) as f64,
                BinaryOperator::BitwiseOr => ((left_number as i64) | (right_number as i64)) as f64,
                BinaryOperator::BitwiseXor => ((left_number as i64) ^ (right_number as i64)) as f64,
                _ => unreachable!(),
            };
            if !result.is_finite() {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    "macro numeric operation did not produce a finite Number",
                ));
            }
            Ok(MacroValue::Float(result))
        }
        BinaryOperator::Equal | BinaryOperator::StrictEqual => {
            Ok(MacroValue::Boolean(macro_values_equal(&left, &right)))
        }
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => {
            Ok(MacroValue::Boolean(!macro_values_equal(&left, &right)))
        }
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => {
            if let Some(ordering) = semantic_type_values_compare(&left, &right) {
                return Ok(MacroValue::Boolean(match operator {
                    BinaryOperator::Less => ordering == "Ordering.Less",
                    BinaryOperator::LessEqual => {
                        ordering == "Ordering.Less" || ordering == "Ordering.Equal"
                    }
                    BinaryOperator::Greater => ordering == "Ordering.Greater",
                    BinaryOperator::GreaterEqual => {
                        ordering == "Ordering.Greater" || ordering == "Ordering.Equal"
                    }
                    _ => unreachable!(),
                }));
            }
            let ordering = match (&left, &right) {
                (MacroValue::Date(left), MacroValue::Date(right)) => {
                    Some(left.timestamp.cmp(&right.timestamp))
                }
                (MacroValue::Float(left), MacroValue::Float(right)) => left.partial_cmp(right),
                (MacroValue::Int(left), MacroValue::Int(right)) => Some(left.cmp(right)),
                (MacroValue::UInt(left), MacroValue::UInt(right)) => Some(left.cmp(right)),
                (MacroValue::Int(left), MacroValue::UInt(right)) => {
                    if *left < 0 {
                        Some(std::cmp::Ordering::Less)
                    } else {
                        Some((*left as u64).cmp(right))
                    }
                }
                (MacroValue::UInt(left), MacroValue::Int(right)) => {
                    if *right < 0 {
                        Some(std::cmp::Ordering::Greater)
                    } else {
                        Some(left.cmp(&(*right as u64)))
                    }
                }
                (MacroValue::Float(_) | MacroValue::Int(_) | MacroValue::UInt(_), _)
                | (_, MacroValue::Float(_) | MacroValue::Int(_) | MacroValue::UInt(_)) => {
                    let (Some(left), Some(right)) = (macro_number(&left), macro_number(&right))
                    else {
                        return Err(binary_type_error(span, "comparison", &left, &right));
                    };
                    left.partial_cmp(&right)
                }
                _ => {
                    let (Some(left_units), Some(right_units)) =
                        (left.string_units(), right.string_units())
                    else {
                        return Err(binary_type_error(span, "comparison", &left, &right));
                    };
                    Some(left_units.cmp(right_units))
                }
            };
            let Some(ordering) = ordering else {
                return Ok(MacroValue::Boolean(false));
            };
            Ok(MacroValue::Boolean(match operator {
                BinaryOperator::Less => ordering.is_lt(),
                BinaryOperator::LessEqual => ordering.is_le(),
                BinaryOperator::Greater => ordering.is_gt(),
                BinaryOperator::GreaterEqual => ordering.is_ge(),
                _ => unreachable!(),
            }))
        }
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => unreachable!(),
    }
}

pub(super) fn binary_type_error(
    span: Span,
    operator: &str,
    left: &MacroValue,
    right: &MacroValue,
) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!(
            "macro operator {operator} cannot combine {} and {}",
            left.type_description(),
            right.type_description()
        ),
    )
}

pub(super) fn parse_constant_int_expression(expression: &Expression) -> Option<i64> {
    match &expression.kind {
        ExpressionKind::IntLiteral(text) => crate::annotations::parse_int_literal(text),
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => parse_constant_int_expression(operand)?.checked_neg(),
        ExpressionKind::Unary {
            operator: UnaryOperator::Positive,
            operand,
        } => parse_constant_int_expression(operand),
        ExpressionKind::Parenthesized(inner) => parse_constant_int_expression(inner),
        _ => None,
    }
}

pub(super) fn enum_member_int_value(declaration: &EnumDeclaration, member: &str) -> Option<i64> {
    let mut next = 0i64;
    for entry in &declaration.members {
        let value = match &entry.initializer {
            Some(initializer) => parse_constant_int_expression(initializer)?,
            None => next,
        };
        if entry.name.name == member {
            return Some(value);
        }
        next = value.checked_add(1)?;
    }
    None
}

pub(super) fn constant_enum_values(declaration: &EnumDeclaration) -> HashMap<String, MacroValue> {
    let mut values = HashMap::new();
    let mut next = 0i64;
    for entry in &declaration.members {
        if entry.fields.is_some() {
            continue;
        }
        let value = match &entry.initializer {
            Some(initializer) => match parse_constant_int_expression(initializer) {
                Some(value) => value,
                None => continue,
            },
            None => next,
        };
        values.insert(entry.name.name.clone(), MacroValue::Int(value));
        next = value.saturating_add(1);
    }
    values
}

pub(super) fn macro_array_index(key: &MacroValue, span: Span) -> MacroResult<usize> {
    let MacroValue::Int(index) = key else {
        return Err(MacroError::new(
            span,
            "macro-execution",
            crate::evaluation::INVALID_ARRAY_INDEX,
        ));
    };
    crate::evaluation::array_index(*index)
        .map_err(|message| MacroError::new(span, "macro-execution", message))
}

pub(super) fn macro_values_equal(left: &MacroValue, right: &MacroValue) -> bool {
    match (left, right) {
        (MacroValue::Undefined, MacroValue::Undefined)
        | (MacroValue::Void, MacroValue::Void)
        | (MacroValue::Null, MacroValue::Null) => true,
        (MacroValue::Array(left), MacroValue::Array(right)) => left.identical(right),
        (MacroValue::Boolean(left), MacroValue::Boolean(right)) => left == right,
        (MacroValue::Float(left), MacroValue::Float(right)) => left == right,
        (MacroValue::Int(left), MacroValue::Int(right)) => left == right,
        (MacroValue::UInt(left), MacroValue::UInt(right)) => left == right,
        (MacroValue::Int(left), MacroValue::UInt(right)) => *left >= 0 && *left as u64 == *right,
        (MacroValue::UInt(left), MacroValue::Int(right)) => *right >= 0 && *left == *right as u64,
        (MacroValue::String(left), MacroValue::String(right)) => left == right,
        (MacroValue::UnpairedString(left), MacroValue::UnpairedString(right)) => left == right,
        (MacroValue::PreludeClass(left), MacroValue::PreludeClass(right)) => left == right,
        (MacroValue::SemanticObject(_), MacroValue::SemanticObject(_)) => {
            semantic_values_equal_values(left, right)
        }
        (MacroValue::Opaque(left), MacroValue::Opaque(right)) => {
            let left = left.strip_prefix("enum:").unwrap_or(left);
            let right = right.strip_prefix("enum:").unwrap_or(right);
            left == right
        }
        (MacroValue::Opaque(text), MacroValue::Int(number))
        | (MacroValue::Int(number), MacroValue::Opaque(text)) => {
            ordering_value_number(text).is_some_and(|value| value == *number)
        }
        (MacroValue::Closure(left), MacroValue::Closure(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::Class(left), MacroValue::Class(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::Instance(left), MacroValue::Instance(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroValue::Enum(left), MacroValue::Enum(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::EnumValue(left), MacroValue::EnumValue(right)) => {
            left.enum_name == right.enum_name
                && left.member == right.member
                && left.fields.len() == right.fields.len()
                && left
                    .fields
                    .iter()
                    .zip(&right.fields)
                    .all(|((ln, lv), (rn, rv))| ln == rn && macro_values_equal(lv, rv))
        }
        (MacroValue::Error(left), MacroValue::Error(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::RegExp(left), MacroValue::RegExp(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::RegExpMatch(left), MacroValue::RegExpMatch(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroValue::Process, MacroValue::Process) => true,
        (MacroValue::Date(left), MacroValue::Date(right)) => left.timestamp == right.timestamp,
        (MacroValue::NativeObject(left), MacroValue::NativeObject(right)) => {
            native_objects_identical(left, right)
        }
        (MacroValue::Map(left), MacroValue::Map(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::Set(left), MacroValue::Set(right)) => std::rc::Rc::ptr_eq(left, right),
        (MacroValue::Iterator(left), MacroValue::Iterator(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroValue::Node(left), MacroValue::Node(right)) => {
            left.kind_name() == right.kind_name() && macro_nodes_equal(left, right)
        }
        _ => false,
    }
}

pub(super) fn macro_nodes_equal(left: &MacroNode, right: &MacroNode) -> bool {
    match (left, right) {
        (MacroNode::Identifier(left), MacroNode::Identifier(right)) => left == right,
        (MacroNode::Type(left), MacroNode::Type(right)) => left == right,
        (MacroNode::Statement(left), MacroNode::Statement(right)) => left == right,
        (MacroNode::Import(left), MacroNode::Import(right)) => left == right,
        (MacroNode::Expression(left), MacroNode::Expression(right)) => left == right,
        _ => false,
    }
}

pub(super) fn macro_value_to_string(value: &MacroValue, span: Span) -> MacroResult<Utf16String> {
    match value {
        MacroValue::String(value) => Ok(value.as_str().into()),
        MacroValue::UnpairedString(value) => Ok(value.clone()),
        MacroValue::Float(value) => Ok(format_number(*value).into()),
        MacroValue::Int(value) => Ok(value.to_string().into()),
        MacroValue::UInt(value) => Ok(value.to_string().into()),
        MacroValue::Boolean(value) => Ok(value.to_string().into()),
        MacroValue::Null => Ok("null".into()),
        MacroValue::Undefined | MacroValue::Void => Ok("undefined".into()),
        MacroValue::Error(error) => {
            let error = error.borrow();
            Ok(error_to_display(&error).into())
        }
        MacroValue::RegExp(regex) => Ok(regex.borrow().display().into()),
        MacroValue::EnumValue(value) => Ok(format!("{}.{}", value.enum_name, value.member).into()),
        MacroValue::Closure(_) => Ok("[Function]".into()),
        MacroValue::Class(class) => Ok(format!("[class {}]", class.name).into()),
        MacroValue::Date(date) => Ok(super::evaluator::time::iso_string(*date).into()),
        MacroValue::NativeObject(object) => {
            Ok(format!("[object {}]", object.display_name()).into())
        }
        MacroValue::Instance(instance) => {
            Ok(format!("[object {}]", instance.borrow().class.name).into())
        }
        MacroValue::Enum(data) => Ok(format!("[enum {}]", data.name).into()),
        MacroValue::Map(_) => Ok("[object Map]".into()),
        MacroValue::Set(_) => Ok("[object Set]".into()),
        MacroValue::Iterator(_) => Ok("[object Iterator]".into()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} cannot be converted to a String in a macro",
                other.type_description()
            ),
        )),
    }
}

fn native_objects_identical(left: &MacroNativeObject, right: &MacroNativeObject) -> bool {
    match (left, right) {
        (MacroNativeObject::AbortSignal(left), MacroNativeObject::AbortSignal(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroNativeObject::AbortController(left), MacroNativeObject::AbortController(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroNativeObject::Timer(left), MacroNativeObject::Timer(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroNativeObject::Disposable(left), MacroNativeObject::Disposable(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        (MacroNativeObject::Interval(left), MacroNativeObject::Interval(right)) => {
            std::rc::Rc::ptr_eq(left, right)
        }
        _ => false,
    }
}

pub(super) fn error_to_display(error: &MacroErrorValue) -> String {
    match (error.name.is_empty(), error.message.is_empty()) {
        (true, true) => String::new(),
        (true, false) => error.message.clone(),
        (false, true) => error.name.clone(),
        (false, false) => format!("{}: {}", error.name, error.message),
    }
}

fn ordering_value_number(text: &str) -> Option<i64> {
    match text.strip_prefix("Ordering.")? {
        "Less" => Some(0),
        "Equal" => Some(1),
        "Greater" => Some(2),
        "Unordered" => Some(3),
        _ => None,
    }
}

pub(super) fn macro_value_to_utf8_lossy(value: &MacroValue, span: Span) -> MacroResult<String> {
    let text = macro_value_to_string(value, span)?;
    Ok(text
        .to_utf8()
        .unwrap_or_else(|_| String::from_utf16_lossy(text.units())))
}

pub(super) fn unpaired_string_error(span: Span, operation: &str) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!("{operation} cannot accept a String with unpaired UTF-16 surrogates"),
    )
}

pub(super) fn format_number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

pub(super) fn primitive_to_string_radix(span: Span, arguments: &[MacroValue]) -> MacroResult<u32> {
    let value = match arguments.first() {
        None | Some(MacroValue::Undefined) => return Ok(10),
        Some(MacroValue::Int(value)) => *value as f64,
        Some(MacroValue::Float(value)) => *value,
        Some(other) => {
            return Err(MacroError::new(
                span,
                "macro-argument-type",
                format!(
                    "`toString` radix must be a Number, got {}",
                    other.type_description()
                ),
            ));
        }
    };
    let radix = if value.is_finite() {
        value.trunc()
    } else {
        f64::NAN
    };
    if !(2.0..=36.0).contains(&radix) {
        return Err(MacroError::new(
            span,
            "macro-execution",
            "`toString` radix must be between 2 and 36",
        ));
    }
    Ok(radix as u32)
}

pub(super) fn format_number_radix(value: f64, radix: u32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    if radix == 10 {
        return format_number(value);
    }
    let integer = value.trunc() as i128;
    let negative = integer < 0;
    let mut value = integer.unsigned_abs();
    let mut digits = Vec::new();
    while value != 0 {
        let digit = (value % radix as u128) as u8;
        digits.push(char::from(
            b"0123456789abcdefghijklmnopqrstuvwxyz"[digit as usize],
        ));
        value /= radix as u128;
    }
    if digits.is_empty() {
        digits.push('0');
    }
    if negative {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

pub(super) fn identifier_from_value(value: &MacroValue, span: Span) -> MacroResult<Identifier> {
    match value {
        MacroValue::String(name) => Ok(Identifier::new(span, name.clone())),
        MacroValue::UnpairedString(_) => Err(unpaired_string_error(span, "an Identifier factory")),
        MacroValue::Node(MacroNode::Identifier(identifier)) => Ok(identifier.clone()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "an Identifier factory expects a String or Identifier, got {}",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn node_identifier(node: &MacroNode) -> Option<Identifier> {
    match node {
        MacroNode::Identifier(id) => Some(id.clone()),
        MacroNode::Statement(statement) => match &statement.kind {
            StatementKind::Class(d) => Some(d.name.clone()),
            StatementKind::Interface(d) => Some(d.name.clone()),
            StatementKind::Enum(d) => Some(d.name.clone()),
            StatementKind::Function(d) => Some(d.name.clone()),
            StatementKind::TypeAlias(d) => Some(d.name.clone()),
            StatementKind::Macro(d) => Some(d.name.clone()),
            _ => None,
        },
        MacroNode::ClassMember(member) => match &member.kind {
            ClassMemberKind::Field(f) => f.name.as_identifier().cloned(),
            ClassMemberKind::Method(m) => m.name.as_identifier().cloned(),
            ClassMemberKind::Getter(g) | ClassMemberKind::Setter(g) => {
                g.name.as_identifier().cloned()
            }
            _ => None,
        },
        MacroNode::InterfaceMember(member) => match &member.kind {
            InterfaceMemberKind::Field(f) => f.name.as_identifier().cloned(),
            InterfaceMemberKind::Method(m)
            | InterfaceMemberKind::Getter(m)
            | InterfaceMemberKind::Setter(m) => m.name.as_identifier().cloned(),
            _ => None,
        },
        MacroNode::Parameter(p) => p.pattern.as_identifier().cloned(),
        MacroNode::Annotation(a) => a.name.segments.last().cloned(),
        MacroNode::Type(t) => match &t.kind {
            TypeNodeKind::Named { name, .. } => Some(name.clone()),
            _ => None,
        },
        MacroNode::Import(i) => i.named_imports.first().and_then(|s| {
            s.local
                .clone()
                .or_else(|| s.imported.as_identifier().cloned())
        }),
        _ => None,
    }
}

pub(super) fn read_node_method_value(
    node: &MacroNode,
    name: &str,
    _arguments: &[MacroValue],
    span: Span,
) -> MacroResult<MacroValue> {
    let collection = |items: Vec<MacroNode>| {
        Ok(MacroValue::Array(
            items.into_iter().map(MacroValue::Node).collect(),
        ))
    };
    match node {
        MacroNode::Statement(statement) => match (&statement.kind, name) {
            (StatementKind::Class(class), "getExpression" | "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(class.name.clone())))
            }
            (StatementKind::Class(class), "getMembers") => collection(
                class
                    .members
                    .iter()
                    .cloned()
                    .map(MacroNode::ClassMember)
                    .collect(),
            ),
            (StatementKind::Class(class), "getTypeParameters") => collection(
                class
                    .type_parameters
                    .iter()
                    .map(|tp| {
                        MacroNode::Type(Box::new(TypeNode {
                            span: tp.span,
                            kind: TypeNodeKind::Named {
                                name: tp.name.clone(),
                                arguments: Vec::new(),
                            },
                        }))
                    })
                    .collect(),
            ),
            (StatementKind::Class(class), "getAnnotations") => collection(
                class
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Class(class), "getExtends") => Ok(class
                .extends
                .as_ref()
                .map(|heritage| match heritage {
                    ClassHeritage::Type(t) => {
                        MacroValue::Node(MacroNode::Type(Box::new(t.clone())))
                    }
                    ClassHeritage::Expression(e) => {
                        MacroValue::Node(MacroNode::Expression(Box::new(e.clone())))
                    }
                })
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Interface(interface), "getIdentifier") => Ok(MacroValue::Node(
                MacroNode::Identifier(interface.name.clone()),
            )),
            (StatementKind::Interface(interface), "getMembers") => collection(
                interface
                    .members
                    .iter()
                    .cloned()
                    .map(MacroNode::InterfaceMember)
                    .collect(),
            ),
            (StatementKind::Interface(interface), "getExtends") => collection(
                interface
                    .extends
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            (StatementKind::Interface(interface), "getAnnotations") => collection(
                interface
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Enum(decl), "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(decl.name.clone())))
            }
            (StatementKind::Enum(decl), "getMembers") => collection(
                decl.members
                    .iter()
                    .cloned()
                    .map(|m| {
                        MacroNode::Statement(Box::new(Statement {
                            span: m.span,
                            kind: StatementKind::Enum(EnumDeclaration {
                                span: m.span,
                                annotations: Vec::new(),
                                name: m.name.clone(),
                                type_parameters: Vec::new(),
                                members: vec![m],
                            }),
                        }))
                    })
                    .collect(),
            ),
            (StatementKind::Function(function), "getIdentifier") => Ok(MacroValue::Node(
                MacroNode::Identifier(function.name.clone()),
            )),
            (StatementKind::Function(function), "getParameters") => collection(
                function
                    .parameters
                    .iter()
                    .cloned()
                    .map(MacroNode::Parameter)
                    .collect(),
            ),
            (StatementKind::Function(function), "getReturnType") => Ok(function
                .return_type
                .clone()
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Function(function), "getBody") => Ok(MacroValue::Node(
                MacroNode::Statement(Box::new(Statement {
                    span: function.body.span,
                    kind: StatementKind::Block(function.body.clone()),
                })),
            )),
            (StatementKind::Function(function), "getAnnotations") => collection(
                function
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Macro(macro_declaration), "getIdentifier") => Ok(MacroValue::Node(
                MacroNode::Identifier(macro_declaration.name.clone()),
            )),
            (StatementKind::Macro(macro_declaration), "getParameters") => collection(
                macro_declaration
                    .parameters
                    .iter()
                    .cloned()
                    .map(MacroNode::Parameter)
                    .collect(),
            ),
            (StatementKind::Macro(macro_declaration), "getReturnType") => Ok(macro_declaration
                .return_type
                .clone()
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Macro(macro_declaration), "getBody") => {
                Ok(block_as_statement(&macro_declaration.body))
            }
            (StatementKind::Macro(macro_declaration), "getAnnotations") => collection(
                macro_declaration
                    .annotations
                    .iter()
                    .cloned()
                    .map(MacroNode::Annotation)
                    .collect(),
            ),
            (StatementKind::Block(block), "getStatements") => collection(
                block
                    .statements
                    .iter()
                    .cloned()
                    .map(|s| MacroNode::Statement(Box::new(s)))
                    .collect(),
            ),
            (StatementKind::Variable(variable), "getPattern") => Ok(variable
                .declarations
                .first()
                .map(|d| {
                    MacroValue::Node(MacroNode::Identifier(
                        d.pattern
                            .as_identifier()
                            .cloned()
                            .unwrap_or_else(|| Identifier::new(variable.span, "")),
                    ))
                })
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Variable(variable), "getType") => Ok(variable
                .declarations
                .first()
                .and_then(|d| d.type_node.as_ref())
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t.clone()))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Variable(variable), "getInitializer") => Ok(variable
                .declarations
                .first()
                .and_then(|d| d.initializer.as_ref())
                .map(|e| MacroValue::Node(MacroNode::Expression(Box::new(e.clone()))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Variable(variable), "getVariableKind") => Ok(MacroValue::String(
                if variable.kind == VariableKind::Const {
                    "VariableKind.Const"
                } else {
                    "VariableKind.Let"
                }
                .to_owned(),
            )),
            (StatementKind::Expression(expr), "getExpression") => Ok(MacroValue::Node(
                MacroNode::Expression(Box::new(expr.expression.clone())),
            )),
            (StatementKind::Return(ret), "getValue") => Ok(ret
                .argument
                .as_ref()
                .map(|e| MacroValue::Node(MacroNode::Expression(Box::new(e.clone()))))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::If(branch), "getCondition") => Ok(MacroValue::Node(
                MacroNode::Expression(Box::new(branch.condition.clone())),
            )),
            (StatementKind::If(branch), "getThenBranch") => Ok(MacroValue::Node(
                MacroNode::Statement(branch.then_branch.clone()),
            )),
            (StatementKind::If(branch), "getElseBranch") => Ok(branch
                .else_branch
                .as_ref()
                .map(|s| MacroValue::Node(MacroNode::Statement(s.clone())))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::While(loop_statement), "getCondition") => Ok(MacroValue::Node(
                MacroNode::Expression(Box::new(loop_statement.condition.clone())),
            )),
            (StatementKind::While(loop_statement), "getBody") => Ok(MacroValue::Node(
                MacroNode::Statement(loop_statement.body.clone()),
            )),
            (StatementKind::Import(import), "getFrom") => {
                Ok(MacroValue::String(import.source.value.clone()))
            }
            (StatementKind::Import(import), "getDefaultImport") => Ok(import
                .default_import
                .clone()
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Import(import), "getNamespaceImport") => Ok(import
                .namespace_import
                .clone()
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or(MacroValue::Undefined)),
            (StatementKind::Import(import), "getSpecifiers") => collection(
                import
                    .named_imports
                    .iter()
                    .cloned()
                    .map(|s| {
                        MacroNode::Statement(Box::new(Statement {
                            span: s.span,
                            kind: StatementKind::Import(ImportDeclaration {
                                span: s.span,
                                annotations: Vec::new(),
                                is_type_only: false,
                                default_import: None,
                                namespace_import: None,
                                named_imports: vec![s],
                                source: StringLiteral {
                                    span: Span::empty(0),
                                    value: String::new(),
                                },
                            }),
                        }))
                    })
                    .collect(),
            ),
            _ => read_statement_member(
                span,
                &Statement {
                    span: statement.span,
                    kind: statement.kind.clone(),
                },
                name,
            )
            .map_err(|_| {
                MacroError::new(
                    span,
                    "macro-execution",
                    format!("unknown AST node method `{name}`"),
                )
            }),
        },
        MacroNode::Expression(expression) => match (&expression.kind, name) {
            (ExpressionKind::Call { callee, .. }, "getCallee") => {
                Ok(MacroValue::Node(MacroNode::Expression(callee.clone())))
            }
            (
                ExpressionKind::Call {
                    arguments: args, ..
                },
                "getArguments",
            ) => collection(
                args.iter()
                    .filter_map(|a| match a {
                        CallArgument::Expression(e) => {
                            Some(MacroNode::Expression(Box::new(e.clone())))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            (ExpressionKind::Call { type_arguments, .. }, "getTypeArguments") => collection(
                type_arguments
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            (ExpressionKind::Member { object, .. }, "getObject" | "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(object.clone())))
            }
            (ExpressionKind::Member { property, .. }, "getProperty" | "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(property.clone())))
            }
            (ExpressionKind::Index { object, .. }, "getObject") => {
                Ok(MacroValue::Node(MacroNode::Expression(object.clone())))
            }
            (ExpressionKind::Index { index, .. }, "getIndex") => {
                Ok(MacroValue::Node(MacroNode::Expression(index.clone())))
            }
            (ExpressionKind::Binary { left, .. }, "getLeft") => {
                Ok(MacroValue::Node(MacroNode::Expression(left.clone())))
            }
            (ExpressionKind::Binary { right, .. }, "getRight") => {
                Ok(MacroValue::Node(MacroNode::Expression(right.clone())))
            }
            (ExpressionKind::Assignment { target, .. }, "getTarget") => {
                Ok(MacroValue::Node(MacroNode::Expression(target.clone())))
            }
            (ExpressionKind::Assignment { value, .. }, "getValue") => {
                Ok(MacroValue::Node(MacroNode::Expression(value.clone())))
            }
            (ExpressionKind::Conditional { condition, .. }, "getCondition") => {
                Ok(MacroValue::Node(MacroNode::Expression(condition.clone())))
            }
            (ExpressionKind::Conditional { when_true, .. }, "getThen") => {
                Ok(MacroValue::Node(MacroNode::Expression(when_true.clone())))
            }
            (ExpressionKind::Conditional { when_false, .. }, "getElse") => {
                Ok(MacroValue::Node(MacroNode::Expression(when_false.clone())))
            }
            (ExpressionKind::ArrayLiteral(elements), "getElements") => collection(
                elements
                    .iter()
                    .filter_map(|e| match e {
                        ArrayElement::Expression(e) => {
                            Some(MacroNode::Expression(Box::new(e.clone())))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            (ExpressionKind::Identifier(id), "getIdentifier" | "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Identifier(id.clone())))
            }
            (
                ExpressionKind::As {
                    expression: inner, ..
                },
                "getExpression",
            ) => Ok(MacroValue::Node(MacroNode::Expression(inner.clone()))),
            (ExpressionKind::As { type_node, .. }, "getType" | "getTypeNode") => Ok(
                MacroValue::Node(MacroNode::Type(Box::new(type_node.clone()))),
            ),
            (ExpressionKind::InstanceOf { value, .. }, "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(value.clone())))
            }
            (ExpressionKind::InstanceOf { type_node, .. }, "getType" | "getTypeNode") => Ok(
                MacroValue::Node(MacroNode::Type(Box::new(type_node.clone()))),
            ),
            (ExpressionKind::Unary { operand, .. }, "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(operand.clone())))
            }
            (ExpressionKind::Update { operand, .. }, "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(operand.clone())))
            }
            (ExpressionKind::Parenthesized(inner), "getExpression") => {
                Ok(MacroValue::Node(MacroNode::Expression(inner.clone())))
            }
            (ExpressionKind::This, "toString") => Ok(MacroValue::String("this".to_owned())),
            (ExpressionKind::Super, "toString") => Ok(MacroValue::String("super".to_owned())),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Type(type_node) => match (&type_node.kind, name) {
            (TypeNodeKind::Named { arguments, .. }, "getTypeArguments") => collection(
                arguments
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            (TypeNodeKind::Named { name: id, .. }, "getTarget" | "getIdentifier") => {
                Ok(MacroValue::Node(MacroNode::Identifier(id.clone())))
            }
            (TypeNodeKind::Array(_) | TypeNodeKind::Readonly(_), "getElementType") => {
                Ok(MacroValue::String(node_to_source(node)))
            }
            (
                TypeNodeKind::Union(types)
                | TypeNodeKind::Intersection(types)
                | TypeNodeKind::Tuple(types),
                "getTypes" | "getElements",
            ) => collection(
                types
                    .iter()
                    .cloned()
                    .map(|t| MacroNode::Type(Box::new(t)))
                    .collect(),
            ),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::ClassMember(member) => match name {
            "getIdentifier" | "getName" => Ok(node_identifier(node)
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or_else(|| MacroValue::String(String::new()))),
            _ => read_class_member(span, member, name),
        },
        MacroNode::InterfaceMember(_member) => match name {
            "getIdentifier" | "getName" => Ok(node_identifier(node)
                .map(|id| MacroValue::Node(MacroNode::Identifier(id)))
                .unwrap_or_else(|| MacroValue::String(String::new()))),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Parameter(parameter) => match name {
            "getPattern" => Ok(MacroValue::Node(MacroNode::Identifier(
                parameter
                    .pattern
                    .as_identifier()
                    .cloned()
                    .unwrap_or_else(|| Identifier::new(parameter.span, "")),
            ))),
            "getType" => Ok(parameter
                .type_node
                .clone()
                .map(|t| MacroValue::Node(MacroNode::Type(Box::new(t))))
                .unwrap_or(MacroValue::Undefined)),
            "getDefaultValue" => Ok(parameter
                .default_value
                .clone()
                .map(|e| MacroValue::Node(MacroNode::Expression(Box::new(e))))
                .unwrap_or(MacroValue::Undefined)),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Annotation(annotation) => match name {
            "getExpression" => Ok(MacroValue::Node(MacroNode::Identifier(
                annotation
                    .name
                    .segments
                    .last()
                    .cloned()
                    .unwrap_or_else(|| Identifier::new(annotation.span, "")),
            ))),
            "getArguments" => collection(
                annotation
                    .arguments
                    .iter()
                    .filter_map(|a| match a {
                        AnnotationArgument::Expression(e) => {
                            Some(MacroNode::Expression(Box::new(e.clone())))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Import(import) => match name {
            "getFrom" => Ok(MacroValue::String(import.source.value.clone())),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::SourceFile(file) => match name {
            "getStatements" => collection(
                file.statements
                    .iter()
                    .cloned()
                    .map(|s| MacroNode::Statement(Box::new(s)))
                    .collect(),
            ),
            _ => Ok(MacroValue::String(node_to_source(node))),
        },
        MacroNode::Identifier(id) => match name {
            "getName" => Ok(MacroValue::String(id.name.clone())),
            _ => Ok(MacroValue::String(id.name.clone())),
        },
        MacroNode::Pattern(pattern) => Ok(MacroValue::String(pattern_to_source(pattern))),
    }
}

pub(super) fn mutate_node(
    node: &MacroNode,
    name: &str,
    arguments: &[MacroValue],
    span: Span,
) -> MacroResult<MacroNode> {
    let mut node = node.clone();
    let string_arg = || {
        arguments.first().and_then(|value| match value {
            MacroValue::String(text) => Some(text.clone()),
            _ => None,
        })
    };
    let node_arg = || {
        arguments.first().cloned().and_then(|value| match value {
            MacroValue::Node(n) => Some(n),
            _ => None,
        })
    };
    match (&mut node, name) {
        (MacroNode::Identifier(id), "setName") | (MacroNode::Identifier(id), "setValue") => {
            if let Some(text) = string_arg() {
                id.name = text;
            }
        }
        (MacroNode::Statement(statement), "setName") => match &mut statement.kind {
            StatementKind::Class(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Interface(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Enum(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Function(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::Macro(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            StatementKind::TypeAlias(d) => {
                if let Some(t) = string_arg() {
                    d.name.name = t;
                }
            }
            _ => {}
        },
        (MacroNode::Statement(statement), "setType") => {
            if let StatementKind::TypeAlias(a) = &mut statement.kind {
                if let Some(MacroNode::Type(t)) = node_arg() {
                    a.body = TypeAliasBody::Alias(*t);
                }
            }
        }
        (MacroNode::Statement(statement), "setIdentifier") => {
            if let (Some(MacroNode::Identifier(id)), StatementKind::Class(c)) =
                (node_arg(), &mut statement.kind)
            {
                c.name = id;
            }
        }
        (MacroNode::Statement(statement), "setExpression") => match &mut statement.kind {
            StatementKind::Expression(e) => {
                if let Some(MacroNode::Expression(x)) = node_arg() {
                    e.expression = *x;
                }
            }
            StatementKind::Return(r) => {
                if let Some(MacroNode::Expression(x)) = node_arg() {
                    r.argument = Some(*x);
                }
            }
            _ => {}
        },
        (MacroNode::Statement(statement), "setCondition") => {
            if let (Some(MacroNode::Expression(x)), StatementKind::If(i)) =
                (node_arg(), &mut statement.kind)
            {
                i.condition = *x;
            }
        }
        (MacroNode::Statement(statement), "setThenBranch") => {
            if let (Some(MacroNode::Statement(x)), StatementKind::If(i)) =
                (node_arg(), &mut statement.kind)
            {
                i.then_branch = x;
            }
        }
        (MacroNode::Statement(statement), "setFunctionBody") => {
            let _ = statement;
        }
        (MacroNode::Expression(expression), "setValue") => {
            let value = arguments.first().cloned().unwrap_or(MacroValue::Undefined);
            match &mut expression.kind {
                ExpressionKind::IntLiteral(text) => {
                    if let MacroValue::Int(n) = value {
                        *text = n.to_string();
                    }
                }
                ExpressionKind::FloatLiteral(text) => {
                    if let MacroValue::Float(n) = value {
                        *text = format_number(n);
                    }
                }
                ExpressionKind::StringLiteral(s) => {
                    if let MacroValue::String(t) = value {
                        s.value = t;
                    }
                }
                ExpressionKind::BooleanLiteral(b) => *b = truthy(&value),
                ExpressionKind::Identifier(id) => {
                    if let MacroValue::String(t) = value {
                        id.name = t;
                    }
                }
                _ => {}
            }
        }
        (MacroNode::Expression(expression), "setCallee") => {
            if let (Some(MacroNode::Expression(x)), ExpressionKind::Call { callee, .. }) =
                (node_arg(), &mut expression.kind)
            {
                *callee = x;
            }
        }
        (MacroNode::Expression(expression), "setExpression") => match &mut expression.kind {
            ExpressionKind::Await(inner) | ExpressionKind::Parenthesized(inner) => {
                if let Some(MacroNode::Expression(x)) = node_arg() {
                    *inner = x;
                }
            }
            _ => {}
        },
        (MacroNode::Type(type_node), "setTarget") => {
            if let (Some(MacroNode::Identifier(x)), TypeNodeKind::Named { name, .. }) =
                (node_arg(), &mut type_node.kind)
            {
                *name = x;
            }
        }
        (MacroNode::Type(type_node), "setTypeArguments") => {
            if let (Some(MacroValue::Array(values)), TypeNodeKind::Named { arguments, .. }) =
                (arguments.first().cloned(), &mut type_node.kind)
            {
                arguments.clear();
                for value in values.snapshot().iter() {
                    if let MacroValue::Node(MacroNode::Type(t)) = value {
                        arguments.push((**t).clone());
                    }
                }
            }
        }
        (MacroNode::ClassMember(member), "setName") => {
            if let Some(text) = string_arg() {
                if let Some(id) = node_identifier(&MacroNode::ClassMember(member.clone())) {
                    let _ = id;
                    match &mut member.kind {
                        ClassMemberKind::Field(f) => {
                            if let MemberName::Identifier(id) = &mut f.name {
                                id.name = text;
                            }
                        }
                        ClassMemberKind::Method(m) => {
                            if let MemberName::Identifier(id) = &mut m.name {
                                id.name = text;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {
            let _ = span;
        }
    }
    Ok(node)
}

pub(super) fn node_span(node: &MacroNode) -> Span {
    match node {
        MacroNode::SourceFile(file) => file.span,
        MacroNode::Statement(statement) => statement.span,
        MacroNode::Import(import) => import.span,
        MacroNode::Type(type_node) => type_node.span,
        MacroNode::Expression(expression) => expression.span,
        MacroNode::Pattern(pattern) => pattern.span,
        MacroNode::Identifier(identifier) => identifier.span,
        MacroNode::Annotation(annotation) => annotation.span,
        MacroNode::ClassMember(member) => member.span,
        MacroNode::InterfaceMember(member) => member.span,
        MacroNode::Parameter(parameter) => parameter.span,
    }
}
