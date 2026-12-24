//! Macros: member access.

use super::*;

pub(super) fn semantic_matches_type_name(value: &SemanticTypeValue, name: &str) -> bool {
    match value.kind {
        "Keyword" => name == "Type" || (name == "Type.Keyword"),
        "Literal" => name == "Type" || name == "Type.Literal",
        "Class" => name == "Type" || name == "Type.Class",
        "Interface" => name == "Type" || name == "Type.Interface",
        "Enum" => name == "Type" || name == "Type.Enum",
        "Function" => name == "Type" || name == "Type.Function",
        "Union" => name == "Type" || name == "Type.Union",
        "Intersection" => name == "Type" || name == "Type.Intersection",
        "Tuple" => name == "Type" || name == "Type.Tuple",
        "TypeParameter" => name == "Type" || name == "Type.TypeParameter",
        "Member" => name == "Type.Member",
        _ => false,
    }
}

pub(super) fn write_member_property(
    span: Span,
    object: MacroValue,
    property: &str,
    value: MacroValue,
) -> MacroResult<MacroValue> {
    match object {
        MacroValue::Instance(instance) => {
            instance
                .borrow_mut()
                .fields
                .insert(property.to_owned(), value);
            Ok(MacroValue::Instance(instance))
        }
        MacroValue::Class(class) => {
            class
                .statics
                .borrow_mut()
                .insert(property.to_owned(), value);
            Ok(MacroValue::Class(class))
        }
        MacroValue::Node(MacroNode::Statement(mut statement)) => {
            match &mut statement.kind {
                StatementKind::Macro(declaration) if property == "isAsync" => {
                    declaration.is_async = truthy(&value);
                    return Ok(MacroValue::Node(MacroNode::Statement(statement)));
                }
                StatementKind::Function(function) if property == "isAsync" => {
                    function.is_async = truthy(&value);
                    return Ok(MacroValue::Node(MacroNode::Statement(statement)));
                }
                _ => {}
            }
            Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not allow assigning macro field `{property}`",
                    statement_kind_name(&statement.kind)
                ),
            ))
        }
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not allow assigning macro field `{property}`",
                other.type_description()
            ),
        )),
    }
}

pub(super) fn read_statement_member(
    span: Span,
    statement: &Statement,
    name: &str,
) -> MacroResult<MacroValue> {
    match (&statement.kind, name) {
        (StatementKind::Class(class), "name") => {
            Ok(MacroValue::Node(MacroNode::Identifier(class.name.clone())))
        }
        (StatementKind::Class(class), "members") => Ok(MacroValue::Array(
            class
                .members
                .iter()
                .cloned()
                .map(|member| MacroValue::Node(MacroNode::ClassMember(member)))
                .collect(),
        )),
        (StatementKind::Class(class), "typeParameters") => {
            Ok(type_parameters_value(&class.type_parameters))
        }
        (StatementKind::Function(function), "name") => Ok(MacroValue::Node(MacroNode::Identifier(
            function.name.clone(),
        ))),
        (StatementKind::Function(function), "parameters") => Ok(MacroValue::Array(
            function
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        (StatementKind::Function(function), "returnType") => Ok(function
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        (StatementKind::Function(function), "body") => Ok(block_as_statement(&function.body)),
        (StatementKind::Interface(interface), "name") => Ok(MacroValue::Node(
            MacroNode::Identifier(interface.name.clone()),
        )),
        (StatementKind::Interface(interface), "extends") => Ok(MacroValue::Array(
            interface
                .extends
                .iter()
                .cloned()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .collect(),
        )),
        (StatementKind::Macro(macro_declaration), "name") => Ok(MacroValue::Node(
            MacroNode::Identifier(macro_declaration.name.clone()),
        )),
        (StatementKind::Macro(macro_declaration), "isAsync") => {
            Ok(MacroValue::Boolean(macro_declaration.is_async))
        }
        (StatementKind::Macro(macro_declaration), "parameters") => Ok(MacroValue::Array(
            macro_declaration
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        (StatementKind::Macro(macro_declaration), "typeParameters") => {
            Ok(type_parameters_value(&macro_declaration.type_parameters))
        }
        (StatementKind::Macro(macro_declaration), "returnType") => Ok(macro_declaration
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        (StatementKind::Macro(macro_declaration), "body") => {
            Ok(block_as_statement(&macro_declaration.body))
        }
        (StatementKind::Import(import), "source") => {
            Ok(MacroValue::String(import.source.value.clone()))
        }
        (StatementKind::Block(block), "statements") => Ok(MacroValue::Array(
            block
                .statements
                .iter()
                .cloned()
                .map(|statement| MacroValue::Node(MacroNode::Statement(Box::new(statement))))
                .collect(),
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                statement_kind_name(&statement.kind)
            ),
        )),
    }
}

pub(super) fn read_class_member(
    span: Span,
    member: &ClassMember,
    name: &str,
) -> MacroResult<MacroValue> {
    match &member.kind {
        ClassMemberKind::Field(field) if name == "name" => Ok(member_name_value(&field.name)),
        ClassMemberKind::Field(field) if name == "type" => Ok(field
            .type_node
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        ClassMemberKind::Method(method) if name == "name" => Ok(member_name_value(&method.name)),
        ClassMemberKind::Method(method) if name == "parameters" => Ok(MacroValue::Array(
            method
                .parameters
                .iter()
                .cloned()
                .map(|parameter| MacroValue::Node(MacroNode::Parameter(parameter)))
                .collect(),
        )),
        ClassMemberKind::Method(method) if name == "returnType" => Ok(method
            .return_type
            .clone()
            .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
            .unwrap_or(MacroValue::Undefined)),
        ClassMemberKind::Method(method) if name == "body" => Ok(block_as_statement(&method.body)),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                class_member_kind_name(&member.kind)
            ),
        )),
    }
}

pub(super) fn read_type_member(
    span: Span,
    type_node: &TypeNode,
    name: &str,
) -> MacroResult<MacroValue> {
    match (&type_node.kind, name) {
        (TypeNodeKind::Named { name, .. }, "name") => {
            Ok(MacroValue::Node(MacroNode::Identifier(name.clone())))
        }
        (TypeNodeKind::Named { arguments, .. }, "arguments") => Ok(MacroValue::Array(
            arguments
                .iter()
                .cloned()
                .map(|type_node| MacroValue::Node(MacroNode::Type(Box::new(type_node))))
                .collect(),
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "{} does not expose macro field `{name}`",
                type_kind_name(&type_node.kind)
            ),
        )),
    }
}

pub(super) fn member_name_value(name: &MemberName) -> MacroValue {
    match name {
        MemberName::Identifier(identifier) => {
            MacroValue::Node(MacroNode::Identifier(identifier.clone()))
        }
        MemberName::String(string) => {
            MacroValue::Node(MacroNode::Expression(Box::new(Expression {
                span: string.span,
                kind: ExpressionKind::StringLiteral(string.clone()),
            })))
        }
        MemberName::Number { span, text } => {
            MacroValue::Node(MacroNode::Expression(Box::new(Expression {
                span: *span,
                kind: ExpressionKind::IntLiteral(text.clone()),
            })))
        }
        MemberName::Computed(expression) => {
            MacroValue::Node(MacroNode::Expression(expression.clone()))
        }
    }
}

pub(super) fn type_parameters_value(parameters: &[TypeParameter]) -> MacroValue {
    MacroValue::Array(
        parameters
            .iter()
            .filter_map(|parameter| {
                parameter
                    .default
                    .as_ref()
                    .map(|default| MacroValue::Node(MacroNode::Type(Box::new(default.clone()))))
            })
            .collect(),
    )
}

pub(super) fn block_as_statement(block: &BlockStatement) -> MacroValue {
    MacroValue::Node(MacroNode::Statement(Box::new(Statement {
        span: block.span,
        kind: StatementKind::Block(block.clone()),
    })))
}

pub(super) fn pattern_literal_matches(literal: &PatternLiteral, value: &MacroValue) -> bool {
    match (literal, value) {
        (PatternLiteral::Int(left), MacroValue::Int(right)) => {
            crate::annotations::parse_int_literal(left).is_some_and(|left| left == *right)
        }
        (PatternLiteral::Float(left), MacroValue::Float(right)) => {
            crate::annotations::parse_float_literal(left).is_some_and(|left| left == *right)
        }
        (PatternLiteral::String(left), MacroValue::String(right)) => left.value == *right,
        (PatternLiteral::Boolean(left), MacroValue::Boolean(right)) => left == right,
        (PatternLiteral::Null, MacroValue::Null) => true,
        (PatternLiteral::Undefined, MacroValue::Undefined) => true,
        _ => false,
    }
}

pub(super) fn special_constant_matches(
    identifier: &Identifier,
    value: &MacroValue,
) -> MacroResult<bool> {
    Ok(match identifier.name.as_str() {
        "NaN" | "Infinity" | "-Infinity" => matches!(value, MacroValue::Float(number)
            if crate::pattern_values::matches_special_number(&identifier.name, *number)),
        "undefined" => matches!(value, MacroValue::Undefined),
        "null" => matches!(value, MacroValue::Null),
        "true" => matches!(value, MacroValue::Boolean(true)),
        "false" => matches!(value, MacroValue::Boolean(false)),
        _ => {
            return Err(MacroError::new(
                identifier.span,
                "macro-unsupported",
                format!(
                    "macro match does not support special constant `{}`",
                    identifier.name
                ),
            ));
        }
    })
}
