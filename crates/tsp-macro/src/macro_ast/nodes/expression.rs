//! Closed state, typed children, operators and source rendering shared by the
//! concrete operator and access expression nodes.

use super::super::core::NodeState;
use super::super::{AstError, AstNode, AstNodeKind, NodeOperations, RuntimeValue};
use super::array_literal::ArrayLiteralData;
use super::arrow_function_expression::ArrowFunctionData;
use super::await_expression::AwaitExpressionData;
use super::generator_function_expression::GeneratorFunctionData;
use super::identifier::IdentifierChild;
use super::import_expression::ImportExpressionData;
use super::match_expression::MatchExpressionData;
use super::statement::BlockChild;
use super::template_literal::TemplateLiteralData;
use super::try_expression::TryExpressionData;
use super::type_node::{children_value, ExpressionChild, TypeChild};
use super::yield_expression::YieldExpressionData;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

pub(in crate::macro_ast) const PREC_ASSIGNMENT: u8 = 1;
const PREC_CONDITIONAL: u8 = 2;
const PREC_EQUALITY: u8 = 9;
const PREC_RELATIONAL: u8 = 10;
const PREC_SHIFT: u8 = 11;
const PREC_ADDITIVE: u8 = 12;
const PREC_MULTIPLICATIVE: u8 = 13;
const PREC_EXPONENT: u8 = 14;
pub(in crate::macro_ast) const PREC_UNARY: u8 = 15;
const PREC_UPDATE: u8 = 17;
const PREC_MEMBER: u8 = 18;
pub(in crate::macro_ast) const PREC_CALL: u8 = 19;
pub(in crate::macro_ast) const PREC_PRIMARY: u8 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum UnaryOperatorValue {
    Positive = 0,
    Negation = 1,
    LogicalNot = 2,
    BitwiseNot = 3,
}

impl UnaryOperatorValue {
    fn symbol(self) -> &'static str {
        match self {
            Self::Positive => "+",
            Self::Negation => "-",
            Self::LogicalNot => "!",
            Self::BitwiseNot => "~",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum UpdateOperatorValue {
    Increment = 0,
    Decrement = 1,
}

impl UpdateOperatorValue {
    fn symbol(self) -> &'static str {
        match self {
            Self::Increment => "++",
            Self::Decrement => "--",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum BinaryOperatorValue {
    Equal = 0,
    NotEqual = 1,
}

impl BinaryOperatorValue {
    fn symbol(self, is_strict: bool) -> &'static str {
        match (self, is_strict) {
            (Self::Equal, false) => "==",
            (Self::Equal, true) => "===",
            (Self::NotEqual, false) => "!=",
            (Self::NotEqual, true) => "!==",
        }
    }
}

/// Binary operators that are present in the syntax AST but intentionally are
/// not part of the public `std/ast BinaryOperator` enum. Keeping these source
/// nodes structured preserves both operands for canonical rendering and
/// clone detachment without expanding the public contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum SourceBinaryOperator {
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Exponent,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    LogicalAnd,
    LogicalOr,
    NullishCoalescing,
}

impl SourceBinaryOperator {
    fn symbol(self) -> &'static str {
        match self {
            Self::LessThan => "<",
            Self::LessThanOrEqual => "<=",
            Self::GreaterThan => ">",
            Self::GreaterThanOrEqual => ">=",
            Self::ShiftLeft => "<<",
            Self::ShiftRight => ">>",
            Self::ShiftRightUnsigned => ">>>",
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Remainder => "%",
            Self::Exponent => "**",
            Self::BitwiseAnd => "&",
            Self::BitwiseOr => "|",
            Self::BitwiseXor => "^",
            Self::LogicalAnd => "&&",
            Self::LogicalOr => "||",
            Self::NullishCoalescing => "??",
        }
    }

    fn precedence(self) -> u8 {
        match self {
            Self::NullishCoalescing => 3,
            Self::LogicalOr => 4,
            Self::LogicalAnd => 5,
            Self::BitwiseOr => 6,
            Self::BitwiseXor => 7,
            Self::BitwiseAnd => 8,
            Self::LessThan
            | Self::LessThanOrEqual
            | Self::GreaterThan
            | Self::GreaterThanOrEqual => PREC_RELATIONAL,
            Self::ShiftLeft | Self::ShiftRight | Self::ShiftRightUnsigned => PREC_SHIFT,
            Self::Add | Self::Subtract => PREC_ADDITIVE,
            Self::Multiply | Self::Divide | Self::Remainder => PREC_MULTIPLICATIVE,
            Self::Exponent => PREC_EXPONENT,
        }
    }

    fn is_right_associative(self) -> bool {
        matches!(self, Self::Exponent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::macro_ast) enum AssignmentOperatorValue {
    Assign = 0,
    AddAssign = 1,
    SubtractAssign = 2,
    MultiplyAssign = 3,
    DivideAssign = 4,
    RemainderAssign = 5,
    ExponentiateAssign = 6,
    LogicalAndAssign = 7,
    LogicalOrAssign = 8,
    NullishAssign = 9,
    BitwiseAndAssign = 10,
    BitwiseOrAssign = 11,
    BitwiseXorAssign = 12,
    ShiftLeftAssign = 13,
    ShiftRightAssign = 14,
    UnsignedShiftRightAssign = 15,
}

impl AssignmentOperatorValue {
    fn symbol(self) -> &'static str {
        match self {
            Self::Assign => "=",
            Self::AddAssign => "+=",
            Self::SubtractAssign => "-=",
            Self::MultiplyAssign => "*=",
            Self::DivideAssign => "/=",
            Self::RemainderAssign => "%=",
            Self::ExponentiateAssign => "**=",
            Self::LogicalAndAssign => "&&=",
            Self::LogicalOrAssign => "||=",
            Self::NullishAssign => "??=",
            Self::BitwiseAndAssign => "&=",
            Self::BitwiseOrAssign => "|=",
            Self::BitwiseXorAssign => "^=",
            Self::ShiftLeftAssign => "<<=",
            Self::ShiftRightAssign => ">>=",
            Self::UnsignedShiftRightAssign => ">>>=",
        }
    }
}

fn enum_value(operation: &str, name: &str, value: &RuntimeValue) -> Result<i64, AstError> {
    let RuntimeValue::Int(value) = value else {
        return Err(AstError::invalid(operation, format!("expected {name}")));
    };
    Ok(*value)
}

pub(in crate::macro_ast) fn unary_operator(
    operation: &str,
    value: &RuntimeValue,
) -> Result<UnaryOperatorValue, AstError> {
    match enum_value(operation, "UnaryOperator", value)? {
        0 => Ok(UnaryOperatorValue::Positive),
        1 => Ok(UnaryOperatorValue::Negation),
        2 => Ok(UnaryOperatorValue::LogicalNot),
        3 => Ok(UnaryOperatorValue::BitwiseNot),
        _ => Err(AstError::invalid(operation, "expected UnaryOperator")),
    }
}

pub(in crate::macro_ast) fn update_operator(
    operation: &str,
    value: &RuntimeValue,
) -> Result<UpdateOperatorValue, AstError> {
    match enum_value(operation, "UpdateOperator", value)? {
        0 => Ok(UpdateOperatorValue::Increment),
        1 => Ok(UpdateOperatorValue::Decrement),
        _ => Err(AstError::invalid(operation, "expected UpdateOperator")),
    }
}

pub(in crate::macro_ast) fn binary_operator(
    operation: &str,
    value: &RuntimeValue,
) -> Result<BinaryOperatorValue, AstError> {
    match enum_value(operation, "BinaryOperator", value)? {
        0 => Ok(BinaryOperatorValue::Equal),
        1 => Ok(BinaryOperatorValue::NotEqual),
        _ => Err(AstError::invalid(operation, "expected BinaryOperator")),
    }
}

pub(in crate::macro_ast) fn assignment_operator(
    operation: &str,
    value: &RuntimeValue,
) -> Result<AssignmentOperatorValue, AstError> {
    match enum_value(operation, "AssignmentOperator", value)? {
        0 => Ok(AssignmentOperatorValue::Assign),
        1 => Ok(AssignmentOperatorValue::AddAssign),
        2 => Ok(AssignmentOperatorValue::SubtractAssign),
        3 => Ok(AssignmentOperatorValue::MultiplyAssign),
        4 => Ok(AssignmentOperatorValue::DivideAssign),
        5 => Ok(AssignmentOperatorValue::RemainderAssign),
        6 => Ok(AssignmentOperatorValue::ExponentiateAssign),
        7 => Ok(AssignmentOperatorValue::LogicalAndAssign),
        8 => Ok(AssignmentOperatorValue::LogicalOrAssign),
        9 => Ok(AssignmentOperatorValue::NullishAssign),
        10 => Ok(AssignmentOperatorValue::BitwiseAndAssign),
        11 => Ok(AssignmentOperatorValue::BitwiseOrAssign),
        12 => Ok(AssignmentOperatorValue::BitwiseXorAssign),
        13 => Ok(AssignmentOperatorValue::ShiftLeftAssign),
        14 => Ok(AssignmentOperatorValue::ShiftRightAssign),
        15 => Ok(AssignmentOperatorValue::UnsignedShiftRightAssign),
        _ => Err(AstError::invalid(operation, "expected AssignmentOperator")),
    }
}

pub(in crate::macro_ast) fn expression_list(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Vec<ExpressionChild>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(Vec::new()),
        Some(RuntimeValue::Array(items)) => items
            .borrow()
            .iter()
            .map(|value| ExpressionChild::parse(operation, value))
            .collect(),
        Some(_) => Err(AstError::invalid(
            operation,
            "expected Expression[] or undefined",
        )),
    }
}

pub(in crate::macro_ast) fn expression_children_value(
    children: &[ExpressionChild],
) -> RuntimeValue {
    children_value(children.iter().map(|child| child.handle()))
}

#[derive(Clone, Debug)]
pub(in crate::macro_ast) enum ExpressionData {
    Parenthesized {
        expression: ExpressionChild,
    },
    Unary {
        operator: UnaryOperatorValue,
        expression: ExpressionChild,
    },
    Update {
        operator: UpdateOperatorValue,
        expression: ExpressionChild,
        is_prefix: bool,
    },
    Binary {
        left: ExpressionChild,
        operator: BinaryOperatorValue,
        right: ExpressionChild,
        is_strict: bool,
    },
    SourceBinary {
        left: ExpressionChild,
        operator: SourceBinaryOperator,
        right: ExpressionChild,
    },
    Assignment {
        target: ExpressionChild,
        operator: AssignmentOperatorValue,
        value: ExpressionChild,
    },
    Conditional {
        condition: ExpressionChild,
        then_expression: ExpressionChild,
        else_expression: ExpressionChild,
    },
    InstanceOf {
        expression: ExpressionChild,
        type_node: TypeChild,
    },
    As {
        expression: ExpressionChild,
        type_node: TypeChild,
    },
    Member {
        object: ExpressionChild,
        identifier: IdentifierChild,
        is_optional: bool,
    },
    Index {
        object: ExpressionChild,
        index: ExpressionChild,
        is_optional: bool,
    },
    Call {
        callee: ExpressionChild,
        arguments: Vec<ExpressionChild>,
        type_arguments: Vec<TypeChild>,
        is_optional: bool,
        is_new: bool,
        trailing_closure: Option<BlockChild>,
    },
    Spread {
        expression: ExpressionChild,
    },
    ArrayLiteral(ArrayLiteralData),
    TemplateLiteral(TemplateLiteralData),
    ArrowFunction(ArrowFunctionData),
    GeneratorFunction(GeneratorFunctionData),
    MatchExpression(MatchExpressionData),
    TryExpression(TryExpressionData),
    Await(AwaitExpressionData),
    Yield(YieldExpressionData),
    Import(ImportExpressionData),
    This,
    Super,
}

impl ExpressionData {
    pub(in crate::macro_ast) fn precedence(&self) -> u8 {
        match self {
            Self::Assignment { .. } => PREC_ASSIGNMENT,
            Self::Conditional { .. } => PREC_CONDITIONAL,
            Self::Binary { .. } => PREC_EQUALITY,
            Self::SourceBinary { operator, .. } => operator.precedence(),
            Self::InstanceOf { .. } | Self::As { .. } => PREC_RELATIONAL,
            Self::Unary { .. } | Self::Spread { .. } => PREC_UNARY,
            Self::Await(_) => PREC_UNARY,
            Self::Update { .. } => PREC_UPDATE,
            Self::Member { .. } | Self::Index { .. } => PREC_MEMBER,
            Self::Call { .. } => PREC_CALL,
            Self::TemplateLiteral(template) => template.precedence(),
            Self::ArrowFunction(_) | Self::Yield(_) => PREC_ASSIGNMENT,
            Self::Parenthesized { .. }
            | Self::ArrayLiteral(_)
            | Self::GeneratorFunction(_)
            | Self::MatchExpression(_)
            | Self::TryExpression(_)
            | Self::Import(_)
            | Self::This
            | Self::Super => PREC_PRIMARY,
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        match self {
            Self::Parenthesized { expression } => format!("({})", expression.render()),
            Self::Unary {
                operator,
                expression,
            } => {
                let symbol = operator.symbol();
                let operand = expression.render_at(PREC_UNARY);
                if matches!(
                    operator,
                    UnaryOperatorValue::Positive | UnaryOperatorValue::Negation
                ) && operand.starts_with(symbol)
                {
                    format!("{symbol} {operand}")
                } else {
                    format!("{symbol}{operand}")
                }
            }
            Self::Update {
                operator,
                expression,
                is_prefix,
            } => {
                let operand = expression.render_at(PREC_UPDATE);
                if *is_prefix {
                    format!("{}{operand}", operator.symbol())
                } else {
                    format!("{operand}{}", operator.symbol())
                }
            }
            Self::Binary {
                left,
                operator,
                right,
                is_strict,
            } => format!(
                "{} {} {}",
                left.render_at(PREC_EQUALITY),
                operator.symbol(*is_strict),
                right.render_at(PREC_EQUALITY + 1)
            ),
            Self::SourceBinary {
                left,
                operator,
                right,
            } => {
                let precedence = operator.precedence();
                let (left_minimum, right_minimum) = if operator.is_right_associative() {
                    (precedence + 1, precedence)
                } else {
                    (precedence, precedence + 1)
                };
                format!(
                    "{} {} {}",
                    left.render_at(left_minimum),
                    operator.symbol(),
                    right.render_at(right_minimum)
                )
            }
            Self::Assignment {
                target,
                operator,
                value,
            } => format!(
                "{} {} {}",
                target.render_at(PREC_CONDITIONAL + 1),
                operator.symbol(),
                value.render_at(PREC_ASSIGNMENT)
            ),
            Self::Conditional {
                condition,
                then_expression,
                else_expression,
            } => format!(
                "{} ? {} : {}",
                condition.render_at(PREC_CONDITIONAL + 1),
                then_expression.render_at(PREC_ASSIGNMENT),
                else_expression.render_at(PREC_ASSIGNMENT)
            ),
            Self::InstanceOf {
                expression,
                type_node,
            } => format!(
                "{} instanceof {}",
                expression.render_at(PREC_RELATIONAL),
                type_node.render()
            ),
            Self::As {
                expression,
                type_node,
            } => format!(
                "{} as {}",
                expression.render_at(PREC_RELATIONAL),
                type_node.render()
            ),
            Self::Member {
                object,
                identifier,
                is_optional,
            } => format!(
                "{}{}{}",
                object.render_at(PREC_MEMBER),
                if *is_optional { "?." } else { "." },
                identifier.render()
            ),
            Self::Index {
                object,
                index,
                is_optional,
            } => format!(
                "{}{}[{}]",
                object.render_at(PREC_MEMBER),
                if *is_optional { "?." } else { "" },
                index.render()
            ),
            Self::Call {
                callee,
                arguments,
                type_arguments,
                is_optional,
                is_new,
                trailing_closure,
            } => {
                let mut rendered = String::new();
                if *is_new {
                    rendered.push_str("new ");
                }
                rendered.push_str(&callee.render_at(PREC_MEMBER));
                if *is_optional {
                    rendered.push_str("?.");
                }
                if !type_arguments.is_empty() {
                    rendered.push('<');
                    rendered.push_str(
                        &type_arguments
                            .iter()
                            .map(TypeChild::render)
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                    rendered.push('>');
                }
                rendered.push('(');
                rendered.push_str(
                    &arguments
                        .iter()
                        .map(ExpressionChild::render)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                rendered.push(')');
                if let Some(trailing_closure) = trailing_closure {
                    rendered.push(' ');
                    rendered.push_str(&trailing_closure.render());
                }
                rendered
            }
            Self::Spread { expression } => format!("...{}", expression.render()),
            Self::ArrayLiteral(data) => data.render(),
            Self::TemplateLiteral(data) => data.render(),
            Self::ArrowFunction(data) => data.render(),
            Self::GeneratorFunction(data) => data.render(),
            Self::MatchExpression(data) => data.render(),
            Self::TryExpression(data) => data.render(),
            Self::Await(data) => data.render(),
            Self::Yield(data) => data.render(),
            Self::Import(data) => data.render(),
            Self::This => "this".into(),
            Self::Super => "super".into(),
        }
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        match self {
            Self::Parenthesized { expression } | Self::Spread { expression } => {
                expression.detach();
            }
            Self::Unary { expression, .. } => expression.detach(),
            Self::Update { expression, .. } => expression.detach(),
            Self::Binary { left, right, .. } | Self::SourceBinary { left, right, .. } => {
                left.detach();
                right.detach();
            }
            Self::Assignment { target, value, .. } => {
                target.detach();
                value.detach();
            }
            Self::Conditional {
                condition,
                then_expression,
                else_expression,
            } => {
                condition.detach();
                then_expression.detach();
                else_expression.detach();
            }
            Self::InstanceOf {
                expression,
                type_node,
            }
            | Self::As {
                expression,
                type_node,
            } => {
                expression.detach();
                type_node.detach();
            }
            Self::Member {
                object, identifier, ..
            } => {
                object.detach();
                identifier.detach();
            }
            Self::Index { object, index, .. } => {
                object.detach();
                index.detach();
            }
            Self::Call {
                callee,
                arguments,
                type_arguments,
                trailing_closure,
                ..
            } => {
                callee.detach();
                for argument in arguments {
                    argument.detach();
                }
                for argument in type_arguments {
                    argument.detach();
                }
                if let Some(trailing_closure) = trailing_closure {
                    trailing_closure.detach();
                }
            }
            Self::ArrayLiteral(data) => data.detach(),
            Self::TemplateLiteral(data) => data.detach(),
            Self::ArrowFunction(data) => data.detach(),
            Self::GeneratorFunction(data) => data.detach(),
            Self::MatchExpression(data) => data.detach(),
            Self::TryExpression(data) => data.detach(),
            Self::Await(data) => data.detach(),
            Self::Yield(data) => data.detach(),
            Self::Import(_) => {}
            Self::This | Self::Super => {}
        }
    }
}

pub(in crate::macro_ast) fn expression_precedence(node: &AstNode) -> Option<u8> {
    match &node.state {
        NodeState::Expression(data) => Some(data.precedence()),
        NodeState::Quote(data) => Some(data.precedence()),
        _ => None,
    }
}

pub(in crate::macro_ast) fn render_expression_at(node: &AstNode, minimum: u8) -> String {
    match expression_precedence(node) {
        Some(precedence) if precedence < minimum => format!("({})", node.render()),
        _ => node.render(),
    }
}

pub(in crate::macro_ast) fn is_expression_kind(kind: AstNodeKind) -> bool {
    matches!(
        kind,
        AstNodeKind::Expression
            | AstNodeKind::Literal
            | AstNodeKind::IntLiteral
            | AstNodeKind::StringLiteral
            | AstNodeKind::BooleanLiteral
            | AstNodeKind::FloatLiteral
            | AstNodeKind::RegExpLiteral
            | AstNodeKind::NullLiteral
            | AstNodeKind::UndefinedLiteral
            | AstNodeKind::ArrayLiteral
            | AstNodeKind::TemplateLiteral
            | AstNodeKind::SpreadExpression
            | AstNodeKind::ThisExpression
            | AstNodeKind::SuperExpression
            | AstNodeKind::ParenthesizedExpression
            | AstNodeKind::UnaryExpression
            | AstNodeKind::UpdateExpression
            | AstNodeKind::BinaryExpression
            | AstNodeKind::AssignmentExpression
            | AstNodeKind::ConditionalExpression
            | AstNodeKind::InstanceOfExpression
            | AstNodeKind::AsExpression
            | AstNodeKind::Identifier
            | AstNodeKind::MemberExpression
            | AstNodeKind::IndexExpression
            | AstNodeKind::CallExpression
            | AstNodeKind::ArrowFunctionExpression
            | AstNodeKind::GeneratorFunctionExpression
            | AstNodeKind::MatchExpression
            | AstNodeKind::TryExpression
            | AstNodeKind::AwaitExpression
            | AstNodeKind::YieldExpression
            | AstNodeKind::ImportExpression
            | AstNodeKind::QuoteExpression
    )
}
