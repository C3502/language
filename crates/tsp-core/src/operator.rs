use crate::ast::{AssignmentOperator, BinaryOperator, UnaryOperator};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperatorProtocol {
    Addition,
    Subtraction,
    Multiplication,
    Division,
    Remainder,
    Exponentiation,
    BitwiseAnd,
    BitwiseOr,
    BitwiseXor,
    LeftShift,
    RightShift,
    UnsignedRightShift,
    Positive,
    Negation,
    LogicalNot,
    BitwiseNot,
    IndexReadable,
    IndexWritable,
    Equatable,
    Comparable,
}

impl OperatorProtocol {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Addition" => Self::Addition,
            "Subtraction" => Self::Subtraction,
            "Multiplication" => Self::Multiplication,
            "Division" => Self::Division,
            "Remainder" => Self::Remainder,
            "Exponentiation" => Self::Exponentiation,
            "BitwiseAnd" => Self::BitwiseAnd,
            "BitwiseOr" => Self::BitwiseOr,
            "BitwiseXor" => Self::BitwiseXor,
            "LeftShift" => Self::LeftShift,
            "RightShift" => Self::RightShift,
            "UnsignedRightShift" => Self::UnsignedRightShift,
            "Positive" => Self::Positive,
            "Negation" => Self::Negation,
            "LogicalNot" => Self::LogicalNot,
            "BitwiseNot" => Self::BitwiseNot,
            "IndexReadable" => Self::IndexReadable,
            "IndexWritable" => Self::IndexWritable,
            "Equatable" => Self::Equatable,
            "Comparable" => Self::Comparable,
            _ => return None,
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Addition => "Addition",
            Self::Subtraction => "Subtraction",
            Self::Multiplication => "Multiplication",
            Self::Division => "Division",
            Self::Remainder => "Remainder",
            Self::Exponentiation => "Exponentiation",
            Self::BitwiseAnd => "BitwiseAnd",
            Self::BitwiseOr => "BitwiseOr",
            Self::BitwiseXor => "BitwiseXor",
            Self::LeftShift => "LeftShift",
            Self::RightShift => "RightShift",
            Self::UnsignedRightShift => "UnsignedRightShift",
            Self::Positive => "Positive",
            Self::Negation => "Negation",
            Self::LogicalNot => "LogicalNot",
            Self::BitwiseNot => "BitwiseNot",
            Self::IndexReadable => "IndexReadable",
            Self::IndexWritable => "IndexWritable",
            Self::Equatable => "Equatable",
            Self::Comparable => "Comparable",
        }
    }

    pub const fn method_name(self) -> &'static str {
        match self {
            Self::Addition => "add",
            Self::Subtraction => "subtract",
            Self::Multiplication => "multiply",
            Self::Division => "divide",
            Self::Remainder => "remainder",
            Self::Exponentiation => "exponentiate",
            Self::BitwiseAnd => "bitwiseAnd",
            Self::BitwiseOr => "bitwiseOr",
            Self::BitwiseXor => "bitwiseXor",
            Self::LeftShift => "leftShift",
            Self::RightShift => "rightShift",
            Self::UnsignedRightShift => "unsignedRightShift",
            Self::Positive => "positive",
            Self::Negation => "negate",
            Self::LogicalNot => "not",
            Self::BitwiseNot => "bitwiseNot",
            Self::IndexReadable => "get",
            Self::IndexWritable => "set",
            Self::Equatable => "equals",
            Self::Comparable => "compareTo",
        }
    }
}

pub const fn unary_protocol(operator: UnaryOperator) -> OperatorProtocol {
    match operator {
        UnaryOperator::Positive => OperatorProtocol::Positive,
        UnaryOperator::Negate => OperatorProtocol::Negation,
        UnaryOperator::Not => OperatorProtocol::LogicalNot,
        UnaryOperator::BitwiseNot => OperatorProtocol::BitwiseNot,
    }
}

pub const fn binary_protocol(operator: BinaryOperator) -> Option<OperatorProtocol> {
    Some(match operator {
        BinaryOperator::Add => OperatorProtocol::Addition,
        BinaryOperator::Subtract => OperatorProtocol::Subtraction,
        BinaryOperator::Multiply => OperatorProtocol::Multiplication,
        BinaryOperator::Divide => OperatorProtocol::Division,
        BinaryOperator::Remainder => OperatorProtocol::Remainder,
        BinaryOperator::Exponent => OperatorProtocol::Exponentiation,
        BinaryOperator::BitwiseAnd => OperatorProtocol::BitwiseAnd,
        BinaryOperator::BitwiseOr => OperatorProtocol::BitwiseOr,
        BinaryOperator::BitwiseXor => OperatorProtocol::BitwiseXor,
        BinaryOperator::ShiftLeft => OperatorProtocol::LeftShift,
        BinaryOperator::ShiftRight => OperatorProtocol::RightShift,
        BinaryOperator::UnsignedShiftRight => OperatorProtocol::UnsignedRightShift,
        BinaryOperator::Equal | BinaryOperator::StrictEqual => OperatorProtocol::Equatable,
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => OperatorProtocol::Equatable,
        BinaryOperator::Less
        | BinaryOperator::LessEqual
        | BinaryOperator::Greater
        | BinaryOperator::GreaterEqual => OperatorProtocol::Comparable,
        BinaryOperator::LogicalAnd
        | BinaryOperator::LogicalOr
        | BinaryOperator::NullishCoalescing => return None,
    })
}

pub const fn assignment_protocol(operator: AssignmentOperator) -> Option<OperatorProtocol> {
    Some(match operator {
        AssignmentOperator::Assign
        | AssignmentOperator::LogicalAndAssign
        | AssignmentOperator::LogicalOrAssign
        | AssignmentOperator::NullishAssign => return None,
        AssignmentOperator::AddAssign => OperatorProtocol::Addition,
        AssignmentOperator::SubtractAssign => OperatorProtocol::Subtraction,
        AssignmentOperator::MultiplyAssign => OperatorProtocol::Multiplication,
        AssignmentOperator::DivideAssign => OperatorProtocol::Division,
        AssignmentOperator::RemainderAssign => OperatorProtocol::Remainder,
        AssignmentOperator::ExponentAssign => OperatorProtocol::Exponentiation,
        AssignmentOperator::BitwiseAndAssign => OperatorProtocol::BitwiseAnd,
        AssignmentOperator::BitwiseOrAssign => OperatorProtocol::BitwiseOr,
        AssignmentOperator::BitwiseXorAssign => OperatorProtocol::BitwiseXor,
        AssignmentOperator::ShiftLeftAssign => OperatorProtocol::LeftShift,
        AssignmentOperator::ShiftRightAssign => OperatorProtocol::RightShift,
        AssignmentOperator::UnsignedShiftRightAssign => OperatorProtocol::UnsignedRightShift,
    })
}

pub const fn is_logical_operator(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr
    )
}

pub const fn is_arithmetic_operator(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::Add
            | BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide
            | BinaryOperator::Remainder
            | BinaryOperator::Exponent
    )
}

pub const fn is_bitwise_operator(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::BitwiseAnd
            | BinaryOperator::BitwiseOr
            | BinaryOperator::BitwiseXor
            | BinaryOperator::ShiftLeft
            | BinaryOperator::ShiftRight
            | BinaryOperator::UnsignedShiftRight
    )
}

pub const fn is_comparison_operator(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_mapping_covers_every_confirmed_operator() {
        for operator in [
            UnaryOperator::Positive,
            UnaryOperator::Negate,
            UnaryOperator::Not,
            UnaryOperator::BitwiseNot,
        ] {
            assert!(crate::stdlib::operator_protocols().contains(&unary_protocol(operator).name()));
        }

        for operator in [
            BinaryOperator::Add,
            BinaryOperator::Subtract,
            BinaryOperator::Multiply,
            BinaryOperator::Divide,
            BinaryOperator::Remainder,
            BinaryOperator::Exponent,
            BinaryOperator::BitwiseAnd,
            BinaryOperator::BitwiseOr,
            BinaryOperator::BitwiseXor,
            BinaryOperator::ShiftLeft,
            BinaryOperator::ShiftRight,
            BinaryOperator::UnsignedShiftRight,
            BinaryOperator::Equal,
            BinaryOperator::StrictEqual,
            BinaryOperator::NotEqual,
            BinaryOperator::StrictNotEqual,
            BinaryOperator::Less,
            BinaryOperator::LessEqual,
            BinaryOperator::Greater,
            BinaryOperator::GreaterEqual,
        ] {
            assert!(crate::stdlib::operator_protocols()
                .contains(&binary_protocol(operator).expect("mapped protocol").name()));
        }
    }
}
