//! Macros: source render.

use super::*;

/// Writes every pending in-place array mutation back onto `node`.
pub(super) fn apply_array_mutations_to_node(
    node: &mut MacroNode,
    mutations: &mut Vec<ArrayMutation>,
) {
    match node {
        MacroNode::Statement(statement) => apply_array_mutations_to_statement(statement, mutations),
        MacroNode::ClassMember(member) => apply_array_mutations_to_class_member(member, mutations),
        MacroNode::Expression(expression) => {
            apply_array_mutations_to_expression(expression, mutations)
        }
        _ => {}
    }
}

pub(super) fn apply_array_mutations_to_statement(
    statement: &mut Statement,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = statement_to_source(statement);
    for mutation in take_array_mutations(mutations, &container) {
        match (&mut statement.kind, mutation.property.as_str()) {
            (StatementKind::Block(block), "statements") => {
                block.statements = collect_statements(&mutation.array);
            }
            (StatementKind::Class(class), "members") => {
                class.members = collect_class_members(&mutation.array);
            }
            (StatementKind::Function(function), "parameters") => {
                function.parameters = collect_parameters(&mutation.array);
            }
            _ => {}
        }
    }
    match &mut statement.kind {
        StatementKind::Block(block) => {
            for child in &mut block.statements {
                apply_array_mutations_to_statement(child, mutations);
            }
        }
        StatementKind::Class(class) => {
            for member in &mut class.members {
                apply_array_mutations_to_class_member(member, mutations);
            }
        }
        StatementKind::Function(function) => {
            apply_array_mutations_to_block(&mut function.body, mutations);
        }
        StatementKind::Macro(macro_declaration) => {
            apply_array_mutations_to_block(&mut macro_declaration.body, mutations);
        }
        StatementKind::Expression(expression) => {
            apply_array_mutations_to_expression(&mut expression.expression, mutations);
        }
        _ => {}
    }
}

pub(super) fn apply_array_mutations_to_block(
    block: &mut BlockStatement,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = statement_to_source(&Statement {
        span: block.span,
        kind: StatementKind::Block(block.clone()),
    });
    for mutation in take_array_mutations(mutations, &container) {
        if mutation.property == "statements" {
            block.statements = collect_statements(&mutation.array);
        }
    }
    for child in &mut block.statements {
        apply_array_mutations_to_statement(child, mutations);
    }
}

pub(super) fn apply_array_mutations_to_class_member(
    member: &mut ClassMember,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = node_to_source(&MacroNode::ClassMember(member.clone()));
    for mutation in take_array_mutations(mutations, &container) {
        if mutation.property == "parameters" {
            if let ClassMemberKind::Method(method) = &mut member.kind {
                method.parameters = collect_parameters(&mutation.array);
            }
        }
    }
    if let ClassMemberKind::Method(method) = &mut member.kind {
        apply_array_mutations_to_block(&mut method.body, mutations);
    }
}

pub(super) fn apply_array_mutations_to_expression(
    expression: &mut Expression,
    mutations: &mut Vec<ArrayMutation>,
) {
    let container = expression_to_source(expression);
    for mutation in take_array_mutations(mutations, &container) {
        if mutation.property == "arguments" {
            if let ExpressionKind::Call { arguments, .. } = &mut expression.kind {
                *arguments = collect_call_arguments(&mutation.array);
            }
        }
    }
}

pub(super) fn statement_to_source(statement: &Statement) -> String {
    match &statement.kind {
        StatementKind::Expression(expr) => format!("{};", expression_to_source(&expr.expression)),
        StatementKind::Return(ret) => format!(
            "return{};",
            ret.argument
                .as_ref()
                .map_or_else(Default::default, |value| format!(
                    " {}",
                    expression_to_source(value)
                ))
        ),
        StatementKind::Block(block) => format!(
            "{{ {} }}",
            block
                .statements
                .iter()
                .map(statement_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Function(function) => format!(
            "{}function {}({}) {{ {} }}",
            if function.is_async { "async " } else { "" },
            function.name.name,
            function
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", "),
            function
                .body
                .statements
                .iter()
                .map(statement_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Macro(macro_declaration) => {
            let mut source = String::new();
            if macro_declaration.is_async {
                source.push_str("async ");
            }
            source.push_str("macro ");
            source.push_str(&macro_declaration.name.name);
            if !macro_declaration.type_parameters.is_empty() {
                source.push('<');
                source.push_str(
                    &macro_declaration
                        .type_parameters
                        .iter()
                        .map(|parameter| {
                            let mut text = parameter.name.name.clone();
                            if let Some(constraint) = &parameter.constraint {
                                text.push_str(" extends ");
                                text.push_str(&type_node_to_source(constraint));
                            }
                            if let Some(default) = &parameter.default {
                                text.push_str(" = ");
                                text.push_str(&type_node_to_source(default));
                            }
                            text
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                source.push('>');
            }
            source.push('(');
            source.push_str(
                &macro_declaration
                    .parameters
                    .iter()
                    .map(parameter_to_source)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            source.push(')');
            if let Some(return_type) = &macro_declaration.return_type {
                source.push_str(": ");
                source.push_str(&type_node_to_source(return_type));
            }
            if !(macro_declaration.body.span.is_empty()
                && macro_declaration.body.statements.is_empty())
            {
                source.push_str(" { ");
                source.push_str(
                    &macro_declaration
                        .body
                        .statements
                        .iter()
                        .map(statement_to_source)
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                source.push_str(" }");
            }
            source
        }
        StatementKind::Class(class) => format!(
            "{}class {} {{ {} }}",
            if class.is_abstract { "abstract " } else { "" },
            class.name.name,
            class
                .members
                .iter()
                .map(class_member_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Interface(interface) => format!(
            "interface {} {{ {} }}",
            interface.name.name,
            interface
                .members
                .iter()
                .map(interface_member_to_source)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        StatementKind::Variable(variable) => {
            let keyword = if variable.kind == VariableKind::Const {
                "const"
            } else {
                "let"
            };
            let mut binding = String::new();
            if let Some(d) = variable.declarations.first() {
                if let Some(id) = d.pattern.as_identifier() {
                    binding.push_str(&id.name);
                }
                if let Some(t) = &d.type_node {
                    binding.push_str(": ");
                    binding.push_str(&type_node_to_source(t));
                }
                if let Some(i) = &d.initializer {
                    binding.push_str(" = ");
                    binding.push_str(&expression_to_source(i));
                }
            }
            format!("{} {}", keyword, binding)
        }
        StatementKind::Import(import) => {
            node_to_source(&MacroNode::Import(Box::new(import.clone())))
        }
        StatementKind::If(branch) => format!(
            "if ({}) {}",
            expression_to_source(&branch.condition),
            statement_to_source(&branch.then_branch)
        ),
        StatementKind::While(loop_statement) => format!(
            "while ({}) {}",
            expression_to_source(&loop_statement.condition),
            statement_to_source(&loop_statement.body)
        ),
        StatementKind::Empty => String::new(),
        _ => String::new(),
    }
}

pub(super) fn parameter_to_source(parameter: &Parameter) -> String {
    let mut source = String::new();
    if parameter.is_rest {
        source.push_str("...");
    }
    source.push_str(&binding_pattern_to_source(&parameter.pattern));
    if parameter.optional {
        source.push('?');
    }
    if let Some(ty) = &parameter.type_node {
        source.push_str(&format!(": {}", type_node_to_source(ty)));
    }
    if let Some(default) = &parameter.default_value {
        source.push_str(&format!(" = {}", expression_to_source(default)));
    }
    source
}
pub(super) fn binding_pattern_to_source(pattern: &BindingPattern) -> String {
    match pattern {
        BindingPattern::Identifier(id) => id.name.clone(),
        BindingPattern::Array(array) => format!(
            "[{}]",
            array
                .elements
                .iter()
                .map(|e| match e {
                    ArrayBindingElement::Binding { pattern, .. } =>
                        binding_pattern_to_source(pattern),
                    ArrayBindingElement::Hole(_) => "_".to_owned(),
                    ArrayBindingElement::Rest(rest) =>
                        format!("...{}", binding_pattern_to_source(&rest.pattern)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
pub(super) fn type_node_to_source(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => format!(
            "{}{}",
            name.name,
            if arguments.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}>",
                    arguments
                        .iter()
                        .map(type_node_to_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        ),
        TypeNodeKind::Qualified { name, arguments } => {
            let mut s = name
                .segments
                .iter()
                .map(|id| id.name.clone())
                .collect::<Vec<_>>()
                .join(".");
            if !arguments.is_empty() {
                s.push_str(&format!(
                    "<{}>",
                    arguments
                        .iter()
                        .map(type_node_to_source)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            s
        }
        TypeNodeKind::Array(element) => format!("{}[]", type_node_to_source(element)),
        TypeNodeKind::Readonly(element) => format!("readonly {}", type_node_to_source(element)),
        TypeNodeKind::Union(types) => types
            .iter()
            .map(type_node_to_source)
            .collect::<Vec<_>>()
            .join(" | "),
        TypeNodeKind::Intersection(types) => types
            .iter()
            .map(type_node_to_source)
            .collect::<Vec<_>>()
            .join(" & "),
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(type_node_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Optional(inner) => format!("{}?", type_node_to_source(inner)),
        TypeNodeKind::Parenthesized(inner) => format!("({})", type_node_to_source(inner)),
        TypeNodeKind::Literal(literal) => match literal {
            TypeLiteral::String(s) => format!("{:?}", s.value),
            TypeLiteral::Int(n) => n.clone(),
            TypeLiteral::Float(n) => format!("{n}n"),
            TypeLiteral::Boolean(b) => b.to_string(),
            TypeLiteral::Null => "null".to_owned(),
            TypeLiteral::Undefined => "undefined".to_owned(),
        },
        _ => expression_kind_name(&ExpressionKind::NullLiteral).to_owned(),
    }
}
pub(super) fn pattern_to_source(pattern: &Pattern) -> String {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole => "_".to_owned(),
        PatternKind::Binding(id) => id.name.clone(),
        PatternKind::Literal(PatternLiteral::String(s)) => format!("{:?}", s.value),
        PatternKind::Literal(PatternLiteral::Int(n))
        | PatternKind::Literal(PatternLiteral::Float(n)) => n.clone(),
        PatternKind::Literal(PatternLiteral::Boolean(b)) => b.to_string(),
        PatternKind::Literal(PatternLiteral::Null) => "null".to_owned(),
        PatternKind::Literal(PatternLiteral::Undefined) => "undefined".to_owned(),
        PatternKind::Type { binding, type_node } => {
            binding
                .as_ref()
                .map_or_else(Default::default, |b| format!("{}: ", b.name))
                + &type_node_to_source(type_node)
        }
        PatternKind::Or(patterns) => patterns
            .iter()
            .map(pattern_to_source)
            .collect::<Vec<_>>()
            .join(" | "),
        PatternKind::Array(array) => format!(
            "[{}]",
            array
                .elements
                .iter()
                .map(pattern_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        PatternKind::Enum { member, .. } => member.name.clone(),
        PatternKind::Rest(inner) => format!("...{}", pattern_to_source(inner)),
        PatternKind::FloatConstant(id) => id.name.clone(),
    }
}
pub(super) fn expression_to_source(expression: &Expression) -> String {
    if let Some(literal) = literal_to_source(&expression.kind) {
        return literal;
    }
    match &expression.kind {
        ExpressionKind::Identifier(id) => id.name.clone(),
        ExpressionKind::This => "this".to_owned(),
        ExpressionKind::Super => "super".to_owned(),
        ExpressionKind::Member {
            object,
            property,
            optional,
        } => format!(
            "{}{}{}",
            expression_to_source(object),
            if *optional { "?." } else { "." },
            property.name
        ),
        ExpressionKind::Index {
            object,
            index,
            optional,
        } => format!(
            "{}{}[{}]",
            expression_to_source(object),
            if *optional { "?." } else { "" },
            expression_to_source(index)
        ),
        ExpressionKind::Call {
            callee, arguments, ..
        } => format!(
            "{}({})",
            expression_to_source(callee),
            arguments
                .iter()
                .map(|argument| match argument {
                    CallArgument::Expression(e) => expression_to_source(e),
                    CallArgument::Spread(s) => format!("...{}", expression_to_source(&s.argument)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ExpressionKind::Binary {
            left,
            operator,
            right,
        } => format!(
            "{} {:?} {}",
            expression_to_source(left),
            operator,
            expression_to_source(right)
        ),
        ExpressionKind::Unary { operator, operand } => {
            format!("{:?} {}", operator, expression_to_source(operand))
        }
        ExpressionKind::Parenthesized(inner) => format!("({})", expression_to_source(inner)),
        ExpressionKind::ArrayLiteral(elements) => format!(
            "[{}]",
            elements
                .iter()
                .filter_map(|e| match e {
                    ArrayElement::Expression(e) => Some(expression_to_source(e)),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ExpressionKind::Arrow(arrow) => format!(
            "({}) => {}",
            arrow
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", "),
            match &arrow.body {
                ArrowFunctionBody::Expression(e) => expression_to_source(e),
                ArrowFunctionBody::Block(b) => format!(
                    "{{ {} }}",
                    b.statements
                        .iter()
                        .map(statement_to_source)
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            }
        ),
        ExpressionKind::As {
            expression,
            type_node,
        } => format!(
            "{} as {}",
            expression_to_source(expression),
            type_node_to_source(type_node)
        ),
        ExpressionKind::Template(template) => {
            let mut s = String::from("`");
            for (i, quasi) in template.quasis.iter().enumerate() {
                s.push_str(&quasi.raw);
                if let Some(e) = template.expressions.get(i) {
                    s.push_str("${");
                    s.push_str(&expression_to_source(e));
                    s.push('}');
                }
            }
            s.push('`');
            s
        }
        _ => String::new(),
    }
}
pub(super) fn class_member_to_source(member: &ClassMember) -> String {
    match &member.kind {
        ClassMemberKind::Field(field) => format!(
            "{};",
            field
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone())
        ),
        ClassMemberKind::Method(method) => format!(
            "{}({}) {{ }}",
            method
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone()),
            method
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => String::new(),
    }
}
pub(super) fn interface_member_to_source(member: &InterfaceMember) -> String {
    match &member.kind {
        InterfaceMemberKind::Field(field) => format!(
            "{}: {};",
            field
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone()),
            type_node_to_source(&field.type_node)
        ),
        InterfaceMemberKind::Method(method) => format!(
            "{}({}): {};",
            method
                .name
                .as_identifier()
                .map_or_else(Default::default, |id| id.name.clone()),
            method
                .parameters
                .iter()
                .map(parameter_to_source)
                .collect::<Vec<_>>()
                .join(", "),
            method
                .return_type
                .as_ref()
                .map_or_else(|| "void".to_owned(), type_node_to_source)
        ),
        _ => String::new(),
    }
}
