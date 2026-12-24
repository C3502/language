//! Resolver support: 类型节点替换和类型显示标签。

use super::*;

pub(super) fn tuple_has_static_length(elements: &[TypeNode]) -> bool {
    elements.iter().all(|element| {
        !matches!(
            element.kind,
            TypeNodeKind::Rest(_)
                | TypeNodeKind::Optional(_)
                | TypeNodeKind::NamedTupleElement { optional: true, .. }
        )
    })
}

pub(super) fn type_node_type_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
        TypeNodeKind::Qualified { name, .. } => Some(
            name.segments
                .iter()
                .map(|segment| segment.name.as_str())
                .collect::<Vec<_>>()
                .join("."),
        ),
        TypeNodeKind::Parenthesized(inner) => type_node_type_name(inner),
        _ => None,
    }
}

pub(super) fn type_node_arguments(type_node: &TypeNode) -> &[TypeNode] {
    match &type_node.kind {
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            arguments
        }
        TypeNodeKind::Parenthesized(inner) => type_node_arguments(inner),
        _ => &[],
    }
}

pub(super) fn substitute_transparent_constraint(
    type_node: &TypeNode,
    substitutions: &HashMap<String, TypeNode>,
) -> TypeNode {
    if let TypeNodeKind::Named { name, arguments } = &type_node.kind {
        if arguments.is_empty() {
            if let Some(replacement) = substitutions.get(&name.name) {
                return replacement.clone();
            }
        }
    }

    let mut substituted = type_node.clone();
    match &mut substituted.kind {
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                *argument = substitute_transparent_constraint(argument, substitutions);
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            **inner = substitute_transparent_constraint(inner, substitutions);
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            **object_type = substitute_transparent_constraint(object_type, substitutions);
            **index_type = substitute_transparent_constraint(index_type, substitutions);
        }
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            for element in elements {
                *element = substitute_transparent_constraint(element, substitutions);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            **type_node = substitute_transparent_constraint(type_node, substitutions);
        }
        _ => {}
    }
    substituted
}

pub(super) fn substitute_type_node(
    type_node: &TypeNode,
    substitutions: &HashMap<String, TypeNode>,
) -> TypeNode {
    if let TypeNodeKind::Named { name, arguments } = &type_node.kind {
        if arguments.is_empty() {
            if let Some(replacement) = substitutions.get(&name.name) {
                return replacement.clone();
            }
        }
    }

    let mut substituted = type_node.clone();
    match &mut substituted.kind {
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                *argument = substitute_type_node(argument, substitutions);
            }
        }
        TypeNodeKind::Infer { constraint, .. } => {
            if let Some(constraint) = constraint {
                **constraint = substitute_type_node(constraint, substitutions);
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            **inner = substitute_type_node(inner, substitutions);
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            **object_type = substitute_type_node(object_type, substitutions);
            **index_type = substitute_type_node(index_type, substitutions);
        }
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            for element in elements {
                *element = substitute_type_node(element, substitutions);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            **type_node = substitute_type_node(type_node, substitutions);
        }
        TypeNodeKind::Function(function) => {
            let mut function_substitutions = substitutions.clone();
            for parameter in &function.type_parameters {
                function_substitutions.remove(&parameter.name.name);
            }
            for parameter in &mut function.type_parameters {
                if let Some(constraint) = &mut parameter.constraint {
                    *constraint = substitute_type_node(constraint, &function_substitutions);
                }
                if let Some(default) = &mut parameter.default {
                    *default = substitute_type_node(default, &function_substitutions);
                }
            }
            for parameter in &mut function.parameters {
                parameter.type_node =
                    substitute_type_node(&parameter.type_node, &function_substitutions);
            }
            *function.type_node =
                substitute_type_node(&function.type_node, &function_substitutions);
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            **check_type = substitute_type_node(check_type, substitutions);
            **extends_type = substitute_type_node(extends_type, substitutions);
            **true_type = substitute_type_node(true_type, substitutions);
            **false_type = substitute_type_node(false_type, substitutions);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            **left = substitute_type_node(left, substitutions);
            **right = substitute_type_node(right, substitutions);
        }
        TypeNodeKind::Object(object) => {
            for member in &mut object.members {
                match &mut member.kind {
                    TypeMemberKind::Property(property) => {
                        property.type_node =
                            substitute_type_node(&property.type_node, substitutions);
                    }
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => {
                        let mut method_substitutions = substitutions.clone();
                        for parameter in &method.type_parameters {
                            method_substitutions.remove(&parameter.name.name);
                        }
                        for parameter in &mut method.type_parameters {
                            if let Some(constraint) = &mut parameter.constraint {
                                *constraint =
                                    substitute_type_node(constraint, &method_substitutions);
                            }
                            if let Some(default) = &mut parameter.default {
                                *default = substitute_type_node(default, &method_substitutions);
                            }
                        }
                        for parameter in &mut method.parameters {
                            parameter.type_node =
                                substitute_type_node(&parameter.type_node, &method_substitutions);
                        }
                        if let Some(return_type) = &mut method.return_type {
                            *return_type = substitute_type_node(return_type, &method_substitutions);
                        }
                    }
                    TypeMemberKind::CallSignature(signature)
                    | TypeMemberKind::ConstructSignature(signature) => {
                        let mut signature_substitutions = substitutions.clone();
                        for parameter in &signature.type_parameters {
                            signature_substitutions.remove(&parameter.name.name);
                        }
                        for parameter in &mut signature.type_parameters {
                            if let Some(constraint) = &mut parameter.constraint {
                                *constraint =
                                    substitute_type_node(constraint, &signature_substitutions);
                            }
                            if let Some(default) = &mut parameter.default {
                                *default = substitute_type_node(default, &signature_substitutions);
                            }
                        }
                        for parameter in &mut signature.parameters {
                            parameter.type_node = substitute_type_node(
                                &parameter.type_node,
                                &signature_substitutions,
                            );
                        }
                        *signature.type_node =
                            substitute_type_node(&signature.type_node, &signature_substitutions);
                    }
                    TypeMemberKind::IndexSignature(signature) => {
                        signature.parameter_type =
                            substitute_type_node(&signature.parameter_type, substitutions);
                        signature.type_node =
                            substitute_type_node(&signature.type_node, substitutions);
                    }
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            *mapped.constraint = substitute_type_node(&mapped.constraint, substitutions);
            if let Some(name_type) = &mut mapped.name_type {
                **name_type = substitute_type_node(name_type, substitutions);
            }
            *mapped.value_type = substitute_type_node(&mapped.value_type, substitutions);
        }
        TypeNodeKind::TemplateLiteral(template) => {
            for type_node in &mut template.types {
                *type_node = substitute_type_node(type_node, substitutions);
            }
        }
        TypeNodeKind::Match(match_expression) => {
            *match_expression.subject =
                substitute_type_node(&match_expression.subject, substitutions);
            for arm in &mut match_expression.arms {
                arm.pattern = substitute_type_node(&arm.pattern, substitutions);
                if let Some(guard) = &mut arm.guard {
                    *guard = substitute_type_node(guard, substitutions);
                }
                match &mut arm.body {
                    TypeMatchArmBody::Type(type_node) => {
                        *type_node = substitute_type_node(type_node, substitutions);
                    }
                    TypeMatchArmBody::Block(block) => {
                        for statement in &mut block.statements {
                            let type_node = match statement {
                                TypeMatchBlockStatement::Yield { type_node, .. }
                                | TypeMatchBlockStatement::Return { type_node, .. }
                                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                    type_node
                                }
                            };
                            *type_node = substitute_type_node(type_node, substitutions);
                        }
                    }
                }
            }
        }
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
    }
    substituted
}

pub(super) fn substitute_class_member_contract(
    contract: &ClassMemberContract,
    substitutions: &HashMap<String, TypeNode>,
) -> ClassMemberContract {
    match contract {
        ClassMemberContract::Property(property) => {
            let mut property = (**property).clone();
            if let Some(type_node) = &property.type_node {
                property.type_node = Some(substitute_type_node(type_node, substitutions));
            }
            ClassMemberContract::Property(Box::new(property))
        }
        ClassMemberContract::Method(methods) => ClassMemberContract::Method(
            methods
                .iter()
                .map(|method| {
                    let mut method = method.clone();
                    let mut method_substitutions = substitutions.clone();
                    for parameter in &method.type_parameters {
                        method_substitutions.remove(&parameter.name.name);
                    }
                    for parameter in &mut method.type_parameters {
                        if let Some(constraint) = &parameter.constraint {
                            parameter.constraint =
                                Some(substitute_type_node(constraint, &method_substitutions));
                        }
                        if let Some(default) = &parameter.default {
                            parameter.default =
                                Some(substitute_type_node(default, &method_substitutions));
                        }
                    }
                    for parameter in &mut method.parameters {
                        if let Some(type_node) = &parameter.type_node {
                            parameter.type_node =
                                Some(substitute_type_node(type_node, &method_substitutions));
                        }
                    }
                    if let Some(return_type) = &method.return_type {
                        method.return_type =
                            Some(substitute_type_node(return_type, &method_substitutions));
                    }
                    if !method_substitutions.is_empty() {
                        method.inferred_return_type = None;
                    }
                    method
                })
                .collect(),
        ),
    }
}

pub(super) fn type_node_has_unresolved_parameter(
    type_node: &TypeNode,
    parameters: &[TypeParameter],
    substitutions: &HashMap<String, usize>,
) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            (parameters
                .iter()
                .any(|parameter| parameter.name.name == name.name)
                && !substitutions.contains_key(&name.name))
                || arguments.iter().any(|argument| {
                    type_node_has_unresolved_parameter(argument, parameters, substitutions)
                })
        }
        TypeNodeKind::Qualified { arguments, .. } => arguments.iter().any(|argument| {
            type_node_has_unresolved_parameter(argument, parameters, substitutions)
        }),
        TypeNodeKind::Infer { constraint, .. } => constraint.as_ref().is_some_and(|constraint| {
            type_node_has_unresolved_parameter(constraint, parameters, substitutions)
        }),
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => false,
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            type_node_has_unresolved_parameter(inner, parameters, substitutions)
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            type_node_has_unresolved_parameter(object_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(index_type, parameters, substitutions)
        }
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => elements
            .iter()
            .any(|element| type_node_has_unresolved_parameter(element, parameters, substitutions)),
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            type_node_has_unresolved_parameter(type_node, parameters, substitutions)
        }
        TypeNodeKind::Function(function) => {
            function.parameters.iter().any(|parameter| {
                type_node_has_unresolved_parameter(&parameter.type_node, parameters, substitutions)
            }) || type_node_has_unresolved_parameter(&function.type_node, parameters, substitutions)
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            type_node_has_unresolved_parameter(check_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(extends_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(true_type, parameters, substitutions)
                || type_node_has_unresolved_parameter(false_type, parameters, substitutions)
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            type_node_has_unresolved_parameter(left, parameters, substitutions)
                || type_node_has_unresolved_parameter(right, parameters, substitutions)
        }
        TypeNodeKind::Object(object) => object.members.iter().any(|member| match &member.kind {
            TypeMemberKind::Property(property) => {
                type_node_has_unresolved_parameter(&property.type_node, parameters, substitutions)
            }
            TypeMemberKind::Method(method)
            | TypeMemberKind::Getter(method)
            | TypeMemberKind::Setter(method) => {
                method.parameters.iter().any(|parameter| {
                    type_node_has_unresolved_parameter(
                        &parameter.type_node,
                        parameters,
                        substitutions,
                    )
                }) || method.return_type.as_ref().is_some_and(|return_type| {
                    type_node_has_unresolved_parameter(return_type, parameters, substitutions)
                })
            }
            TypeMemberKind::CallSignature(signature)
            | TypeMemberKind::ConstructSignature(signature) => {
                signature.parameters.iter().any(|parameter| {
                    type_node_has_unresolved_parameter(
                        &parameter.type_node,
                        parameters,
                        substitutions,
                    )
                }) || type_node_has_unresolved_parameter(
                    &signature.type_node,
                    parameters,
                    substitutions,
                )
            }
            TypeMemberKind::IndexSignature(signature) => {
                type_node_has_unresolved_parameter(
                    &signature.parameter_type,
                    parameters,
                    substitutions,
                ) || type_node_has_unresolved_parameter(
                    &signature.type_node,
                    parameters,
                    substitutions,
                )
            }
        }),
        TypeNodeKind::Mapped(mapped) => {
            type_node_has_unresolved_parameter(&mapped.constraint, parameters, substitutions)
                || mapped.name_type.as_ref().is_some_and(|name_type| {
                    type_node_has_unresolved_parameter(name_type, parameters, substitutions)
                })
                || type_node_has_unresolved_parameter(&mapped.value_type, parameters, substitutions)
        }
        TypeNodeKind::TemplateLiteral(template) => template.types.iter().any(|type_node| {
            type_node_has_unresolved_parameter(type_node, parameters, substitutions)
        }),
        TypeNodeKind::Match(match_expression) => {
            type_node_has_unresolved_parameter(&match_expression.subject, parameters, substitutions)
                || match_expression.arms.iter().any(|arm| {
                    type_node_has_unresolved_parameter(&arm.pattern, parameters, substitutions)
                        || arm.guard.as_ref().is_some_and(|guard| {
                            type_node_has_unresolved_parameter(guard, parameters, substitutions)
                        })
                        || match &arm.body {
                            TypeMatchArmBody::Type(type_node) => {
                                type_node_has_unresolved_parameter(
                                    type_node,
                                    parameters,
                                    substitutions,
                                )
                            }
                            TypeMatchArmBody::Block(block) => {
                                block.statements.iter().any(|statement| {
                                    let type_node = match statement {
                                        TypeMatchBlockStatement::Yield { type_node, .. }
                                        | TypeMatchBlockStatement::Return { type_node, .. }
                                        | TypeMatchBlockStatement::Expression {
                                            type_node, ..
                                        } => type_node,
                                    };
                                    type_node_has_unresolved_parameter(
                                        type_node,
                                        parameters,
                                        substitutions,
                                    )
                                })
                            }
                        }
                })
        }
    }
}

pub(super) fn type_node_label(type_node: &TypeNode) -> String {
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
                        .map(type_node_label)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Qualified { name, arguments } => {
            let name = entity_name_key(name);
            if arguments.is_empty() {
                name
            } else {
                format!(
                    "{name}<{}>",
                    arguments
                        .iter()
                        .map(type_node_label)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeNodeKind::Array(inner) => format!("{}[]", type_node_label(inner)),
        TypeNodeKind::Readonly(inner) => format!("readonly {}", type_node_label(inner)),
        TypeNodeKind::Optional(inner) => format!("{}?", type_node_label(inner)),
        TypeNodeKind::Tuple(elements) => format!(
            "[{}]",
            elements
                .iter()
                .map(type_node_label)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TypeNodeKind::Union(members) => members
            .iter()
            .map(type_node_label)
            .collect::<Vec<_>>()
            .join(" | "),
        TypeNodeKind::Intersection(members) => members
            .iter()
            .map(type_node_label)
            .collect::<Vec<_>>()
            .join(" & "),
        TypeNodeKind::Parenthesized(inner) => type_node_label(inner),
        _ => type_key(type_node),
    }
}
