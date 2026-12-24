//! Validation: members.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClassMemberShape {
    Field,
    Method,
    Getter,
    Setter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParameterShape<T = String> {
    pub(super) optional: bool,
    pub(super) is_rest: bool,
    pub(super) type_key: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TypeParameterShape<T = String> {
    pub(super) constraint: Option<T>,
    pub(super) default: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SignatureShape<T = String> {
    pub(super) type_parameters: Vec<TypeParameterShape<T>>,
    pub(super) parameters: Vec<ParameterShape<T>>,
    pub(super) return_type: Option<T>,
}

pub(super) fn access_key(access: Option<AccessModifier>) -> u8 {
    match access {
        Some(AccessModifier::Private) => 2,
        Some(AccessModifier::Protected) => 1,
        Some(AccessModifier::Public) | None => 0,
    }
}

pub(super) fn validate_member_conflicts(
    statements: &[Statement],
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    validate_function_overloads(statements, semantics, diagnostics);

    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                _ => statement,
            },
            _ => statement,
        };

        match &statement.kind {
            StatementKind::Class(class) => {
                validate_class_member_conflicts(
                    &class.name.name,
                    &class.members,
                    semantics,
                    diagnostics,
                );
            }
            StatementKind::Interface(interface) => {
                let mut members: HashMap<String, ClassMemberShape> = HashMap::new();
                diagnostics.extend(interface_overload_diagnostics(
                    interface,
                    |types, parameters| {
                        (!needs_parameter_type_inference(parameters))
                            .then(|| signature_shape(types, parameters))
                    },
                ));
                for member in &interface.members {
                    let (shape, name) = match &member.kind {
                        InterfaceMemberKind::Field(field) => {
                            (ClassMemberShape::Field, member_name_key(&field.name))
                        }
                        InterfaceMemberKind::Method(method) => {
                            (ClassMemberShape::Method, member_name_key(&method.name))
                        }
                        InterfaceMemberKind::Getter(method) => {
                            (ClassMemberShape::Getter, member_name_key(&method.name))
                        }
                        InterfaceMemberKind::Setter(method) => {
                            (ClassMemberShape::Setter, member_name_key(&method.name))
                        }
                        InterfaceMemberKind::IndexSignature(_)
                        | InterfaceMemberKind::CallSignature(_)
                        | InterfaceMemberKind::ConstructSignature(_) => continue,
                    };
                    let Some(name) = name else {
                        continue;
                    };
                    if let Some(existing) = members.get(&name).copied() {
                        let compatible = matches!(
                            (existing, shape),
                            (ClassMemberShape::Method, ClassMemberShape::Method)
                                | (ClassMemberShape::Getter, ClassMemberShape::Setter)
                                | (ClassMemberShape::Setter, ClassMemberShape::Getter)
                        );
                        if !compatible {
                            diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "duplicate-member",
                                format!("duplicate interface member `{name}`"),
                            ));
                        }
                    } else {
                        members.insert(name, shape);
                    }
                }
            }
            StatementKind::Enum(enum_declaration) => {
                let mut member_names = HashSet::new();
                if !enum_declaration.category().has_value() {
                    continue;
                }
                for member in &enum_declaration.members {
                    if !member_names.insert(member.name.name.clone()) {
                        diagnostics.push(Diagnostic::error_with_code(
                            member.span,
                            "duplicate-member",
                            format!(
                                "duplicate enum member `{}` in enum `{}`",
                                member.name.name, enum_declaration.name.name
                            ),
                        ));
                    }

                    let Some(fields) = &member.fields else {
                        continue;
                    };
                    let mut field_names = HashSet::new();
                    for field in fields {
                        if !field_names.insert(field.name.name.clone()) {
                            diagnostics.push(Diagnostic::error_with_code(
                                field.span,
                                "duplicate-member",
                                format!(
                                    "duplicate enum member field `{}` in enum member `{}`",
                                    field.name.name, member.name.name
                                ),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }

        let mut visitor = MemberConflictNestedVisitor {
            semantics,
            diagnostics,
        };
        visit_statement_expressions(statement, &mut visitor);

        for child in validation_child_statements(statement) {
            validate_member_conflicts(std::slice::from_ref(child), semantics, diagnostics);
        }
    }
}

pub(crate) fn interface_overload_diagnostics<S: PartialEq>(
    interface: &InterfaceDeclaration,
    mut signature: impl FnMut(&[TypeParameter], &[Parameter]) -> Option<S>,
) -> Vec<Diagnostic> {
    let mut methods: HashMap<String, Vec<S>> = HashMap::new();
    let mut calls = Vec::new();
    let mut constructors = Vec::new();
    let mut diagnostics = Vec::new();
    let mut duplicate = |seen: &mut Vec<S>, types: &[TypeParameter], params: &[Parameter]| {
        let Some(shape) = signature(types, params) else {
            return false;
        };
        if seen.contains(&shape) {
            return true;
        }
        seen.push(shape);
        false
    };
    for member in &interface.members {
        let (span, description) = match &member.kind {
            InterfaceMemberKind::Method(method) => {
                let Some(name) = member_name_key(&method.name) else {
                    continue;
                };
                if !duplicate(
                    methods.entry(name.clone()).or_default(),
                    &method.type_parameters,
                    &method.parameters,
                ) {
                    continue;
                }
                (method.name.span(), format!("overload `{name}`"))
            }
            InterfaceMemberKind::CallSignature(call)
                if duplicate(&mut calls, &call.type_parameters, &call.parameters) =>
            {
                (call.span, "call signature".to_owned())
            }
            InterfaceMemberKind::ConstructSignature(ctor)
                if duplicate(&mut constructors, &ctor.type_parameters, &ctor.parameters) =>
            {
                (ctor.span, "construct signature".to_owned())
            }
            _ => continue,
        };
        diagnostics.push(Diagnostic::error_with_code(
            span,
            "duplicate-overload",
            format!("duplicate interface {description} with the same parameter signature"),
        ));
    }
    diagnostics
}

pub(super) fn validate_class_member_conflicts(
    class_name: &str,
    class_members: &[ClassMember],
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut members: HashMap<(bool, String), ClassMemberShape> = HashMap::new();
    let mut constructor_access: Option<u8> = None;
    let mut constructor_signatures: Vec<(SignatureShape, bool)> = Vec::new();
    for member in class_members {
        let (shape, name) = match &member.kind {
            ClassMemberKind::Field(field) => {
                (ClassMemberShape::Field, member_name_key(&field.name))
            }
            ClassMemberKind::Method(method) => {
                (ClassMemberShape::Method, member_name_key(&method.name))
            }
            ClassMemberKind::Getter(accessor) => {
                (ClassMemberShape::Getter, member_name_key(&accessor.name))
            }
            ClassMemberKind::Setter(accessor) => {
                (ClassMemberShape::Setter, member_name_key(&accessor.name))
            }
            ClassMemberKind::Constructor(constructor) => {
                let access = access_key(constructor.modifiers.access);
                if let Some(previous) = constructor_access {
                    if previous != access {
                        diagnostics.push(Diagnostic::error_with_code(
                            member.span,
                            "constructor-access-mismatch",
                            "constructor overloads must use the same access modifier",
                        ));
                    }
                } else {
                    constructor_access = Some(access);
                }
                if needs_parameter_type_inference(&constructor.parameters) {
                    continue;
                }
                let signature =
                    signature_shape(&constructor.type_parameters, &constructor.parameters);
                let is_conditional =
                    has_conditional_implementation_annotations(&member.annotations, semantics);
                let duplicate =
                    constructor_signatures
                        .iter()
                        .any(|(existing, existing_conditional)| {
                            existing == &signature && !*existing_conditional && !is_conditional
                        });
                if duplicate {
                    let class_name = if class_name.is_empty() {
                        "anonymous class"
                    } else {
                        class_name
                    };
                    diagnostics.push(Diagnostic::error_with_code(
                        constructor.span,
                        "duplicate-overload",
                        format!(
                            "duplicate constructor in class `{class_name}` with the same parameter signature"
                        ),
                    ));
                } else {
                    constructor_signatures.push((signature, is_conditional));
                }
                continue;
            }
            ClassMemberKind::IndexSignature(_) | ClassMemberKind::StaticBlock(_) => {
                continue;
            }
        };
        let Some(name) = name else {
            continue;
        };
        let modifiers = match &member.kind {
            ClassMemberKind::Field(field) => Some(&field.modifiers),
            ClassMemberKind::Method(method) => Some(&method.modifiers),
            ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                Some(&accessor.modifiers)
            }
            _ => None,
        };
        let key = (
            modifiers.is_some_and(|modifiers| modifiers.is_static),
            name.clone(),
        );
        if let Some(existing) = members.get(&key).copied() {
            let compatible = matches!(
                (existing, shape),
                (ClassMemberShape::Method, ClassMemberShape::Method)
                    | (ClassMemberShape::Getter, ClassMemberShape::Setter)
                    | (ClassMemberShape::Setter, ClassMemberShape::Getter)
            );
            if !compatible {
                let message = if existing == shape
                    && matches!(shape, ClassMemberShape::Getter | ClassMemberShape::Setter)
                {
                    format!("duplicate class accessor `{name}`")
                } else {
                    format!("duplicate class member `{name}`")
                };
                diagnostics.push(Diagnostic::error_with_code(
                    member.span,
                    "duplicate-member",
                    message,
                ));
            }
        } else {
            members.insert(key, shape);
        }
    }
}

pub(super) fn validate_function_overloads(
    statements: &[Statement],
    semantics: &AnnotationSemantics,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut signatures: HashMap<String, Vec<(SignatureShape, bool)>> = HashMap::new();
    for statement in statements {
        let statement = match &statement.kind {
            StatementKind::Export(export) => match &export.kind {
                ExportKind::Declaration(declaration)
                | ExportKind::DefaultDeclaration(declaration) => declaration.as_ref(),
                _ => statement,
            },
            _ => statement,
        };
        let StatementKind::Function(function) = &statement.kind else {
            continue;
        };
        if function.name.name.is_empty() || needs_parameter_type_inference(&function.parameters) {
            continue;
        }

        let mut signature = signature_shape(&function.type_parameters, &function.parameters);
        if function.type_parameters.is_empty() && !function.is_async {
            signature.return_type = function
                .return_type
                .as_ref()
                .map(|type_node| signature_type_key(type_node, &HashMap::new(), &mut 0));
        }
        let is_conditional = has_conditional_implementation_annotation(function, semantics);
        let overloads = signatures.entry(function.name.name.clone()).or_default();
        let duplicate = overloads.iter().any(|(existing, existing_conditional)| {
            existing == &signature && !existing_conditional && !is_conditional
        });
        if duplicate {
            diagnostics.push(Diagnostic::error_with_code(
                function.name.span,
                "duplicate-overload",
                format!(
                    "duplicate function overload `{}` with the same parameter signature",
                    function.name.name
                ),
            ));
        } else {
            overloads.push((signature, is_conditional));
        }
    }
}

pub(super) fn has_conditional_implementation_annotation(
    function: &FunctionDeclaration,
    semantics: &AnnotationSemantics,
) -> bool {
    has_conditional_implementation_annotations(&function.annotations, semantics)
}

pub(super) fn has_conditional_implementation_annotations(
    annotations: &[Annotation],
    semantics: &AnnotationSemantics,
) -> bool {
    annotations.iter().any(|annotation| {
        matches!(
            semantics.builtin_macro_for_annotation(annotation),
            Some(BuiltinMacro::Platform | BuiltinMacro::Architecture | BuiltinMacro::Evaluation)
        )
    })
}

// The resolver compares these declarations using the parameter types in their lexical scope.
pub(super) fn needs_parameter_type_inference(parameters: &[Parameter]) -> bool {
    parameters
        .iter()
        .any(|parameter| parameter.type_node.is_none() && parameter.default_value.is_some())
}

pub(super) fn signature_shape(
    type_parameters: &[TypeParameter],
    parameters: &[Parameter],
) -> SignatureShape {
    let type_parameter_names = type_parameters
        .iter()
        .map(|parameter| parameter.name.name.clone())
        .collect::<Vec<_>>();
    let mapping = signature_type_parameter_mapping(&type_parameter_names);
    let mut binder_counter = 0usize;
    parameter_signature(type_parameters, parameters, |node| {
        signature_type_key(node, &mapping, &mut binder_counter)
    })
}

pub(super) fn parameter_signature<T>(
    type_parameters: &[TypeParameter],
    parameters: &[Parameter],
    mut key: impl FnMut(&TypeNode) -> T,
) -> SignatureShape<T> {
    SignatureShape {
        type_parameters: type_parameters
            .iter()
            .map(|parameter| TypeParameterShape {
                constraint: parameter.constraint.as_ref().map(&mut key),
                default: parameter.default.as_ref().map(&mut key),
            })
            .collect(),
        parameters: parameters
            .iter()
            .map(|parameter| ParameterShape {
                optional: parameter.optional || parameter.default_value.is_some(),
                is_rest: parameter.is_rest,
                type_key: parameter.type_node.as_ref().map(&mut key),
            })
            .collect(),
        return_type: None,
    }
}

pub(super) fn signature_type_parameter_mapping(
    type_parameter_names: &[String],
) -> HashMap<String, String> {
    type_parameter_names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), format!("__tsp_signature_{index}")))
        .collect()
}

pub(super) fn signature_type_key(
    type_node: &TypeNode,
    mapping: &HashMap<String, String>,
    binder_counter: &mut usize,
) -> String {
    let mut normalized = type_node.clone();
    alpha_normalize_signature_type_node(&mut normalized, mapping, binder_counter);
    type_key(&normalized)
}

pub(super) fn signature_bind_type_parameters(
    type_parameters: &mut [TypeParameter],
    mapping: &HashMap<String, String>,
    binder_counter: &mut usize,
    prefix: &str,
) -> HashMap<String, String> {
    let mut inner = mapping.clone();
    for parameter in type_parameters.iter_mut() {
        let original = parameter.name.name.clone();
        let placeholder = format!("__tsp_{prefix}_{}", *binder_counter);
        *binder_counter += 1;
        parameter.name.name = placeholder.clone();
        inner.insert(original, placeholder);
    }
    for parameter in type_parameters.iter_mut() {
        if let Some(constraint) = &mut parameter.constraint {
            alpha_normalize_signature_type_node(constraint, &inner, binder_counter);
        }
        if let Some(default) = &mut parameter.default {
            alpha_normalize_signature_type_node(default, &inner, binder_counter);
        }
    }
    inner
}

pub(super) fn alpha_normalize_signature_type_function(
    function: &mut TypeFunction,
    mapping: &HashMap<String, String>,
    binder_counter: &mut usize,
) {
    let inner = signature_bind_type_parameters(
        &mut function.type_parameters,
        mapping,
        binder_counter,
        "function",
    );
    for parameter in &mut function.parameters {
        alpha_normalize_signature_type_node(&mut parameter.type_node, &inner, binder_counter);
    }
    alpha_normalize_signature_type_node(&mut function.type_node, &inner, binder_counter);
}

pub(super) fn alpha_normalize_signature_type_node(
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
                alpha_normalize_signature_type_node(argument, mapping, binder_counter);
            }
        }
        TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                alpha_normalize_signature_type_node(argument, mapping, binder_counter);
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
                alpha_normalize_signature_type_node(constraint, &inner, binder_counter);
            }
        }
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => {
            alpha_normalize_signature_type_node(inner, mapping, binder_counter);
        }
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            alpha_normalize_signature_type_node(object_type, mapping, binder_counter);
            alpha_normalize_signature_type_node(index_type, mapping, binder_counter);
        }
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            for element in elements {
                alpha_normalize_signature_type_node(element, mapping, binder_counter);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            alpha_normalize_signature_type_node(type_node, mapping, binder_counter);
        }
        TypeNodeKind::Function(function) => {
            alpha_normalize_signature_type_function(function, mapping, binder_counter);
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            alpha_normalize_signature_type_node(check_type, mapping, binder_counter);
            alpha_normalize_signature_type_node(extends_type, mapping, binder_counter);
            alpha_normalize_signature_type_node(true_type, mapping, binder_counter);
            alpha_normalize_signature_type_node(false_type, mapping, binder_counter);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            alpha_normalize_signature_type_node(left, mapping, binder_counter);
            alpha_normalize_signature_type_node(right, mapping, binder_counter);
        }
        TypeNodeKind::Object(object) => {
            for member in &mut object.members {
                match &mut member.kind {
                    TypeMemberKind::Property(property) => {
                        alpha_normalize_signature_type_node(
                            &mut property.type_node,
                            mapping,
                            binder_counter,
                        );
                    }
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => {
                        let inner = signature_bind_type_parameters(
                            &mut method.type_parameters,
                            mapping,
                            binder_counter,
                            "object_method",
                        );
                        for parameter in &mut method.parameters {
                            alpha_normalize_signature_type_node(
                                &mut parameter.type_node,
                                &inner,
                                binder_counter,
                            );
                        }
                        if let Some(return_type) = &mut method.return_type {
                            alpha_normalize_signature_type_node(
                                return_type,
                                &inner,
                                binder_counter,
                            );
                        }
                    }
                    TypeMemberKind::IndexSignature(signature) => {
                        alpha_normalize_signature_type_node(
                            &mut signature.parameter_type,
                            mapping,
                            binder_counter,
                        );
                        alpha_normalize_signature_type_node(
                            &mut signature.type_node,
                            mapping,
                            binder_counter,
                        );
                    }
                    TypeMemberKind::CallSignature(signature)
                    | TypeMemberKind::ConstructSignature(signature) => {
                        alpha_normalize_signature_type_function(signature, mapping, binder_counter);
                    }
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            alpha_normalize_signature_type_node(&mut mapped.constraint, mapping, binder_counter);
            let original = mapped.type_parameter.name.clone();
            let placeholder = format!("__tsp_mapped_{}", *binder_counter);
            *binder_counter += 1;
            mapped.type_parameter.name = placeholder.clone();
            let mut inner = mapping.clone();
            inner.insert(original, placeholder);
            if let Some(name_type) = &mut mapped.name_type {
                alpha_normalize_signature_type_node(name_type, &inner, binder_counter);
            }
            alpha_normalize_signature_type_node(&mut mapped.value_type, &inner, binder_counter);
        }
        TypeNodeKind::TemplateLiteral(template) => {
            for type_node in &mut template.types {
                alpha_normalize_signature_type_node(type_node, mapping, binder_counter);
            }
        }
        TypeNodeKind::Match(match_expression) => {
            alpha_normalize_signature_type_node(
                &mut match_expression.subject,
                mapping,
                binder_counter,
            );
            for arm in &mut match_expression.arms {
                alpha_normalize_signature_type_node(&mut arm.pattern, mapping, binder_counter);
                if let Some(guard) = &mut arm.guard {
                    alpha_normalize_signature_type_node(guard, mapping, binder_counter);
                }
                match &mut arm.body {
                    TypeMatchArmBody::Type(type_node) => {
                        alpha_normalize_signature_type_node(type_node, mapping, binder_counter);
                    }
                    TypeMatchArmBody::Block(block) => {
                        for statement in &mut block.statements {
                            match statement {
                                TypeMatchBlockStatement::Yield { type_node, .. }
                                | TypeMatchBlockStatement::Return { type_node, .. }
                                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                    alpha_normalize_signature_type_node(
                                        type_node,
                                        mapping,
                                        binder_counter,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
