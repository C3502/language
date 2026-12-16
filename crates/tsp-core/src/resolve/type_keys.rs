use super::*;

fn alpha_type_parameter_mapping(type_parameter_names: &[String]) -> HashMap<String, String> {
    type_parameter_names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), format!("__tsp_alpha_{index}")))
        .collect()
}

fn alpha_normalized_type_key(type_node: &TypeNode, type_parameter_names: &[String]) -> String {
    type_key(&alpha_normalized_type_node(type_node, type_parameter_names))
}

pub fn alpha_normalized_type_node(
    type_node: &TypeNode,
    type_parameter_names: &[String],
) -> TypeNode {
    let mapping = alpha_type_parameter_mapping(type_parameter_names);
    let mut normalized = type_node.clone();
    alpha_normalize_type_node(&mut normalized, &mapping, &mut 0);
    normalized
}

pub(crate) fn alpha_normalized_type_key_for_parameters(
    type_node: &TypeNode,
    type_parameters: &[TypeParameter],
) -> String {
    let names = type_parameters
        .iter()
        .map(|parameter| parameter.name.name.clone())
        .collect::<Vec<_>>();
    alpha_normalized_type_key(type_node, &names)
}

pub(crate) fn alpha_normalized_type_parameter_key(
    parameter: &TypeParameter,
    type_parameter_names: &[String],
) -> String {
    let mapping = alpha_type_parameter_mapping(type_parameter_names);
    let name = mapping
        .get(&parameter.name.name)
        .cloned()
        .unwrap_or_else(|| parameter.name.name.clone());
    let constraint = parameter.constraint.as_ref().map(|constraint| {
        let mut normalized = constraint.clone();
        alpha_normalize_type_node(&mut normalized, &mapping, &mut 0);
        type_key(&normalized)
    });
    let default = parameter.default.as_ref().map(|default| {
        let mut normalized = default.clone();
        alpha_normalize_type_node(&mut normalized, &mapping, &mut 0);
        type_key(&normalized)
    });
    format!(
        "{name}:{}:{}",
        constraint.unwrap_or_default(),
        default.unwrap_or_default()
    )
}

fn alpha_normalize_type_node(
    type_node: &mut TypeNode,
    mapping: &HashMap<String, String>,
    binder_counter: &mut usize,
) {
    match &mut type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            if let Some(replacement) = mapping.get(&name.name) {
                name.name = replacement.clone();
            }
            for argument in arguments {
                alpha_normalize_type_node(argument, mapping, binder_counter);
            }
        }
        TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                alpha_normalize_type_node(argument, mapping, binder_counter);
            }
        }
        TypeNodeKind::Infer { name, constraint } => {
            let original = name.name.clone();
            let placeholder = format!("__tsp_infer_{}", *binder_counter);
            *binder_counter += 1;
            name.name = placeholder.clone();
            if let Some(constraint) = constraint {
                let mut inner = mapping.clone();
                inner.insert(original, placeholder);
                alpha_normalize_type_node(constraint, &inner, binder_counter);
            }
        }
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            alpha_normalize_type_node(inner, mapping, binder_counter);
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            alpha_normalize_type_node(object_type, mapping, binder_counter);
            alpha_normalize_type_node(index_type, mapping, binder_counter);
        }
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            for element in elements {
                alpha_normalize_type_node(element, mapping, binder_counter);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            alpha_normalize_type_node(type_node, mapping, binder_counter);
        }
        TypeNodeKind::Function(function) => {
            alpha_normalize_type_function(function, mapping, binder_counter);
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            alpha_normalize_type_node(check_type, mapping, binder_counter);
            alpha_normalize_type_node(extends_type, mapping, binder_counter);
            alpha_normalize_type_node(true_type, mapping, binder_counter);
            alpha_normalize_type_node(false_type, mapping, binder_counter);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            alpha_normalize_type_node(left, mapping, binder_counter);
            alpha_normalize_type_node(right, mapping, binder_counter);
        }
        TypeNodeKind::Object(object) => {
            for member in &mut object.members {
                match &mut member.kind {
                    TypeMemberKind::Property(property) => {
                        alpha_normalize_type_node(&mut property.type_node, mapping, binder_counter);
                    }
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => {
                        let mut inner = mapping.clone();
                        for (index, parameter) in method.type_parameters.iter_mut().enumerate() {
                            let original = parameter.name.name.clone();
                            let placeholder = format!("__tsp_object_method_{index}");
                            parameter.name.name = placeholder.clone();
                            inner.insert(original, placeholder);
                        }
                        for parameter in &mut method.type_parameters {
                            if let Some(constraint) = &mut parameter.constraint {
                                alpha_normalize_type_node(constraint, &inner, binder_counter);
                            }
                            if let Some(default) = &mut parameter.default {
                                alpha_normalize_type_node(default, &inner, binder_counter);
                            }
                        }
                        for parameter in &mut method.parameters {
                            alpha_normalize_type_node(
                                &mut parameter.type_node,
                                &inner,
                                binder_counter,
                            );
                        }
                        if let Some(return_type) = &mut method.return_type {
                            alpha_normalize_type_node(return_type, &inner, binder_counter);
                        }
                    }
                    TypeMemberKind::IndexSignature(signature) => {
                        alpha_normalize_type_node(
                            &mut signature.parameter_type,
                            mapping,
                            binder_counter,
                        );
                        alpha_normalize_type_node(
                            &mut signature.type_node,
                            mapping,
                            binder_counter,
                        );
                    }
                    TypeMemberKind::CallSignature(signature)
                    | TypeMemberKind::ConstructSignature(signature) => {
                        alpha_normalize_type_function(signature, mapping, binder_counter);
                    }
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            alpha_normalize_type_node(&mut mapped.constraint, mapping, binder_counter);
            let original = mapped.type_parameter.name.clone();
            let placeholder = format!("__tsp_mapped_{}", *binder_counter);
            *binder_counter += 1;
            mapped.type_parameter.name = placeholder.clone();
            let mut inner = mapping.clone();
            inner.insert(original, placeholder);
            if let Some(name_type) = &mut mapped.name_type {
                alpha_normalize_type_node(name_type, &inner, binder_counter);
            }
            alpha_normalize_type_node(&mut mapped.value_type, &inner, binder_counter);
        }
        TypeNodeKind::TemplateLiteral(template) => {
            for type_node in &mut template.types {
                alpha_normalize_type_node(type_node, mapping, binder_counter);
            }
        }
        TypeNodeKind::Match(match_expression) => {
            alpha_normalize_type_node(&mut match_expression.subject, mapping, binder_counter);
            for arm in &mut match_expression.arms {
                alpha_normalize_type_node(&mut arm.pattern, mapping, binder_counter);
                if let Some(guard) = &mut arm.guard {
                    alpha_normalize_type_node(guard, mapping, binder_counter);
                }
                match &mut arm.body {
                    TypeMatchArmBody::Type(type_node) => {
                        alpha_normalize_type_node(type_node, mapping, binder_counter);
                    }
                    TypeMatchArmBody::Block(block) => {
                        for statement in &mut block.statements {
                            match statement {
                                TypeMatchBlockStatement::Yield { type_node, .. }
                                | TypeMatchBlockStatement::Return { type_node, .. }
                                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                    alpha_normalize_type_node(type_node, mapping, binder_counter);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn alpha_normalize_type_function(
    function: &mut TypeFunction,
    mapping: &HashMap<String, String>,
    binder_counter: &mut usize,
) {
    let mut inner = mapping.clone();
    for (index, parameter) in function.type_parameters.iter_mut().enumerate() {
        let original = parameter.name.name.clone();
        let placeholder = format!("__tsp_function_{}_{index}", *binder_counter);
        *binder_counter += 1;
        parameter.name.name = placeholder.clone();
        inner.insert(original, placeholder);
    }
    for parameter in &mut function.type_parameters {
        if let Some(constraint) = &mut parameter.constraint {
            alpha_normalize_type_node(constraint, &inner, binder_counter);
        }
        if let Some(default) = &mut parameter.default {
            alpha_normalize_type_node(default, &inner, binder_counter);
        }
    }
    for parameter in &mut function.parameters {
        alpha_normalize_type_node(&mut parameter.type_node, &inner, binder_counter);
    }
    alpha_normalize_type_node(&mut function.type_node, &inner, binder_counter);
}

pub(crate) fn type_key(type_node: &TypeNode) -> String {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            format!("named({};{})", name.name, type_arguments_key(arguments))
        }
        TypeNodeKind::Qualified { name, arguments } => format!(
            "qualified({};{})",
            entity_name_key(name),
            type_arguments_key(arguments)
        ),
        TypeNodeKind::Infer { name, .. } => format!("infer({})", name.name),
        TypeNodeKind::Wildcard => "wildcard".to_owned(),
        TypeNodeKind::Literal(literal) => format!("literal({})", type_literal_key(literal)),
        TypeNodeKind::TypeQuery(query) => match &query.operand {
            TypeQueryOperand::EntityName(name) => {
                format!("typeof({})", entity_name_key(name))
            }
            TypeQueryOperand::Import(source) => {
                format!("import_typeof({:?})", source.value)
            }
        },
        TypeNodeKind::Array(inner) => format!("array({})", type_key(inner)),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => format!(
            "indexed_access({};{})",
            type_key(object_type),
            type_key(index_type)
        ),
        TypeNodeKind::Readonly(inner) => format!("readonly({})", type_key(inner)),
        TypeNodeKind::Tuple(elements) => format!("tuple({})", type_list_key(elements)),
        TypeNodeKind::Union(members) => format!("union({})", type_list_key(members)),
        TypeNodeKind::Intersection(members) => {
            format!("intersection({})", type_list_key(members))
        }
        TypeNodeKind::Optional(inner) => format!("optional({})", type_key(inner)),
        TypeNodeKind::Rest(inner) => format!("rest({})", type_key(inner)),
        TypeNodeKind::NamedTupleElement {
            name,
            optional,
            type_node,
        } => format!(
            "named_tuple({};{};{})",
            name.name,
            optional,
            type_key(type_node)
        ),
        TypeNodeKind::Parenthesized(inner) => type_key(inner),
        TypeNodeKind::Function(function) => type_function_key(function),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => format!(
            "conditional({};{};{};{})",
            type_key(check_type),
            type_key(extends_type),
            type_key(true_type),
            type_key(false_type)
        ),
        TypeNodeKind::Comparison {
            left,
            operator,
            right,
        } => format!(
            "comparison({};{:?};{})",
            type_key(left),
            operator,
            type_key(right)
        ),
        TypeNodeKind::Object(object) => format!("object({})", type_object_key(object)),
        TypeNodeKind::Mapped(mapped) => format!(
            "mapped({};{};{};{};{:?};{:?})",
            mapped.type_parameter.name,
            type_key(&mapped.constraint),
            mapped
                .name_type
                .as_ref()
                .map(|name_type| type_key(name_type))
                .unwrap_or_default(),
            type_key(&mapped.value_type),
            mapped.optional,
            mapped.readonly
        ),
        TypeNodeKind::TemplateLiteral(template) => format!(
            "template({};{})",
            template
                .quasis
                .iter()
                .map(|quasi| format!("{:?}", quasi.raw))
                .collect::<Vec<_>>()
                .join(","),
            type_list_key(&template.types)
        ),
        TypeNodeKind::Match(match_expression) => format!(
            "match({};{})",
            type_key(&match_expression.subject),
            match_expression
                .arms
                .iter()
                .map(type_match_arm_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn type_arguments_key(arguments: &[TypeNode]) -> String {
    type_list_key(arguments)
}

fn type_list_key(types: &[TypeNode]) -> String {
    types.iter().map(type_key).collect::<Vec<_>>().join(",")
}

pub fn entity_name_key(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

fn type_literal_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(value) => format!("string({:?})", value.value),
        TypeLiteral::Number(value) => format!("number({})", value),
        TypeLiteral::BigInt(value) => format!("bigint({})", value),
        TypeLiteral::Boolean(value) => format!("boolean({})", value),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "undefined".to_owned(),
    }
}

fn type_parameter_key(parameter: &TypeParameter) -> String {
    format!(
        "{}:{}:{}",
        parameter.name.name,
        parameter
            .constraint
            .as_ref()
            .map(type_key)
            .unwrap_or_default(),
        parameter.default.as_ref().map(type_key).unwrap_or_default()
    )
}

pub fn std_type_node(text: &str) -> Option<TypeNode> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(open) = text.find('<') {
        if !text.ends_with('>') {
            return None;
        }
        let name = text[..open].trim();
        if !is_type_identifier(name) {
            return None;
        }
        let arguments = split_std_type_arguments(&text[open + 1..text.len() - 1])
            .into_iter()
            .map(std_type_node)
            .collect::<Option<Vec<_>>>()?;
        return Some(TypeNode {
            span: Span::empty(0),
            kind: TypeNodeKind::Named {
                name: Identifier::new(Span::empty(0), name),
                arguments,
            },
        });
    }
    is_type_identifier(text).then(|| TypeNode {
        span: Span::empty(0),
        kind: TypeNodeKind::Named {
            name: Identifier::new(Span::empty(0), text),
            arguments: Vec::new(),
        },
    })
}

fn is_type_identifier(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|character| character == '_' || character.is_alphabetic())
        && characters.all(|character| character == '_' || character.is_alphanumeric())
}

fn split_std_type_arguments(text: &str) -> Vec<&str> {
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, character) in text.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                arguments.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    if start <= text.len() {
        arguments.push(text[start..].trim());
    }
    arguments
        .into_iter()
        .filter(|argument| !argument.is_empty())
        .collect()
}

fn type_function_key(function: &TypeFunction) -> String {
    format!(
        "function({};{};{};{};{})",
        function.is_construct,
        function
            .type_parameters
            .iter()
            .map(type_parameter_key)
            .collect::<Vec<_>>()
            .join(","),
        function
            .parameters
            .iter()
            .map(|parameter| format!(
                "{}:{}:{}",
                parameter.optional,
                parameter.is_rest,
                type_key(&parameter.type_node)
            ))
            .collect::<Vec<_>>()
            .join(","),
        type_key(&function.type_node),
        function.parameters.len()
    )
}

fn type_object_key(object: &TypeObject) -> String {
    object
        .members
        .iter()
        .map(|member| match &member.kind {
            TypeMemberKind::Property(property) => format!(
                "property({};{};{};{})",
                property.readonly,
                type_member_name_key(&property.name),
                property.optional,
                type_key(&property.type_node)
            ),
            TypeMemberKind::Method(method) => format!(
                "method({};{};{};{};{})",
                type_member_name_key(&method.name),
                method.optional,
                method
                    .type_parameters
                    .iter()
                    .map(type_parameter_key)
                    .collect::<Vec<_>>()
                    .join(","),
                method
                    .parameters
                    .iter()
                    .map(|parameter| format!(
                        "{}:{}:{}",
                        parameter.optional,
                        parameter.is_rest,
                        type_key(&parameter.type_node)
                    ))
                    .collect::<Vec<_>>()
                    .join(","),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::Getter(method) => format!(
                "getter({};{})",
                type_member_name_key(&method.name),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::Setter(method) => format!(
                "setter({};{})",
                type_member_name_key(&method.name),
                method
                    .return_type
                    .as_ref()
                    .map(type_key)
                    .unwrap_or_default()
            ),
            TypeMemberKind::CallSignature(function) => {
                format!("call({})", type_function_key(function))
            }
            TypeMemberKind::ConstructSignature(function) => {
                format!("construct({})", type_function_key(function))
            }
            TypeMemberKind::IndexSignature(signature) => format!(
                "index_signature({};{};{})",
                signature.readonly,
                type_key(&signature.parameter_type),
                type_key(&signature.type_node)
            ),
        })
        .collect::<Vec<_>>()
        .join(",")
}
